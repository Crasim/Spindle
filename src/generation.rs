use crate::ollama::Message;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) mod capacity;
pub(crate) mod quant;

pub(crate) const TEXT_BYTES_PER_TOKEN: u64 = 3;
/// Approximate vision cost. Exact patch counts depend on the provider and resolution.
pub(crate) const IMAGE_TOKENS: u64 = 1024;

/// Use a configured window when available, bounded by the provider's reported capacity.
pub(crate) fn effective_window(reported: Option<u64>, configured: Option<u64>) -> Option<u64> {
    match (reported, configured) {
        (Some(capacity), Some(configured)) => Some(capacity.min(configured)),
        (window, configured) => window.or(configured),
    }
}

pub fn message_tokens(messages: &[Message]) -> u64 {
    token_sum(messages.iter())
}

pub(crate) fn token_sum<'a>(messages: impl IntoIterator<Item = &'a Message>) -> u64 {
    messages.into_iter()
        .map(|m| (m.content.len() as u64).div_ceil(TEXT_BYTES_PER_TOKEN) + 12 + m.images.len() as u64 * IMAGE_TOKENS)
        .sum()
}

pub const DEFAULT_OUTPUT: u64 = 16_384;
pub(crate) const MAX_REPLY_BYTES: usize = 512 * 1024;
// Keep a separate memory guard even for servers with no published maximum.
const MAX_AUTO_OUTPUT: u64 = MAX_REPLY_BYTES as u64 / TEXT_BYTES_PER_TOKEN;
const CONTEXT_TAIL: usize = 6_144;
const AUTO_SEGMENTS: u8 = 4;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default, skip_serializing_if = "quant::Quantization::empty")]
    pub(crate) quant: quant::Quantization,
    pub output: Option<u64>,
    /// A separate prompt ceiling. This does not include the generated reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    pub context: Option<u64>,
    /// The provider reports that this model can reason before answering.
    #[serde(default)]
    pub reasoning: bool,
    /// Accepts image input.
    #[serde(default)]
    pub vision: bool,
    /// Accepts audio input.
    #[serde(default)]
    pub audio: bool,
    /// Dollars per input and output token, when the catalog publishes prices.
    #[serde(default)]
    pub price: Option<(f64, f64)>,
}

impl Limits {
    fn input_from_metadata(v: &Value) -> Option<u64> {
        [
            &v["max_input_tokens"], &v["max_prompt_tokens"], &v["limit"]["input"],
            &v["limits"]["max_input_tokens"], &v["model_info"]["max_input_tokens"],
            &v["capabilities"]["limits"]["max_prompt_tokens"],
            &v["top_provider"]["max_input_tokens"],
        ].into_iter().filter_map(capacity::positive).min()
    }

    /// Catalog refreshes and live model probes must interpret capacity alike.
    /// A generation ceiling (max_tokens, max_output_tokens) isn't a window.
    pub(crate) fn context_from_metadata(v: &Value) -> Option<u64> {
        let info = &v["model_info"];
        let arch = info["general.architecture"].as_str().unwrap_or("");
        let active = [
            &v["meta"]["n_ctx"],
            &v["max_model_len"],
            &v["context_length"],
            &v["context_window"],
            &v["max_context_length"],
            &v["limit"]["context"],
            &v["limits"]["context_length"],
            &v["limits"]["max_context_window_tokens"],
            &v["capabilities"]["limits"]["max_context_window_tokens"],
            &info["context_length"],
            &info["max_model_len"],
            &v["top_provider"]["context_length"],
            &info[format!("{arch}.context_length")],
        ].into_iter().filter_map(capacity::positive).min();
        // An input-only limit is a conservative fallback for packing.
        active.or_else(|| Self::input_from_metadata(v))
            .or_else(|| capacity::positive(&v["meta"]["n_ctx_train"]))
    }

