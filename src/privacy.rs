//! Local, text-only disclosure controls. Apply on the final copy sent to inference,
//! including helper, history and tool messages. Never write back into source chats.
use crate::ollama::Message;
use anyhow::{Result, bail, ensure};
use regex::Regex;
#[cfg(test)]
mod bench;
pub mod custom;
mod review;
pub use review::{for_chat, review_ui};
mod local;
mod preview;
const BLOCKED: &str = "<Blocked by a privacy rule>";
const WITHHELD: &str = "<Withheld because the local privacy check failed>";
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, sync::LazyLock};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Ssn {
    Off,
    LastTwo,
    #[default]
    Hide,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Settings {
    pub outbound: bool,
    pub replies: bool,
    pub stream: bool,
    pub titles: bool,
    pub mcp_history: bool,
    pub images_blocked: bool,
    pub secrets: bool,
    pub ssn: Ssn,
    pub contact: bool,
    pub health: bool,
    pub devices: bool,
    pub fields: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<custom::CustomRule>,
    pub local: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            outbound: true,
            replies: false,
            stream: true,
            titles: false,
            mcp_history: true,
            images_blocked: false,
            secrets: true,
            ssn: Ssn::Hide,
            contact: false,
            health: false,
            devices: false,
            fields: String::new(),
            rules: Vec::new(),
            local: false,
        }
    }
}

struct Rule {
    label: &'static str,
    pattern: Regex,
}
fn rule(label: &'static str, pattern: &str) -> Rule {
    Rule {
        label,
        pattern: Regex::new(pattern).unwrap(),
    }
}

// Quotes, including escaped characters in a JSON string. Unquoted field values
// consume the rest of the line so multi-word passwords and diagnoses stay together.
fn field(label: &'static str, names: &str) -> Rule {
    rule(
        label,
        &format!(
            r#"(?im)(?:^|[^\p{{L}}\p{{N}}_])(?:{names})["']?[ \t]*(?:[:=]|[ \t]+is\b)[ \t]*(?:\r?\n[ \t]*)?(?P<value>"(?:\\.|[^"\\\r\n])*"|'[^'\r\n]*'|[^\r\n]+)"#
        ),
    )
}
static SECRETS: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        field(
            "secret",
            r"(?:[a-z0-9]+_)*(?:pass(?:word|wd|phrase)|pwd|api[ _-]?key|access[ _-]?token|refresh[ _-]?token|auth[ _-]?token|client[ _-]?secret|x-api-key|authorization|cookie|set-cookie)",
        ),
        rule(
            "secret",
            r"(?i)\bbearer[ \t]+(?P<value>[a-z0-9._~+/=-]{4,})",
        ),
        rule(
            "secret",
            r"\b(?:sk-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9_]{12,}|github_pat_[A-Za-z0-9_]{12,}|AKIA[A-Z0-9]{16})",
        ),
        rule(
            "secret",
            r"(?i)\b[a-z][a-z0-9+.-]*://(?P<value>[^/\s@]+:[^/\s@]+)@",
        ),
        rule(
            "private key",
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)",
        ),
    ]
});
static SSN: LazyLock<Rule> =
    LazyLock::new(|| rule("SSN", r"\b[0-9]{3}[- ‐‑–][0-9]{2}[- ‐‑–][0-9]{4}\b"));
static SSN_FIELD: LazyLock<Rule> = LazyLock::new(|| {
    rule(
        "SSN",
        r#"(?i)\b(?:ssn|social security(?: number)?)["']?[ \t]*(?:[:=]|is)?[ \t]*["']?(?P<value>[0-9]{9})\b"#,
    )
});
static CONTACT: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        rule("email", r"[\p{L}0-9._%+-]+@[\p{L}0-9.-]+\.[\p{L}]{2,}"),
        rule(
            "phone",
            r"(?:\+1[ .-]?)?(?:\([0-9]{3}\)|\b[0-9]{3})[ .-]?[0-9]{3}[ .-]?[0-9]{4}\b",
        ),
        field(
            "personal data",
            r"full[ _-]?name|home address|street address|date of birth|dob|passport(?: number)?|phone|mobile|credit card|card number",
        ),
        rule("card", r"\b(?:[0-9][ -]?){12,18}[0-9]\b"),
    ]
});
static HEALTH: LazyLock<Rule> = LazyLock::new(|| {
    field(
        "health data",
        r"patient(?:[ _-](?:name|id))?|diagnosis|condition code|medications?|prescription|medical record(?: number)?|mrn|insurance(?:[ _-](?:id|number))?|health plan id|lab results?",
    )
});
static DEVICES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        field(
            "device",
            r"device[ _-]?(?:name|id)|host[ _-]?name|machine[ _-]?id|serial number|mac address|ip address",
        ),
        rule("IP", r"\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b"),
        rule(
            "account",
            r"(?i)(?:[a-z]:[\\/]users[\\/]|/(?:users|home)/)(?P<value>[^\\/\r\n]+)",
        ),
    ]
});

