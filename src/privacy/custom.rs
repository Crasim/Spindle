//! Device-local rules. The detector only identifies spans. The policy decides what can leave.
use super::{Hit, Settings};
use anyhow::{Result, ensure};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

pub const LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Match {
    #[default]
    Phrase,
    Pattern,
    ReligiousTopic,
    PersonalFaith,
    PoliticalAffiliation,
    HealthDisclosure,
}
impl Match {
    pub fn label(self) -> &'static str {
        match self {
            Self::Phrase => "Word or phrase",
            Self::Pattern => "Regular expression",
            Self::ReligiousTopic => "Religious terms",
            Self::PersonalFaith => "Personal beliefs",
            Self::PoliticalAffiliation => "Political affiliation",
            Self::HealthDisclosure => "Personal health",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Action {
    #[default]
    Redact,
    Mask,
    Substitute,
    Warn,
    Block,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Redact => "Redact",
            Self::Mask => "Mask",
            Self::Substitute => "Substitute",
            Self::Warn => "Ask before sending",
            Self::Block => "Block",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Project(PathBuf),
    Chat(u64),
    Provider(String),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CustomRule {
    pub enabled: bool,
    pub kind: Match,
    pub value: String,
    pub action: Action,
    pub alias: String,
    pub scope: Scope,
    /// Random, local mapping handle. The turn carries only this handle, never the dictionary.
    pub restore_id: Option<u64>,
}
impl Default for CustomRule {
    fn default() -> Self {
        Self {
            enabled: true,
            kind: Match::Phrase,
            value: String::new(),
            action: Action::Redact,
            alias: String::new(),
            scope: Scope::All,
            restore_id: None,
        }
    }
}

// English cues, deliberately separate from topic mentions. Do not infer beliefs from
// a name, neighborhood, or general discussion of a place of worship.
const FAITHS: &str = r"(?:christians?|christianity|catholics?|catholicism|protestants?|baptists?|lutherans?|methodists?|evangelicals?|orthodox|muslims?|islam|islamic|sunni|shia|jews?|jewish|judaism|hindus?|hinduism|buddhists?|buddhism|sikhs?|sikhism|jains?|jainism|taoists?|taoism|shinto|bah[aá][’']?[ií]|mormons?|latter[- ]day saints?|lds|quakers?|unitarians?|paganism|pagans?|atheists?|atheism|agnostics?|agnosticism|non[- ]?religious|religious|spiritual)";
const PLACES: &str =
    r"(?:church(?:es)?|mosques?|temples?|synagogues?|gurdwaras?|chapels?|mass|religious services?)";
const PERSON: &str = r"(?:i(?:\s+am|['’]m)|you(?:\s+are|['’]re)|(?:they|we)(?:\s+are|['’]re)|(?:s?he|my (?:son|daughter|wife|husband|partner))(?:\s+is|['’]s))";
const REST: &str = r"[^\r\n.!?;]*";

impl CustomRule {
    fn compile(&self) -> Result<Regex> {
        let value = self.value.trim();
        ensure!(
            self.value.len() <= 512 && self.alias.len() <= 128,
            "Keep matches within 512 bytes and aliases within 128 bytes."
        );
        if matches!(self.kind, Match::Phrase | Match::Pattern) {
            ensure!(!value.is_empty(), "Enter a phrase or pattern.");
        }
        let src = match self.kind {
            Match::Phrase => regex::escape(value),
            Match::Pattern => value.into(),
            Match::ReligiousTopic => format!(
                r"\b(?:{FAITHS}|{PLACES}|religion|prayers?|worship|bible|qur[’']?an|torah|ramadan|easter|diwali|hanukkah|christmas)\b"
            ),
            Match::PersonalFaith => format!(
                r#"\b(?:(?:religion|religious (?:affiliation|beliefs?)|faith tradition)["']?\s*(?:[:=]|\bis\b)|(?:my|your|his|her|our|their)\s+faith\s+is\s+{FAITHS}\b|{PERSON}\s+(?:(?:not|a|an|devout|practicing|practising|observant|raised|roman|proud|lifelong)\s+){{0,4}}{FAITHS}\b|(?:i|we|he|she|they|you)\s+(?:(?:practi[cs]es?|follows?|embraces?|convert(?:ed)? to|identif(?:y|ies) as|believes? in)\s+(?:(?:a|an|the)\s+)?(?:{FAITHS}|god|allah|jesus)\b|(?:attends?|worships? at|go(?:es)? to|belongs? to)\s+(?:services at\s+)?(?:(?:the|a|an|our|my|local)\s+){{0,2}}{PLACES}\b)){REST}"#
            ),
            Match::PoliticalAffiliation => format!(
                r#"\b(?:(?:political affiliation|political party|party membership)["']?\s*(?:[:=]|is\b)|(?:i|we|they|s?he)\s+(?:voted for|vote for|campaign for|am registered as)\b){REST}"#
            ),
            Match::HealthDisclosure => format!(
                r"\b(?:(?:i|we|they|s?he)\s+(?:was|were|have been|has been)\s+diagnosed with|(?:my|his|her|their|your)\s+(?:diagnosis|medical condition|medication)\s+is)\b{REST}"
            ),
        };
        let re = RegexBuilder::new(&src)
            .case_insensitive(true)
            .size_limit(1 << 20)
            .dfa_size_limit(512 * 1024)
            .build()
            .map_err(|_| anyhow::anyhow!("Invalid or overly complex regular expression."))?;
        ensure!(!re.is_match(""), "The pattern must match nonempty text.");
        if self.action == Action::Substitute {
            ensure!(
                !self.alias.trim().is_empty()
                    && self
                        .alias
                        .chars()
                        .all(|c| c.is_alphanumeric() || " -_".contains(c)),
                "Use letters, numbers, spaces, underscores or hyphens for the alias."
            );
            ensure!(
                !re.is_match(&self.alias),
                "Choose an alias that does not match this rule."
            );
            ensure!(
                Settings::default().clean(&self.alias) == self.alias,
                "Choose an alias without sensitive data."
            );
        }
        Ok(re)
    }

    fn replace(&self, value: &str, out: &mut String) {
        match self.action {
            Action::Substitute => out.push_str(&self.alias),
            Action::Mask => {
                for part in value.split_inclusive(char::is_whitespace) {
                    let mut chars = part.chars();
                    if part.trim().chars().count() >= 3 {
                        out.push(chars.next().unwrap());
                    }
                    out.extend(chars.map(|c| if c.is_whitespace() { c } else { '*' }));
                }
            }
            _ => out.push_str(match self.kind {
                Match::PersonalFaith | Match::ReligiousTopic => "<Redacted religion>",
                Match::PoliticalAffiliation => "<Redacted political affiliation>",
                Match::HealthDisclosure => "<Redacted health data>",
                _ => "<Redacted private text>",
            }),
        }
    }
}

struct Compiled {
    rules: Vec<CustomRule>,
    patterns: Vec<Option<Regex>>,
}
impl Compiled {
    fn new(rules: &[CustomRule]) -> Result<Self> {
        ensure!(rules.len() <= LIMIT, "Up to 64 custom rules are supported.");
        let patterns = rules
            .iter()
            .map(|r| r.enabled.then(|| r.compile()).transpose())
            .collect::<Result<Vec<_>>>()?;
        for (i, r) in rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.enabled && r.action == Action::Substitute)
        {
            ensure!(
                !patterns.iter().flatten().any(|p| p.is_match(&r.alias)),
                "An alias matches another protected rule."
            );
            ensure!(
                !rules[..i].iter().any(|other| other.enabled
                    && other.action == Action::Substitute
                    && other.alias.to_lowercase() == r.alias.to_lowercase()),
                "Give each substitution a distinct alias."
            );
        }
        Ok(Self {
            rules: rules.to_vec(),
            patterns,
        })
    }
}

fn compiled<T>(rules: &[CustomRule], f: impl FnOnce(&Compiled) -> T) -> Result<T> {
    thread_local! {
        static CACHE: RefCell<Option<Compiled>> = const { RefCell::new(None) };
    }
    CACHE.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|v| v.rules != rules) {
            *cache = Some(Compiled::new(rules)?);
        }
        Ok(f(cache.as_ref().unwrap()))
    })
}
pub fn validate(rules: &[CustomRule]) -> Result<()> {
    compiled(rules, |_| ())
}