    pub fn from_metadata(v: &Value, anthropic: bool) -> Self {
        let info = &v["model_info"];
        let arch = info["general.architecture"].as_str().unwrap_or("");
        let output = [
            &v["max_output_tokens"],
            &v["max_completion_tokens"],
            &v["top_provider"]["max_output_tokens"],
            &v["top_provider"]["max_completion_tokens"],
            &info["max_output_tokens"],
            &info["max_completion_tokens"],
            &info[format!("{arch}.max_output_tokens")],
            &info[format!("{arch}.max_completion_tokens")],
            &v["limits"]["max_output_tokens"],
            &v["limits"]["max_completion_tokens"],
            &v["limit"]["output"],
            &v["capabilities"]["limits"]["max_output_tokens"],
            &v["capabilities"]["limits"]["max_completion_tokens"],
            if anthropic { &v["max_tokens"] } else { &Value::Null },
        ]
        .into_iter()
        .filter_map(capacity::positive).min();
        let context = Self::context_from_metadata(v);
        let listed = |list: &Value, word: &str| {
            list.as_array()
                .is_some_and(|a| a.iter().any(|s| s.as_str() == Some(word)))
        };
        // Ollama lists "thinking" in capabilities; OpenRouter lists "reasoning" among
        // supported parameters.
        let reasoning = listed(&v["capabilities"], "thinking")
            || listed(&v["supported_parameters"], "reasoning")
            || listed(&v["supported_parameters"], "include_reasoning")
            || listed(&v["supported_parameters"], "reasoning_effort");
        let modality = |word: &str| {
            listed(&v["architecture"]["input_modalities"], word)
                || listed(&v["input_modalities"], word)
                || listed(&v["modalities"]["input"], word)
        };
        Self {
            quant: quant::Quantization::read(v),
            output,
            input: Self::input_from_metadata(v),
            context,
            reasoning,
            vision: listed(&v["capabilities"], "vision") || modality("image"),
            audio: listed(&v["capabilities"], "audio") || modality("audio"),
            price: {
                let rate = |v: &Value| {
                    v.as_f64()
                        .or_else(|| v.as_str()?.parse().ok())
                        .filter(|n: &f64| n.is_finite() && *n >= 0.)
                };
                rate(&v["pricing"]["prompt"]).zip(rate(&v["pricing"]["completion"]))
            },
        }
    }

    /// All transports use the same learned evidence, prompt checks and target.
    /// Only the wire format decides whether an output target can be sent.
    pub(crate) fn prepare(
        self, history: &capacity::History, endpoint: &str, id: &str,
        obs: &crate::automation::Observation, messages: &[Message], schema: u64,
    ) -> Result<capacity::Plan> {
        if self.input.is_some_and(|cap| message_tokens(messages).saturating_add(schema).saturating_add(64) > cap) {
            return Err(crate::providers::PromptTooLong::no_room().into());
        }
        let evidence = history.get_for(endpoint, id, obs.window, obs.quant);
        Ok(capacity::plan(self, obs, messages, schema, Some(evidence)))
    }

    #[cfg(test)]
    pub fn allowance(&self, context: Option<u64>, messages: &[Message]) -> u64 {
        self.reply_allowance(context, messages, None)
    }

    #[cfg(test)]
    fn reply_allowance(&self, context: Option<u64>, messages: &[Message], retry: Option<u64>) -> u64 {
        let obs = crate::automation::Observation { window: context, retry_output: retry, ..Default::default() };
        self.prepare(&capacity::History::default(), "test", "model", &obs, messages, 0).unwrap().tokens
    }
}

/// A completed model stream with neither a final answer nor a usable tool call.
/// Only keep protocol metadata. Never retain reasoning text or arbitrary server fields.
#[derive(Debug)]
pub(crate) struct EmptyReply {
    pub(crate) retryable: bool,
    pub(crate) detail: String,
}

impl EmptyReply {
    pub(crate) fn new(reason: Option<&str>, reasoning: bool, input: Option<u64>, output: Option<u64>,
                      budget: Option<u64>, status: u16) -> Self {
        let finish = match reason {
            Some("stop" | "end_turn" | "completed" | "content_filter" | "safety" | "refusal"
                | "load" | "unload" | "tool_calls" | "tool_use") => reason.unwrap(),
            Some("") | None => "unreported",
            _ => "other",
        };
        let count = |n: Option<u64>| n.map_or_else(|| "unreported".to_owned(), |v| v.to_string());
        let kind = if reasoning { "reasoning only" } else { "no text or tool call" };
        Self {
            retryable: matches!(finish, "stop" | "end_turn" | "completed" | "unreported"),
            detail: format!("HTTP {status} · finish {finish} · {kind} · input {} · output {} · allowance {}",
                count(input), count(output), count(budget)),
        }
    }
}
impl std::fmt::Display for EmptyReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Model returned an empty answer ({})", self.detail)
    }
}
impl std::error::Error for EmptyReply {}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct EmptyAttempt {
    pub model: String,
    pub detail: String,
    pub input: u64,
    pub output: u64,
    pub cached: Option<u64>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Continuation {
    /// Resolve against current permissions at dispatch. No sibling text is stored here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) project_lookup: Option<crate::project_history::Pending>,
    pub text: String,
    pub segments: u8,
    pub output: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_output: Option<u64>,
    /// Persists across queue holds and restarts, until this model step finishes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) empty_retry: Option<EmptyAttempt>,
}

impl Continuation {
    // Only a length stop at the actual requested ceiling warrants raising
    // Spindle's target. The next dispatch re-applies every hard limit.
    pub fn note_limit(&mut self, requested: Option<u64>, used: u64) {
        self.retry_output = requested
            .filter(|n| *n >= DEFAULT_OUTPUT && used >= *n)
            .map(|n| n.saturating_mul(2).min(MAX_AUTO_OUTPUT));
    }

