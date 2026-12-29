//! Usage records are descriptive. They never grant access or refill a budget.
use crate::{
    automation::{Observation, now},
    state::State,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
pub mod accounts;
mod history;
mod share;
#[cfg(test)]
mod tests;
pub use share::{publish, receive};
pub const DAY: i64 = 86400;
pub const RETENTION: i64 = 92 * DAY;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Reports {
    pub accounts_initialized: bool,
    pub enabled: BTreeSet<String>,
    pub accounts: BTreeMap<String, accounts::Snapshot>,
    pub local: Arc<Vec<Row>>,
    pub history: Arc<history::History>,
    pub share: bool,
    #[serde(skip)]
    pub peers: BTreeMap<String, Arc<share::Summary>>,
    pub rates: BTreeMap<String, [f64; 4]>,
    #[serde(skip)]
    pub updating: bool,
    #[serde(skip)]
    pub scan_error: Option<String>,
}

#[derive(Default, Clone, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Row {
    pub hour: i64,
    pub source: String,
    pub model: String,
    pub chat: Option<u64>,
    pub totals: Totals,
}
#[derive(Default, Clone, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Totals {
    pub input: u64,
    pub output: u64,
    pub read: u64,
    pub write: u64,
    pub reasoning: u64,
    pub calls: u64,
    pub metered: u64,
    pub cache_reports: u64,
    pub write_reports: u64,
    pub reasoning_reports: u64,
    pub helpers: u64,
    pub retries: u64,
    pub reported: f64,
    pub reported_calls: u64,
    pub estimated: f64,
    pub estimated_calls: u64,
    pub savings: f64,
    pub savings_calls: u64,
}
impl Totals {
    pub fn add(&mut self, o: &Self) {
        macro_rules! sum{($($x:ident),*)=>{$(self.$x=self.$x.saturating_add(o.$x);)*}}
        sum!(
            input,
            output,
            read,
            write,
            reasoning,
            calls,
            metered,
            cache_reports,
            write_reports,
            reasoning_reports,
            helpers,
            retries,
            reported_calls,
            estimated_calls,
            savings_calls
        );
        self.reported += o.reported;
        self.estimated += o.estimated;
        self.savings += o.savings;
    }
    pub fn tokens(&self) -> u64 {
        self.input.saturating_add(self.output)
    }
    pub fn parts(&self) -> [u64; 4] {
        let read = self.read.min(self.input);
        let write = self.write.min(self.input - read);
        [self.input - read - write, read, write, self.output]
    }
    pub fn price(&mut self, rate: [f64; 4], explicit_cache: bool) {
        if self.metered == 0 || self.reported_calls != 0 || self.estimated_calls != 0 {
            return;
        }
        self.estimated = self
            .parts()
            .into_iter()
            .zip(rate)
            .map(|(n, r)| n as f64 * r / 1e6)
            .sum();
        self.estimated_calls = self.metered;
        if explicit_cache && self.cache_reports > 0 {
            self.savings = self.read as f64 * (rate[0] - rate[1]).max(0.) / 1e6;
            self.savings_calls = self.cache_reports;
        }
    }
}
pub fn rate(state: &State, model: &str) -> Option<([f64; 4], bool)> {
    if let Some(rate) = state.reporting.rates.get(model) {
        return Some((*rate, true));
    }
    let (scope, tag) = crate::providers::route(model);
    let (i, o) = state
        .tuning
        .get(model)
        .and_then(|t| t.price_in.zip(t.price_out))
        .or_else(|| {
            state
                .providers
                .iter()
                .find(|p| p.id == scope && p.metered())?
                .price(tag)
                .map(|(i, o)| (i * 1e6, o * 1e6))
        })?;
    Some(([i, i, i, o], false))
}
pub fn record(state: &mut State, model: &str, obs: &Observation, chat: Option<u64>) {
    // Relay workers record at the executing device. The caller already has
    // the result in its conversation and must never add another fleet charge.
    if crate::sync::model_relay::is_relay(model) {
        return;
    }
    let at = now();
    let mut t = Totals {
        input: obs.input,
        output: obs.output,
        read: obs.cached_input.unwrap_or(0).min(obs.input),
        write: obs.cache_write.unwrap_or(0),
        reasoning: obs.reasoning_tokens.unwrap_or(0).min(obs.output),
        calls: 1 + u64::from(obs.protocol_retries),
        metered: u64::from(obs.input > 0 || obs.output > 0 || obs.uncached.is_some()),
        helpers: u64::from(obs.helper),
        retries: u64::from(obs.protocol_retries),
        cache_reports: u64::from(obs.cached_input.is_some()),
        write_reports: u64::from(obs.cache_write.is_some()),
        reasoning_reports: u64::from(obs.reasoning_tokens.is_some()),
        ..Default::default()
    };
    if let Some(d) = obs.reported_usd.filter(|n| n.is_finite() && *n >= 0.) {
        t.reported = d;
        t.reported_calls = 1;
    } else if let Some((r, explicit)) = rate(state, model) {
        t.price(r, explicit);
    }
    let source = crate::providers::route(model).0;
    let rows = Arc::make_mut(&mut state.reporting.local);
    let hour = at / 3600 * 3600;
    if rows.last().is_some_and(|r| r.hour != hour) {
        rows.retain(|r| r.hour >= at - RETENTION);
    }
    if let Some(row) = rows
        .iter_mut()
        .rev()
        .take_while(|r| r.hour == hour)
        .find(|r| {
            r.model == model
                && r.chat == chat
                && (r.totals.reported_calls > 0) == (t.reported_calls > 0)
                && (r.totals.estimated_calls > 0) == (t.estimated_calls > 0)
        })
    {
        row.totals.add(&t);
    } else {
        rows.push(Row {
            hour,
            model: model.to_owned(),
            chat,
            source: source.into(),
            totals: t,
        });
    }
}