pub(super) fn collect(rules: &[CustomRule], text: &str, hits: &mut Vec<Hit>) -> Result<bool> {
    compiled(rules, |c| {
        for (i, pattern) in c.patterns.iter().enumerate() {
            let Some(re) = pattern else { continue };
            for m in re.find_iter(text) {
                if m.is_empty() {
                    continue;
                }
                if rules[i].action == Action::Block || hits.len() >= 16384 {
                    return false;
                }
                hits.push(Hit {
                    start: m.start(),
                    end: m.end(),
                    label: "private text",
                    custom: Some(i),
                });
            }
        }
        true
    })
}

pub(super) fn replace(rule: &CustomRule, value: &str, out: &mut String) {
    rule.replace(value, out);
}

impl Settings {
    /// Requests without reliable client-side context (relay, external tools) take
    /// the conservative path and keep any rule whose scope cannot be resolved.
    pub fn scoped(
        &self,
        chat: Option<u64>,
        project: Option<&Path>,
        provider: Option<&str>,
    ) -> Self {
        let mut settings = self.clone();
        settings.rules.retain(|r| {
            r.enabled
                && match &r.scope {
                    Scope::All => true,
                    Scope::Chat(id) => chat.is_none_or(|c| c == *id),
                    Scope::Project(path) => {
                        if chat.is_some() {
                            project == Some(path.as_path())
                        } else {
                            project.is_none_or(|p| p == path)
                        }
                    }
                    Scope::Provider(id) => provider.is_none_or(|p| p == id),
                }
        });
        settings
    }