    pub fn pending(&self) -> bool {
        self.segments > 0 || !self.text.is_empty()
    }

    pub fn needs_new_answer(&self) -> bool {
        self.segments > 0 && self.text.is_empty()
    }

    pub fn messages(&self, space: usize) -> Vec<Message> {
        if !self.pending() {
            return vec![];
        }
        if self.text.is_empty() {
            return vec![Message::new(
                "user",
                "The previous generation reached its output limit before returning an answer or usable tool call. Continue from the last confirmed result. If work remains, make the next complete tool call now. Otherwise give the requested answer.",
            )];
        }
        // Keep the continuation inside the same history budget as an ordinary prompt.
        let tail_bytes = space.saturating_sub(320).clamp(128, CONTEXT_TAIL);
        let mut start = self.text.len().saturating_sub(tail_bytes);
        while !self.text.is_char_boundary(start) {
            start += 1;
        }
        vec![
            Message::new("assistant", &self.text[start..]),
            Message::new(
                "user",
                "The previous reply was cut off. Continue from the exact last character of the excerpt, including any unfinished code or Markdown fence. Return only the missing remainder. Do not repeat the excerpt or open a new code block.",
            ),
        ]
    }

    pub fn accept(&mut self, chunk: String, limited: bool, tokens: u64) -> Result<Option<String>> {
        if !self.pending() && !limited {
            return Ok(Some(chunk));
        }
        // Some models echo the last line(s). Strip a substantive exact overlap,
        // keeping short repeated syntax (for example adjacent HTML closing tags).
        let mut skip = 0;
        if self.text.len() >= 32 && chunk.starts_with(&self.text) {
            skip = self.text.len();
        } else {
            let bound = self.text.len().min(chunk.len()).min(CONTEXT_TAIL);
            for n in (32..=bound).rev() {
                if self.text.as_bytes().ends_with(&chunk.as_bytes()[..n])
                    && chunk.is_char_boundary(n)
                {
                    skip = n;
                    break;
                }
            }
        }
        let new = &chunk[skip..];
        ensure!(
            self.text.len() + new.len() <= MAX_REPLY_BYTES,
            "Reply exceeded the 512 KiB conversation limit. The last saved portion is available in this thread"
        );
        self.text.push_str(new);
        if !limited {
            return Ok(Some(std::mem::take(&mut self.text)));
        }
        self.output = self.output.saturating_add(tokens);
        self.segments = self.segments.saturating_add(1);
        ensure!(
            self.segments < AUTO_SEGMENTS && (!new.is_empty() || self.segments == 1),
            "The model repeatedly reached its output limit. Progress is saved. Resume to continue from the checkpoint"
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn portable_capabilities_are_independent_of_model_and_transport() {
        for value in [
            json!({"limit":{"context":131072, "input":8192, "output":32768}}),
            json!({"model_info":{"max_model_len":131072, "max_input_tokens":"8192", "max_output_tokens":32768}}),
            json!({"context_length":131072,"max_input_tokens":8192,"top_provider":{"max_completion_tokens":32768}}),
            json!({"capabilities":{"limits":{"max_context_window_tokens":131072,"max_prompt_tokens":8192,"max_output_tokens":32768}}}),
        ] {
            let limits = Limits::from_metadata(&value,false);
            assert_eq!((limits.context,limits.input,limits.output),(Some(131072),Some(8192),Some(32768)));
            let history = capacity::History::default();
            let obs = crate::automation::Observation::default();
            let prompt = [Message::new("user","x".repeat(21000))];
            let plan = limits.prepare(&history,"runtime","id",&obs,&prompt,1024).unwrap();
            assert_eq!(plan.tokens,32768);
            assert!(limits.prepare(&history,"runtime","id",&obs,&prompt,2048).is_err());
        }
        let old: Limits = serde_json::from_value(json!({"context":65536,"output":null})).unwrap();
        assert_eq!(old.input,None);
    }

    #[test]
    fn context_follows_capacity_and_explicit_caps_independently_of_output() {
        for meta in [
            json!({"max_model_len":262144}),
            json!({"max_input_tokens":262144,"max_tokens":32768}),
            json!({"max_context_length":"262144","max_output_tokens":32768}),
            json!({"top_provider":{"context_length":262144}}),
            json!({"meta":{"n_ctx":262144, "n_ctx_train":1048576}}),
        ] {
            let window = Limits::from_metadata(&meta, false).context;
            assert_eq!(effective_window(window, None), Some(262144));
            assert_eq!(effective_window(window, Some(16384)), Some(16384));
        }
        assert_eq!(Limits::context_from_metadata(&json!({"max_output_tokens":32768})), None);
    }

    #[test]
    fn shared_context_is_not_an_output_limit() {
        let ollama = Limits::from_metadata(
            &json!({"model_info":{"general.architecture":"inkling2","inkling2.context_length":1048576}}),
            false,
        );
        assert_eq!(ollama.output, None);
        assert_eq!(ollama.context, Some(1048576));
        let target = ollama.allowance(None, &[]);
        assert!(target > 32_768 && target <= 65_536);
        assert_eq!(ollama.output, None);
        let claude =
            Limits::from_metadata(&json!({"max_tokens":4096,"max_input_tokens":200000}), true);
        assert_eq!(claude.allowance(None, &[]), 4096);
        let local = ollama.allowance(Some(4096), &[Message::new("user", "x".repeat(600))]);
        assert!(local > 3000 && local < 4096);
    }

    #[test]
    fn reply_growth_never_overrides_capacity_or_explicit_limits() {
        let unknown = Limits::default();
        let mut draft = Continuation::default();
        draft.note_limit(Some(DEFAULT_OUTPUT), 120);
        assert_eq!(draft.retry_output, None);
        draft.note_limit(Some(DEFAULT_OUTPUT), DEFAULT_OUTPUT);
        assert_eq!(draft.retry_output, Some(32_768));
        assert_eq!(unknown.reply_allowance(None, &[], draft.retry_output), DEFAULT_OUTPUT);
        assert_eq!(unknown.reply_allowance(Some(100_000), &[], draft.retry_output), 32_768);
        let fixed = Limits::from_metadata(&json!({"max_output_tokens":"8192","context_length":50000}), false);
        assert_eq!(fixed.reply_allowance(Some(100_000), &[], draft.retry_output), 8192);
        let large = Limits::from_metadata(&json!({"top_provider":{"max_output_tokens":50000}}), false);
        assert_eq!(large.allowance(Some(100_000), &[]), 50_000);
        draft.note_limit(Some(32_768), 32_768);
        assert_eq!(large.reply_allowance(Some(100_000), &[], draft.retry_output), 50_000);
        assert_eq!(unknown.reply_allowance(Some(100_000), &[], draft.retry_output), 65_536);
        let msgs = [Message::new("user", "x".repeat(600))];
        assert_eq!(large.reply_allowance(Some(32_768), &msgs, draft.retry_output), 32_768 - 64 - 212);
    }

    #[test]
    fn repeated_empty_outputs_stop_and_overlapping_code_is_joined() {
        let mut empty = Continuation::default();
        assert!(empty.accept(String::new(), true, 1536).unwrap().is_none());
        assert!(!empty.messages(2048).is_empty());
        assert!(empty.accept(String::new(), true, 1536).is_err());

        let mut draft = Continuation::default();
        let line = "function restartGame() { score = 0; resetBoard(); }";
        let first = format!("<script>\n{line}");
        draft.accept(first.clone(), true, 100).unwrap();
        let last = draft
            .accept(format!("{line}\n</script>"), false, 100)
            .unwrap()
            .unwrap();
        assert_eq!(last, format!("{first}\n</script>"));
    }
}

/// What a reply Spindle cut off for repeating itself starts with, followed by the line.
pub const LOOPED: &str = "<!-- spindle-looped -->";

/// The line a reply keeps repeating, if its last lines are all the same line (at least 12
/// times in a row, ignoring blank lines and indentation).
pub fn looping(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .rev()
        .skip(1) // the last line may still be arriving
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(12)
        .collect();
    (lines.len() == 12 && lines[0].len() >= 3 && lines.iter().all(|l| *l == lines[0]))
        .then(|| lines[0].chars().take(160).collect())
}

#[cfg(test)]
mod looping_tests {
    #[test]
    fn a_line_repeated_over_and_over_is_a_loop() {
        let stuck = format!("<html>\n{}", "  el.classList.remove('x');\n".repeat(13));
        assert_eq!(
            super::looping(&stuck).as_deref(),
            Some("el.classList.remove('x');")
        );
        let normal = "a\nb\n}\n}\n}\n}\nc\n";
        assert!(super::looping(normal).is_none());
        assert!(
            super::looping(&"}\n".repeat(20)).is_none(),
            "short closing lines aren't loops"
        );
    }
}