/// Normalize once at the boundary. Anthropic input excludes both cache
/// categories. OpenAI totals include them. Reasoning is part of output.
pub fn counts(obs: &mut Observation, v: &Value, claude: bool) {
    let read = v["cache_read_input_tokens"]
        .as_u64()
        .or_else(|| v["cached_input_tokens"].as_u64())
        .or_else(|| v["input_tokens_details"]["cached_tokens"].as_u64())
        .or_else(|| v["prompt_tokens_details"]["cached_tokens"].as_u64());
    obs.cached_input = read.or(obs.cached_input);
    obs.cache_write = v["cache_creation_input_tokens"]
        .as_u64()
        .or_else(|| v["cache_write_input_tokens"].as_u64())
        .or(obs.cache_write);
    obs.reasoning_tokens = v["reasoning_output_tokens"]
        .as_u64()
        .or_else(|| v["completion_tokens_details"]["reasoning_tokens"].as_u64())
        .or_else(|| v["output_tokens_details"]["reasoning_tokens"].as_u64())
        .or_else(|| v["output_tokens_details"]["thinking_tokens"].as_u64())
        .or(obs.reasoning_tokens);
    if let Some(n) = v["input_tokens"]
        .as_u64()
        .or_else(|| v["prompt_tokens"].as_u64())
    {
        obs.uncached = Some(n);
        obs.input = n;
    }
    if claude && (obs.uncached.is_some() || obs.cached_input.is_some() || obs.cache_write.is_some())
    {
        obs.input = obs
            .uncached
            .unwrap_or(0)
            .saturating_add(obs.cached_input.unwrap_or(0))
            .saturating_add(obs.cache_write.unwrap_or(0));
    }
    if let Some(n) = v["output_tokens"]
        .as_u64()
        .or_else(|| v["completion_tokens"].as_u64())
    {
        obs.output = n;
    }
}