fn card(value: &str) -> bool {
    let mut sum = 0;
    for (i, digit) in value.bytes().filter(u8::is_ascii_digit).rev().enumerate() {
        let mut n = u32::from(digit - b'0');
        if i % 2 == 1 {
            n *= 2;
        }
        sum += if n > 9 { n - 9 } else { n };
    }
    sum != 0 && sum % 10 == 0
}

struct Hit {
    custom: Option<usize>,
    start: usize,
    end: usize,
    label: &'static str,
}
impl Rule {
    fn find(&self, text: &str, hits: &mut Vec<Hit>) {
        for caps in self.pattern.captures_iter(text) {
            let m = caps.name("value").unwrap_or_else(|| caps.get(0).unwrap());
            let (mut start, mut end) = (m.start(), m.end());
            if m.as_str().starts_with(['"', '\''])
                && end > start + 1
                && text.as_bytes()[start] == text.as_bytes()[end - 1]
            {
                start += 1;
                end -= 1;
            }
            let value = &text[start..end];
            if value.is_empty() || (self.label == "card" && !card(value)) {
                continue;
            }
            hits.push(Hit {
                custom: None,
                start,
                end,
                label: self.label,
            });
        }
    }
}

impl Settings {
    pub fn mcp_request(&self, op: &str, request: &mut serde_json::Value) -> Result<()> {
        ensure!(
            self.mcp_history
                || !matches!(
                    op,
                    "chats" | "projects" | "file" | "show" | "status" | "send"
                ),
            "History and file access through MCP is off in Model privacy."
        );
        ensure!(
            self.titles || op != "projects",
            "Sharing project names and paths through MCP is off in Model privacy."
        );
        if self.replies
            && let Some(serde_json::Value::String(s)) = request.get_mut("text")
        {
            *s = self.checked_text(s)?.into_owned();
        }
        Ok(())
    }

    pub fn mcp_response(&self, op: &str, value: &mut serde_json::Value) -> Result<()> {
        ensure!(
            op != "file" || !self.images_blocked || value.get("base64").is_none(),
            "Model privacy blocks binary files through MCP."
        );
        fn visit(settings: &Settings, value: &mut serde_json::Value) -> Result<()> {
            use serde_json::Value;
            match value {
                Value::Object(map) => {
                    if !settings.titles {
                        for key in ["title", "project", "folder"] {
                            map.remove(key);
                        }
                    }
                    for (key, v) in map.iter_mut() {
                        if key != "base64" {
                            visit(settings, v)?;
                        }
                    }
                }
                Value::Array(rows) => {
                    for row in rows {
                        visit(settings, row)?;
                    }
                }
                Value::String(text) if settings.outbound => {
                    if let Cow::Owned(safe) = settings.checked_text(text)? {
                        *text = safe;
                    }
                }
                _ => {}
            }
            Ok(())
        }
        visit(self, value)
    }