    pub fn warning_matches(&self, messages: &[super::Message]) -> Result<Vec<usize>> {
        if !self.outbound
            || !self
                .rules
                .iter()
                .any(|r| r.enabled && r.action == Action::Warn)
        {
            return Ok(vec![]);
        }
        compiled(&self.rules, |c| {
            c.patterns
                .iter()
                .enumerate()
                .filter_map(|(i, re)| {
                    (c.rules[i].action == Action::Warn
                        && messages
                            .iter()
                            .any(|m| re.as_ref().is_some_and(|p| p.is_match(&m.content))))
                    .then_some(i)
                })
                .collect()
        })
    }

    pub fn holds_preview(&self) -> bool {
        !self.stream
            || self.rules.iter().any(|r| {
                r.enabled
                    && (r.action == Action::Block
                        || r.kind != Match::Phrase
                        || r.value.contains(['\r', '\n'])
                        || r.value.len() > 128)
            })
    }

    pub fn applied_aliases(&self, before: &[super::Message], after: &[super::Message]) -> Vec<u64> {
        if !self.outbound || !self.rules.iter().any(|r| r.restore_id.is_some()) {
            return vec![];
        }
        compiled(&self.rules, |c| {
            c.patterns
                .iter()
                .enumerate()
                .filter_map(|(i, re)| {
                    let r = &c.rules[i];
                    let id = r.restore_id?;
                    let re = re.as_ref()?;
                    (r.action == Action::Substitute
                        && r.kind == Match::Phrase
                        && before.iter().zip(after).any(|(a, b)| {
                            a.content != b.content
                                && re.is_match(&a.content)
                                && b.content.matches(&r.alias).count()
                                    > a.content.matches(&r.alias).count()
                        }))
                    .then_some(id)
                })
                .collect()
        })
        .unwrap_or_default()
    }

    /// Use only for a noninteractive local label. Never feed back into Markdown,
    /// tool parsing, model history, exports, or sync.
    pub fn local_display(&self, ids: &[u64], text: &str) -> Option<String> {
        if ids.is_empty() {
            return None;
        }
        // Work against the original reply in a single pass. Replacing aliases in
        // sequence could accidentally interpret a restored name as another alias.
        let mut spans = vec![];
        for r in &self.rules {
            if r.enabled
                && r.kind == Match::Phrase
                && r.action == Action::Substitute
                && !r.alias.is_empty()
                && r.restore_id.is_some_and(|id| ids.contains(&id))
            {
                for (start, alias) in text.match_indices(&r.alias) {
                    let end = start + alias.len();
                    let word = |c: char| c.is_alphanumeric() || c == '_';
                    if !text[..start].ends_with(word) && !text[end..].starts_with(word) {
                        spans.push((start, std::cmp::Reverse(end), r.value.trim()));
                    }
                }
            }
        }
        if spans.is_empty() {
            return None;
        }
        spans.sort_unstable();
        let mut result = String::with_capacity(text.len());
        let mut cursor = 0;
        for (start, std::cmp::Reverse(end), name) in spans {
            if start >= cursor {
                result.push_str(&text[cursor..start]);
                result.push_str(name);
                cursor = end;
            }
        }
        result.push_str(&text[cursor..]);
        Some(result)
    }
}
