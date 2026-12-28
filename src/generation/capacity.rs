//! Size a single request. Only measured length stops change future targets.
//! No calibration prompts, model names, account quotas or machine heuristics.
use super::{DEFAULT_OUTPUT, Limits, MAX_AUTO_OUTPUT, effective_window, message_tokens};
use crate::{automation::Observation, ollama::Message};
use serde_json::Value;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub(crate) fn positive(n: &Value) -> Option<u64> {
    n.as_u64()
        .or_else(|| n.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
}

pub(crate) const PREFIX: &str = "Token capacity · ";

#[derive(Clone, Copy, Default)]
pub(crate) struct Evidence {
    // The server produced at least this many tokens. Never treat it as a maximum.
    reached: u64,
    target: u64,
    // Do not promote a lone early stop, a short successful answer, or a 429.
    early_stop: Option<(u64, bool)>,
}

use super::quant::Quantization;
type Key = (String, String, Option<u64>, Quantization);

#[derive(Default)]
pub(crate) struct History(
    HashMap<Key, (Instant, Evidence)>,
    HashMap<(String, String), (Instant, Quantization)>,
);

impl History {
    pub(crate) fn clear(&mut self) {
        self.0.clear();
        self.1.clear();
    }

    // Reuse the allocation probe from history packing during dispatch.
    pub(crate) fn note_runtime(&mut self, endpoint: &str, id: &str, quant: Quantization) {
        self.1
            .retain(|_, (t, _)| t.elapsed() < Duration::from_secs(20));
        if self.1.len() >= 256 {
            self.1.clear();
        }
        self.1.insert(
            (endpoint.to_owned(), id.to_owned()),
            (Instant::now(), quant),
        );
    }

    pub(crate) fn runtime_quant(&self, endpoint: &str, id: &str) -> Option<Quantization> {
        self.1
            .get(&(endpoint.to_owned(), id.to_owned()))
            .filter(|(t, _)| t.elapsed() < Duration::from_secs(20))
            .map(|(_, q)| *q)
    }

    #[cfg(test)]
    pub(crate) fn get(&self, endpoint: &str, id: &str, window: Option<u64>) -> Evidence {
        self.get_for(endpoint, id, window, Quantization::default())
    }

    pub(crate) fn get_for(
        &self,
        endpoint: &str,
        id: &str,
        window: Option<u64>,
        quant: Quantization,
    ) -> Evidence {
        self.0
            .get(&(endpoint.to_owned(), id.to_owned(), window, quant))
            .filter(|(time, _)| time.elapsed() < Duration::from_secs(1800))
            .map(|(_, sample)| *sample)
            .unwrap_or_default()
    }

    pub(crate) fn record(&mut self, endpoint: &str, id: &str, obs: &Observation) {
        let (Some(window), Some(sent)) = (obs.window, obs.output_budget) else {
            return;
        };
        if obs.rejected
            || obs.output == 0
            || obs.max_output_tokens.is_some()
            || obs.preparing_brief
            || obs.routing_follow_up
        {
            return;
        }
        // Keep only small, transient counters scoped to the actual endpoint and allocation.
        let mut sample = self.get_for(endpoint, id, Some(window), obs.quant);
        sample.reached = sample.reached.max(obs.output);
        if sample.early_stop.is_some_and(|(n, _)| obs.output > n) {
            sample.early_stop = None;
        }
        if obs.output_limited
            && obs.input > 0
            && obs.input.saturating_add(sent).saturating_add(128) < window
        {
            if obs.output >= sent && sent >= DEFAULT_OUTPUT {
                sample.target = sent.saturating_mul(2).min(MAX_AUTO_OUTPUT);
            } else if obs.output < sent && obs.output >= 1024 && obs.output == sample.reached {
                let repeated = sample.early_stop.is_some_and(|(n, _)| n == obs.output);
                sample.early_stop = Some((obs.output, repeated));
            }
        }
        if self.0.len() >= 256
            && let Some(key) = self
                .0
                .iter()
                .min_by_key(|(_, v)| v.0)
                .map(|(k, _)| k.clone())
        {
            self.0.remove(&key);
        }
        self.0.insert(
            (endpoint.to_owned(), id.to_owned(), Some(window), obs.quant),
            (Instant::now(), sample),
        );
    }
}

pub(crate) struct Plan {
    pub(crate) tokens: u64,
    detail: String,
}

impl Plan {
    pub(crate) fn allowance(&self) -> anyhow::Result<u64> {
        if self.tokens == 0 {
            return Err(crate::providers::PromptTooLong::no_room().into());
        }
        Ok(self.tokens)
    }

    pub(crate) fn describe(&self, obs: &mut Observation, source: &str) {
        let source = format!("{source} · {}", obs.quant.summary());
        obs.prompt_resources
            .retain(|note| !note.starts_with(PREFIX));
        let request = obs.output_budget.map_or_else(
            || "provider chooses output".to_owned(),
            |n| format!("requested {n}"),
        );
        obs.prompt_resources
            .push(format!("{PREFIX}{source} · {} · {request}", self.detail));
    }
}

// A model's shared context is not its output maximum. For runtimes that accept
// a generation target, start with a fraction of *free* space on large windows.
// Keep conservative defaults on endpoints that require an exact output limit.
pub(crate) fn plan(
    limits: Limits,
    obs: &Observation,
    messages: &[Message],
    schema: u64,
    adaptive: Option<Evidence>,
) -> Plan {
    let window = effective_window(
        effective_window(limits.context, obs.window),
        obs.tuning.context,
    );
    let input = message_tokens(messages)
        .saturating_add(schema)
        .saturating_add(64);
    let free = window.map(|w| w.saturating_sub(input));
    let sample = adaptive.unwrap_or_default();
    let initial = if adaptive.is_some() {
        (free.unwrap_or_default() / 16).clamp(DEFAULT_OUTPUT, 4 * DEFAULT_OUTPUT)
    } else {
        DEFAULT_OUTPUT
    };
    let mut target = initial.max(sample.target);
    if window.is_some() {
        target = target.max(obs.retry_output.unwrap_or_default());
    }
    let mut evidence = String::new();
    if let Some((n, true)) = sample.early_stop {
        // Flag a likely server-side cap. Do not turn a guess into a permanent ceiling.
        evidence = format!(" · repeated length stops at {n}");
        target = initial;
    } else if sample.reached >= DEFAULT_OUTPUT {
        evidence = format!(" · previously returned {} tokens", sample.reached);
    }
    let mut tokens = limits.output.unwrap_or(target).min(MAX_AUTO_OUTPUT);
    if let Some(room) = free {
        tokens = tokens.min(room);
    }
    if let Some(hard) = obs.max_output_tokens {
        tokens = tokens.min(hard);
    }
    let label = |n: Option<u64>| n.map_or_else(|| "unreported".to_owned(), |n| n.to_string());
    let mut detail = format!(
        "context {} · estimated input {input} (tools {schema}) · output maximum {}",
        label(window),
        label(limits.output)
    );
    if let Some(n) = obs.tuning.context {
        detail.push_str(&format!(" · configured context {n}"));
    }
    if let Some(n) = obs.max_output_tokens {
        detail.push_str(&format!(" · run or client limit {n}"));
    }
    if limits.output.is_none() {
        detail.push_str(&format!(" · automatic target {target}{evidence}"));
    }
    if free.is_some_and(|room| tokens == room) {
        detail.push_str(" · limited by remaining context");
    }
    if tokens == MAX_AUTO_OUTPUT {
        detail.push_str(" · reply memory guard");
    }
    Plan { tokens, detail }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn combines_server_and_model_metadata_with_run_and_tool_costs() {
        let limits = Limits::from_metadata(
            &json!({
                "max_context_length": 1_048_576, "max_model_len": "262144",
                "max_output_tokens": 131072, "top_provider":{"max_completion_tokens":"96000"}
            }),
            false,
        );
        assert_eq!(limits.context, Some(262_144));
        let mut obs = Observation::default();
        assert_eq!(plan(limits, &obs, &[], 0, None).tokens, 96_000);
        obs.window = Some(8192);
        assert_eq!(plan(limits, &obs, &[], 512, None).tokens, 8192 - 512 - 64);
        obs.max_output_tokens = Some(500);
        assert_eq!(plan(limits, &obs, &[], 512, None).tokens, 500);
        assert!(
            plan(limits, &obs, &[], 8200, None)
                .allowance()
                .unwrap_err()
                .is::<crate::providers::PromptTooLong>()
        );
    }

    #[test]
    fn headroom_learns_only_from_uncapped_length_stops_on_the_same_route() {
        let mut history = History::default();
        let mut obs = Observation {
            window: Some(262_144),
            input: 800,
            output: 16384,
            output_budget: Some(16384),
            ..Default::default()
        };
        let target = |h: &History, o: &Observation| {
            plan(
                Limits::default(),
                o,
                &[],
                0,
                Some(h.get("a", "id", o.window)),
            )
            .tokens
        };
        history.record("a", "id", &obs);
        assert_eq!(target(&history, &obs), 16384);
        obs.output_limited = true;
        obs.rejected = true;
        history.record("a", "id", &obs);
        assert_eq!(target(&history, &obs), 16384);
        obs.rejected = false;
        obs.max_output_tokens = Some(16384);
        history.record("a", "id", &obs);
        obs.max_output_tokens = None;
        assert_eq!(target(&history, &obs), 16384);
        history.record("a", "id", &obs);
        assert_eq!(target(&history, &obs), 32768);
        assert_eq!(history.get("b", "id", obs.window).target, 0);
        assert_eq!(history.get("a", "other", obs.window).target, 0);
        assert_eq!(history.get("a", "id", Some(8192)).target, 0);
        obs.window = Some(1048576);
        assert!(target(&history, &obs) > 32_768);
        obs.output = 8192;
        obs.output_budget = Some(65536);
        history.record("a", "id", &obs);
        assert_eq!(
            history.get("a", "id", obs.window).early_stop,
            Some((8192, false))
        );
        history.record("a", "id", &obs);
        assert_eq!(
            history.get("a", "id", obs.window).early_stop,
            Some((8192, true))
        );
        obs.output = 9000;
        obs.output_limited = false;
        history.record("a", "id", &obs);
        assert_eq!(history.get("a", "id", obs.window).early_stop, None);
    }
}