    pub fn checked_text<'a>(&self, text: &'a str) -> Result<Cow<'a, str>> {
        Self::validate_clean(self.clean(text))
    }

    fn validate_clean(safe: Cow<'_, str>) -> Result<Cow<'_, str>> {
        ensure!(
            safe != BLOCKED,
            "A custom privacy rule blocked this request."
        );
        ensure!(
            safe != WITHHELD,
            "Local privacy check failed. No data was sent."
        );
        Ok(safe)
    }

    pub fn clean<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.clean_using(text, |hits| {
            if self.local {
                local::find(self, text, hits)
            } else {
                Ok(())
            }
        })
    }

    fn clean_using<'a>(
        &self,
        text: &'a str,
        detect: impl FnOnce(&mut Vec<Hit>) -> Result<(), ()>,
    ) -> Cow<'a, str> {
        let mut hits = Vec::new();
        if !self.rules.is_empty() {
            match custom::collect(&self.rules, text, &mut hits) {
                Err(_) => return Cow::Owned(WITHHELD.into()),
                Ok(false) => return Cow::Owned(BLOCKED.into()),
                Ok(true) => {}
            }
        }
        if self.secrets {
            for rule in SECRETS.iter() {
                rule.find(text, &mut hits);
            }
        }
        if self.ssn != Ssn::Off {
            SSN.find(text, &mut hits);
            SSN_FIELD.find(text, &mut hits);
        }
        if self.contact {
            for rule in CONTACT.iter() {
                rule.find(text, &mut hits);
            }
        }
        if self.health {
            HEALTH.find(text, &mut hits);
        }
        if self.devices {
            for rule in DEVICES.iter() {
                rule.find(text, &mut hits);
            }
        }
        if !self.fields.trim().is_empty() {
            // Literal field names only. Never treat settings as executable patterns.
            if self.fields.len() > 512 {
                return Cow::Owned(WITHHELD.into());
            }
            let labels = self
                .fields
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(regex::escape)
                .collect::<Vec<_>>()
                .join("|");
            if !labels.is_empty() {
                // Settings may change between turns. Compile once per distinct list per worker.
                thread_local! {
                    static EXTRA: std::cell::RefCell<Option<(String,Rule)>> = const { std::cell::RefCell::new(None) };
                }
                EXTRA.with_borrow_mut(|cache| {
                    if cache.as_ref().is_none_or(|(key, _)| *key != labels) {
                        *cache = Some((labels.clone(), field("private field", &labels)));
                    }
                    if let Some((_, rule)) = cache {
                        rule.find(text, &mut hits);
                    }
                });
            }
        }
        if detect(&mut hits).is_err() {
            return Cow::Owned(WITHHELD.into());
        }
        if hits.is_empty() {
            return Cow::Borrowed(text);
        }
        hits.sort_unstable_by_key(|hit| (hit.start, hit.custom.is_none()));
        let mut result = String::with_capacity(text.len());
        let mut pos = 0;
        let mut iter = hits.into_iter().peekable();
        while let Some(mut hit) = iter.next() {
            // Never preserve digits from a field overlapping a stronger rule.
            while let Some(next) = iter.next_if(|next| next.start < hit.end) {
                // A codename can look like a name to the optional local detector.
                // A full substitution already hides every byte in that span.
                if next.label == "name"
                    && next.end <= hit.end
                    && hit
                        .custom
                        .is_some_and(|i| self.rules[i].action == custom::Action::Substitute)
                {
                    continue;
                }
                hit.end = hit.end.max(next.end);
                if hit.label != next.label || hit.custom != next.custom {
                    hit.custom = None;
                    hit.label = "sensitive data";
                }
            }
            result.push_str(&text[pos..hit.start]);
            if let Some(i) = hit.custom {
                custom::replace(&self.rules[i], &text[hit.start..hit.end], &mut result);
            } else if hit.label == "SSN" && self.ssn == Ssn::LastTwo {
                result.push_str("###-##-##");
                result.push_str(&text[hit.end - 2..hit.end]);
            } else {
                result.push_str("<Redacted ");
                result.push_str(hit.label);
                result.push('>');
            }
            pos = hit.end;
        }
        result.push_str(&text[pos..]);
        if result == text {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(result)
        }
    }

    pub fn send_text(&self, text: String) -> String {
        if self.outbound
            && let Cow::Owned(safe) = self.clean(&text)
        {
            return safe;
        }
        text
    }

    pub fn messages<'a>(&self, input: &'a [Message]) -> Result<Cow<'a, [Message]>> {
        ensure!(
            !self.images_blocked || input.iter().all(|m| m.images.is_empty()),
            "Privacy settings block model images. Remove the images or change Model privacy."
        );
        let mut output = Cow::Borrowed(input);
        if self.outbound {
            if self.local {
                return local::messages(self, input);
            }
            for (i, msg) in input.iter().enumerate() {
                if let Cow::Owned(safe) = self.checked_text(&msg.content)? {
                    output.to_mut()[i].content = safe;
                }
            }
        }
        Ok(output)
    }

    pub fn reply(&self, result: Result<String>) -> Result<String> {
        if !self.replies {
            return result;
        }
        let text = match result {
            Ok(s) => s,
            Err(e) => {
                let message = format!("{e:#}");
                if let Cow::Owned(clean) = self.clean(&message) {
                    bail!("{clean}");
                }
                return Err(e);
            }
        };
        let clean = self.clean(&text);
        ensure!(
            clean != BLOCKED,
            "A custom privacy rule blocked this reply."
        );
        ensure!(
            clean != WITHHELD,
            "Local privacy check failed. Reply withheld."
        );
        // Don't make a potentially different executable command by editing its arguments.
        // Also scan the decoded form to catch escaped characters in native/JSON tool calls.
        if let Some(action) = crate::tools::extract(&text).1 {
            let decoded_hit = action.is_ok_and(|env| {
                let json = serde_json::to_string(&env).unwrap_or_default();
                self.clean(&json) != json
            });
            ensure!(
                !decoded_hit && clean == text,
                "Model privacy blocked a tool call containing sensitive data. No action was taken."
            );
        }
        Ok(match clean {
            Cow::Borrowed(_) => text,
            Cow::Owned(s) => s,
        })
    }
}