pub const SOURCES: [&str; 6] = [
    "Codex",
    "Claude",
    "codex",
    "claude-code",
    "opencode",
    "hermes",
];
pub static FOREGROUND: tokio::sync::Notify = tokio::sync::Notify::const_new();
pub struct Refresh {
    when: tokio::time::Instant,
    last: Option<tokio::time::Instant>,
    task: Option<tokio::task::JoinHandle<Update>>,
    pending: bool,
}
type Update = (
    BTreeMap<String, accounts::Snapshot>,
    Option<anyhow::Result<history::History>>,
);
impl Default for Refresh {
    fn default() -> Self {
        Self {
            when: tokio::time::Instant::now(),
            last: None,
            task: None,
            pending: false,
        }
    }
}
impl Drop for Refresh {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}
impl Refresh {
    pub fn wake(&mut self, manual: bool) {
        let t = tokio::time::Instant::now();
        if self
            .last
            .is_none_or(|l| t.duration_since(l).as_secs() >= if manual { 10 } else { 60 })
        {
            self.when = t;
        }
    }
    pub fn command(&mut self, r: &mut Reports, args: &str) -> anyhow::Result<String> {
        let (name, enabled): (String, bool) = serde_json::from_str(args)?;
        if name == "open" {
            if r.accounts_initialized {
                return Ok(String::new());
            }
            r.accounts_initialized = true;
            use crate::engine::cli_helpers::Cli;
            for (source, cli) in [("Codex", Cli::Codex), ("Claude", Cli::Claude)] {
                if cli.find().is_ok() {
                    r.enabled.insert(source.into());
                }
            }
            self.pending = true;
            return Ok(String::new());
        } else if name == "share" {
            r.share = enabled;
            if !enabled {
                r.peers.clear();
            }
        } else {
            anyhow::ensure!(SOURCES.contains(&name.as_str()), "Unknown usage source");
            if matches!(name.as_str(), "Codex" | "Claude") {
                r.accounts_initialized = true;
            }
            if enabled {
                r.enabled.insert(name);
            } else {
                r.enabled.remove(&name);
                r.accounts.remove(&name);
                Arc::make_mut(&mut r.history).remove(&name);
            }
        }
        self.pending = true;
        Ok("Usage sources updated".into())
    }
    pub fn tick(&mut self, r: &mut Reports) {
        let t = tokio::time::Instant::now();
        if r.enabled.is_empty() || self.task.is_some() || (!self.pending && t < self.when) {
            return;
        }
        self.pending = false;
        self.last = Some(t);
        self.when = t + std::time::Duration::from_secs(300);
        let config = r.clone();
        r.updating = true;
        self.task = Some(tokio::spawn(async move {
            let check = |name: &'static str| {
                let c = &config;
                async move {
                    if !c.enabled.contains(name) {
                        return None;
                    }
                    let s = accounts::check(name).await.unwrap_or_else(|err| {
                        let mut s = c.accounts.get(name).cloned().unwrap_or_default();
                        s.error = Some(err.to_string());
                        s
                    });
                    Some((name.to_string(), s))
                }
            };
            let (codex, claude, history) =
                tokio::join!(check("Codex"), check("Claude"), history::scan(&config));
            ([codex, claude].into_iter().flatten().collect(), history)
        }));
    }
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    pub async fn wait(&mut self) -> Result<Update, tokio::task::JoinError> {
        self.task.as_mut().unwrap().await
    }
    pub fn finish(&mut self, r: &mut Reports, result: Result<Update, tokio::task::JoinError>) {
        self.task = None;
        r.updating = false;
        let Ok((accounts, history)) = result else {
            r.scan_error = Some("Usage refresh interrupted".into());
            return;
        };
        for (name, s) in accounts {
            if r.enabled.contains(&name) {
                r.accounts.insert(name, s);
            }
        }
        if let Some(result) = history {
            match result {
                Ok(mut h) => {
                    h.retain(|name, _| r.enabled.contains(name));
                    r.history = Arc::new(h);
                    r.scan_error = None;
                }
                Err(err) => r.scan_error = Some(err.to_string()),
            }
        }
    }
}
