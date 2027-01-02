use crate::{
    providers::route,
    state::{Mode, State, Task},
};
use anyhow::{Context, Result, bail, ensure};
mod usage_resume;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub const FIVE_HOURS: i64 = 18000;
pub const WEEK: i64 = 604800;
pub(crate) const DISCONNECTED: &str = "All eligible models disconnected during this request";
pub fn now() -> i64 {
    Utc::now().timestamp()
}
pub fn local_time(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map(|v| v.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "Unknown".into())
}
pub fn parse_local(s: &str) -> Result<i64> {
    Local
        .from_local_datetime(
            &NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M")
                .context("Use YYYY-MM-DD HH:MM in local time")?,
        )
        .single()
        .context("Choose a local time outside the daylight-saving transition")
        .map(|v| v.timestamp())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(default)]
    pub skill: Option<(String, String)>,
    pub id: u64,
    pub title: String,
    pub prompt: String,
    pub model: String,
    pub next: i64,
    pub interval: i64,
    pub enabled: bool,
    pub chat: u64,
    pub chain: Vec<String>,
}

/// A schedule can repeat. Each admitted occurrence gets its own ID, while each
/// model or tool step can have a different queue ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Running,
    WaitingApproval,
    WaitingInput,
    Held,
    Done,
    Failed,
    Cancelled,
    Interrupted,
}

impl RunStatus {
    pub fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::WaitingApproval | Self::WaitingInput | Self::Held)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::WaitingApproval => "Waiting for approval",
            Self::WaitingInput => "Waiting for input",
            Self::Held => "Held",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Interrupted => "Interrupted",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ScheduleRun {
    pub id: u64,
    pub schedule: u64,
    pub chat: u64,
    pub title: String,
    pub model: String,
    pub due: i64,
    pub started: i64,
    pub finished: Option<i64>,
    pub status: RunStatus,
    pub detail: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Rule {
    pub scope: String,
    pub period: i64,
    pub cap: u32,
    pub percent: u32,
    pub used: u32,
    pub reset: i64,
    #[serde(default)]
    pub pause: bool,
}
impl Rule {
    pub(crate) fn applies(&self, model:&str,accounts:&BTreeMap<String,String>)->bool {
        let provider=route(model).0;
        self.scope==model || self.scope==provider || accounts.get(provider)==Some(&self.scope)
    }

    fn hits_after(&self, model: &str, additional: u32, accounts:&BTreeMap<String,String>) -> bool {
        self.applies(model,accounts)
            && u64::from(self.used.saturating_add(additional)) * 100
                >= u64::from(self.cap) * u64::from(self.percent)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Limit {
    pub reset: Option<i64>,
    /// A local retry deadline, never displayed as a provider-reported reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_at: Option<i64>,
    pub reason: String,
}
impl Limit {
    fn deadline(&self) -> Option<i64> { self.reset.or(self.check_at) }
}

pub(crate) const RETRY_MINUTES: [u16; 11] = [
    15, 30, 60, 180, 1440, 2880, 4320, 5760, 7200, 8640, 10080,
];

pub(crate) fn interval_label(minutes: u16) -> String {
    match minutes {
        1440 => "1 day".into(),
        2880.. => format!("{} days", minutes / 1440),
        _ => format!("{minutes} minutes"),
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Meter {
    pub attempts: u64,
    pub input: u64,
    pub output: u64,
}
#[derive(Default)]
pub struct Observation {
    pub(crate) privacy: crate::privacy::Settings,
    pub(crate) privacy_aliases: Vec<u64>,
    pub(crate) inspection: Option<crate::compaction::Inspection>,
    /// Resolved for this dispatch, including the actual weights and cache formats.
    pub(crate) quant: crate::generation::quant::Quantization,
    pub(crate) run: Option<crate::engine::run_limits::Charge>,
    pub(crate) billing_route: Option<String>,
    pub(crate) cached_input: Option<u64>,
    pub(crate) cache_write: Option<u64>,
    pub(crate) reasoning_tokens: Option<u64>,
    pub(crate) reported_usd: Option<f64>,
    pub(crate) uncached: Option<u64>,
    pub(crate) helper: bool,
    pub(crate) protocol_retries: u32,
    pub prompt_resources: Vec<String>,
    /// Only the preparatory call requests a structured task brief on supporting providers.
    pub preparing_brief: bool,
    pub reviewing_step: bool,
    pub routing_follow_up: bool,
    pub helper_references: usize,
    /// Optional output limit supplied by an inference client.
    pub max_output_tokens: Option<u64>,
    /// Soft target for a continuation of this reply only. Never overrides a cap.
    pub(crate) retry_output: Option<u64>,
    pub output_budget: Option<u64>,
    pub output_limited: bool,
    pub rate: Option<f64>,
    pub window: Option<u64>,
    pub headers: Vec<String>,
    /// Usage windows the provider reported with this response.
    pub windows: Vec<crate::usage::Window>,
    pub limit: Option<Limit>,
    pub rejected: bool,
    pub input: u64,
    pub output: u64,
    /// Advanced model settings to apply to this request.
    pub tuning: crate::state::Tuning,
}
impl Observation {
    pub fn http(&mut self, response: &reqwest::Response, threshold: u32) {
        self.headers = crate::usage::header_stats(response.headers());
        self.windows = crate::usage::header_windows(response.headers(), now());
        self.rejected = response.status().as_u16() == 429;
        self.limit = provider_limit(
            response.headers(),
            response.status().as_u16(),
            threshold,
            now(),
        );
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Wake {
    pub task: u64,
    pub at: i64,
    pub reason: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Automation {
    #[serde(skip)]
    pub(crate) accounts:BTreeMap<String,String>,
    pub cloud_usage: crate::usage::CloudUsage,
    pub provider_stats: BTreeMap<String, (i64, Vec<String>)>,
    /// Usage windows each provider last reported in a response, with when.
    pub provider_windows: BTreeMap<String, (i64, Vec<crate::usage::Window>)>,
    /// Each request Spindle sent to a provider: time, input and output tokens (8 days).
    pub activity: BTreeMap<String, Vec<(i64, u64, u64)>>,
    pub meters: BTreeMap<String, Meter>,
    pub schedules: Vec<Schedule>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub runs: BTreeMap<u64, ScheduleRun>,
    pub chain: Vec<String>,
    pub fallback_on_disconnect: bool,
    pub rules: Vec<Rule>,
    pub limits: BTreeMap<String, Limit>,
    pub auto_resume: bool,
    pub retry_minutes: u16,
    pub wake: Option<Wake>,
    pub background: bool,
    pub events: Vec<String>,
    pub reported_percent: u32,
}
impl Default for Automation {
    fn default() -> Self {
        Self {
            accounts:Default::default(),
            cloud_usage: Default::default(),
            provider_stats: Default::default(),
            provider_windows: Default::default(),
            activity: Default::default(),
            meters: BTreeMap::new(),
            schedules: vec![],
            runs: BTreeMap::new(),
            chain: vec![],
            fallback_on_disconnect: false,
            rules: vec![],
            limits: BTreeMap::new(),
            auto_resume: true,
            retry_minutes: 30,
            wake: None,
            background: false,
            events: vec![],
            reported_percent: 100,
        }
    }
}

impl Automation {
    pub(crate) fn schedule_for(&self, id: u64, chat: u64) -> Option<u64> {
        self.runs.get(&id).filter(|r| r.chat == chat && r.status.active()).map(|r| r.schedule)
    }

    pub(crate) fn update_run(&mut self, id: u64, status: RunStatus, detail: &str) {
        let Some(run) = self.runs.get_mut(&id).filter(|r| r.status.active()) else { return };
        if run.status == status && run.detail == detail { return; }
        run.status = status;
        run.detail = detail.chars().take(360).collect();
        if !status.active() {
            run.finished = Some(now());
            let outcome = if status == RunStatus::Done { "Finished" } else { status.label() };
            let event = format!("{outcome} schedule #{} in chat #{} with {} (run #{id})",
                run.schedule, run.chat, run.model);
            self.record(event);
            // Bound history without ever losing a run that can still resume.
            while self.runs.len() > 100 {
                let Some(old) = self.runs.values().find(|r| !r.status.active()).map(|r| r.id) else { break };
                self.runs.remove(&old);
            }
        }
    }

    pub(crate) fn bind_accounts(&mut self,providers:&[crate::providers::Provider]){
        self.accounts=providers.iter().filter_map(|p|Some((p.id.clone(),p.plan_scope()?))).collect();
    }

    /// How much of the tightest configured usage budget for this model is spent, 0.0 to 1.0.
    pub fn pressure(&self, model: &str) -> Option<f64> {
        self.rules
            .iter()
            .filter(|r| r.cap > 0 && r.applies(model,&self.accounts))
            .map(|r| f64::from(r.used) / f64::from(r.cap))
            .reduce(f64::max)
    }

    pub fn record(&mut self, s: impl AsRef<str>) {
        self.events
            .push(format!("{}  {}", local_time(now()), s.as_ref()));
        if self.events.len() > 64 {
            self.events.remove(0);
        }
    }
    fn next_check(&self, t: i64) -> Option<i64> {
        let minutes = if RETRY_MINUTES.contains(&self.retry_minutes) { self.retry_minutes } else { 30 };
        self.auto_resume.then(|| t.saturating_add(i64::from(minutes) * 60))
    }

    pub(crate) fn record_limit(&mut self, provider: &str, mut limit: Limit, t: i64) {
        // A concurrent rejection with less information must not shorten a known wait.
        let previous = self.limits.get(provider).and_then(|l| l.reset).filter(|at| *at > t);
        limit.reset = limit.reset.filter(|at| *at > t).max(previous);
        limit.check_at = if limit.reset.is_none() { self.next_check(t) } else { None };
        self.record(format!("{provider} · {}", limit.reason));
        self.limits.insert(provider.into(), limit);
    }

    fn roll(&mut self, t: i64) {
        for rule in &mut self.rules {
            if rule.reset <= t {
                rule.reset += ((t - rule.reset) / rule.period + 1) * rule.period;
                rule.used = 0;
            }
        }
        let next = self.next_check(t);
        self.limits.retain(|_, v| {
            if v.deadline().is_none() { v.check_at = next; }
            v.deadline().is_none_or(|r| r > t)
        });
    }
    fn limit(&self, model: &str, time: i64) -> Option<Limit> {
        let provider = route(model).0;
        let mut limits = self
            .rules
            .iter()
            .filter(|r| r.hits_after(model,0,&self.accounts))
            .map(|r| Limit {
                reset: Some(r.reset),
                check_at: None,
                reason: format!(
                    "{} reached {}% of its {}-request budget",
                    if r.scope.starts_with("chatgpt-account-") {"ChatGPT account"} else {&r.scope}, r.percent, r.cap
                ),
            })
            .collect::<Vec<_>>();
        if provider == "ollama-cloud"
            && let Some(mut limit) = self.cloud_usage.limit(self.reported_percent, time)
        {
            if limit.reset.is_none() { limit.check_at = self.next_check(time); }
            limits.push(limit);
        }
        if let Some(l) = self.limits.get(provider) {
            limits.push(l.clone());
        }
        limits
            .into_iter()
            .max_by_key(|l| l.deadline().unwrap_or(i64::MAX))
    }
    pub fn select(
        &mut self,
        primary: &str,
        chain: &[String],
        disconnected: &[String],
        t: i64,
    ) -> std::result::Result<String, Limit> {
        self.roll(t);
        let mut blocks = Vec::new();
        for model in std::iter::once(primary).chain(chain.iter().map(String::as_str)) {
            if let Some(limit) = self.limit(model, t) {
                if self.rules.iter().any(|r| r.pause && r.hits_after(model,0,&self.accounts)) {
                    return Err(limit);
                }
                blocks.push(limit);
            } else if !disconnected.iter().any(|failed| failed == model) {
                return Ok(model.into());
            }
        }
        Err(blocks
            .into_iter()
            .min_by_key(|l| l.deadline().unwrap_or(i64::MAX))
            .unwrap_or_else(|| Limit {reset: None, check_at: None, reason: DISCONNECTED.into()}))
    }
    pub fn debit(&mut self, model: &str) {
        self.meters.entry(model.into()).or_default().attempts += 1;
        for r in &mut self.rules {
            if r.applies(model,&self.accounts) {
                r.used = r.used.saturating_add(1);
            }
        }
    }

    /// Leave at least one request available for the user's actual reply.
    pub(crate) fn can_run_helpers(&self, model: &str, calls: u32) -> bool {
        !self.rules.iter().any(|rule| rule.hits_after(model, calls,&self.accounts))
    }
    pub fn recover(&mut self, t: i64) {
        self.roll(t);
    }
}

const PROVIDER_HOLD: &str = "Provider hold: ";

pub(crate) fn usage_wait(task: &Task) -> bool {
    task.hold_reason.as_deref().is_some_and(|s| s.starts_with(PROVIDER_HOLD))
}

pub(crate) fn manual_hold(task: &Task) -> bool {
    task.hold_reason.as_deref().is_some_and(|reason|
        reason == crate::engine::CHAT_PAUSED || (usage_wait(task) && task.retry_at.is_none())
            || crate::engine::preflight::held(task) || crate::engine::run_limits::held(task))
}

/// Keep the original request, tool results, and partial continuation in the same queue slot.
pub(crate) fn hold_provider(state: &mut State, limit: &Limit) -> String {
    let task = state.queue.front_mut().expect("selected task");
    let notice = set_usage_wait(task, limit, state.automation.auto_resume);
    let id = task.run_id();
    state.automation.update_run(id, RunStatus::Held, &notice);
    state.automation.record(&notice);
    notice
}

fn set_usage_wait(task: &mut Task, limit: &Limit, enabled: bool) -> String {
    task.retry_at = limit.deadline().filter(|_| enabled);
    let timing = match task.retry_at {
        Some(at) if limit.reset.is_some() => format!("Resumes {}", local_time(at)),
        Some(at) => format!("Next check {}", local_time(at)),
        None if !enabled => "Auto-resume is off".into(),
        None => "Resume manually".into(),
    };
    let notice = format!("{PROVIDER_HOLD}{} · {timing}", limit.reason);
    task.hold_reason = Some(notice.clone());
    notice
}

pub(crate) fn cancel_chat_tool(state: &mut State, chat: u64) {
    if let Some(id) = state.automation.runs.values().find(|r| r.chat == chat && r.status.active()).map(|r| r.id) {
        state.automation.update_run(id, RunStatus::Cancelled, "Stopped during the tool action.");
    }
}

/// A stored queue is normally held after a restart. An explicit timer, an
/// individual hold, or a persisted tool result awaiting its first model call
/// is safe to handle independently. Never replay an in-flight tool.
pub(crate) fn recover_runs(state: &mut State) {
    // Older sessions stored the schedule on the queued task only. Preserve its
    // identity on manual resume without inventing a successful past result.
    for q in &state.queue {
        let Some(schedule) = q.schedule else { continue };
        let chat = q.origin.unwrap_or(state.chat_id);
        let id = q.run_id();
        if state.automation.runs.contains_key(&id) { continue; }
        let started = q.queued_at.unwrap_or_else(now);
        let title = state.automation.schedules.iter().find(|s| s.id == schedule && s.chat == chat)
            .map(|s| s.title.clone()).unwrap_or_else(|| format!("Schedule #{schedule}"));
        state.automation.runs.insert(id, ScheduleRun {
            id, schedule, chat, title, model: q.model.clone(), due: started, started,
            finished: None, status: RunStatus::Held, detail: "Recovered scheduled task.".into(),
        });
    }
    let recoverable = |q: &Task| {
        q.retry_at.is_some() || manual_hold(q) ||
            (q.tool_result && q.hold_reason.is_none() && state.automation.runs.get(&q.run_id())
                .is_some_and(|r| r.status == RunStatus::Queued && q.origin == Some(r.chat) && q.schedule == Some(r.schedule)))
    };
    // A quota timer must not replay unrelated requests interrupted by shutdown.
    // Give those requests their own manual hold before releasing the startup lock.
    if state.held && state.queue.iter().any(|q| usage_wait(q) || crate::engine::run_limits::held(q)) {
        for task in &mut state.queue {
            if !recoverable(task) && task.hold_reason.is_none() {
                task.hold_reason = Some(crate::engine::CHAT_PAUSED.into());
            }
        }
    }
    if state.held && !state.queue.is_empty() && state.queue.iter().all(recoverable) {
        state.held = false;
    }
    reconcile(state, |_| false);
}

/// Resolve non-terminal state after asynchronous tool completions, permission
/// decisions and restart. An empty queue alone never implies success.
pub(crate) fn reconcile(state: &mut State, working: impl Fn(u64) -> bool) {
    if state.automation.runs.is_empty() { return; }
    let active: Vec<_> = state.automation.runs.values().filter(|r| r.status.active())
        .map(|r| (r.id, r.chat)).collect();
    for (id, chat) in active {
        let (status, detail) = if let Some(task) = state.queue.iter().find(|q| q.run_id() == id && q.origin == Some(chat)) {
            if let Some(reason) = task.hold_reason.as_deref() {
                (RunStatus::Held, reason)
            } else if state.held {
                (RunStatus::Held, "Review interrupted work before resuming.")
            } else if working(chat) {
                (RunStatus::Running, "Waiting for the model.")
            } else {
                (RunStatus::Queued, "Waiting for the next model step.")
            }
        } else if let Some(p) = state.requests.iter().find(|p| p.chat == chat) {
            if p.approved {
                (RunStatus::Running, "Waiting for a tool.")
            } else {
                (RunStatus::WaitingApproval, "Review the tool request in this chat.")
            }
        } else if working(chat) || state.space.as_ref().is_some_and(|s| s.remote.waiting_in(chat)) {
            (RunStatus::Running, "Waiting for a tool.")
        } else if state.browser_reads.contains_key(&chat)
            || state.thread_data(chat).is_some_and(|(thread, _)| !thread.questions.is_empty()) {
            (RunStatus::WaitingInput, "Open the chat to continue.")
        } else {
            (RunStatus::Interrupted, "No final response was saved. Review this chat before retrying.")
        };
        state.automation.update_run(id, status, detail);
    }
}

fn available_chat(state: &State, chat: u64) -> bool {
    !state.queue.iter().any(|q| q.origin.unwrap_or(state.chat_id) == chat)
        && !state.requests.iter().any(|p| p.chat == chat)
        && !state.browser_reads.contains_key(&chat)
        && !state.automation.runs.values().any(|r| r.chat == chat && r.status.active())
        && !state.space.as_ref().is_some_and(|s| s.remote.waiting_in(chat))
        && state.thread_data(chat).is_some_and(|(thread, _)| thread.questions.is_empty())
}

pub fn due(state: &mut State, t: i64) -> bool {
    due_when(state, t, |_| true)
}

/// One invocation of --run-due owns a single occurrence, including all its
/// follow-ups. Never promote a different manual request in the same chat.
pub(crate) fn background_run(state: &mut State, models: &[String], time: i64) -> Option<(u64, u64)> {
    let resume = (!state.held).then(|| state.queue.iter().position(|q| {
        q.tool_result && q.hold_reason.is_none() && q.retry_at.is_none()
            && state.automation.runs.get(&q.run_id()).is_some_and(|r| {
                r.status == RunStatus::Queued && q.origin == Some(r.chat) && q.schedule == Some(r.schedule)
                    && !state.requests.iter().any(|p| p.chat == r.chat)
            })
    })).flatten();
    if let Some(index) = resume {
        let task = state.queue.remove(index)?;
        state.queue.push_front(task);
    } else if !due(state, time) {
        let before = state.serial;
        let message = crate::bobbins::due(state, models, time)?;
        state.automation.record(message);
        if state.queue.front().is_none_or(|q| q.id <= before) { return None; }
    }
    let task = state.queue.front()?;
    Some((task.run_id(), task.origin.unwrap_or(state.chat_id)))
}

pub(crate) fn due_when(state: &mut State, t: i64, available: impl Fn(u64) -> bool) -> bool {
    if let Some(w) = &state.automation.wake {
        if state.queue.front().map(|q| q.id) != Some(w.task) {
            state.automation.wake = None;
        } else if w.at <= t {
            state.automation.wake = None;
            state.held = false;
            return true;
        }
    }
    // A timed task can also be resumed by the scheduled process after Spindle exits.
    // Preserve FIFO within its chat even if another chat occupies the queue head.
    let mut seen = std::collections::BTreeSet::new();
    if let Some(index) = state.queue.iter().position(|q| {
        let chat = q.origin.unwrap_or(state.chat_id);
        seen.insert(chat) && q.retry_at.is_some_and(|at| at <= t) && available(chat)
            && !(state.held && usage_wait(q))
            && !(state.held && state.bobbins.runs.get(&chat).is_some_and(|r| r.check_back_at == q.retry_at))
            && !manual_hold(q) && !state.requests.iter().any(|p| p.chat == chat)
            && !state.browser_reads.contains_key(&chat)
            && !state.space.as_ref().is_some_and(|s| s.remote.waiting_in(chat))
    }) {
        let task = state.queue.remove(index).expect("queued task");
        state.queue.push_front(task);
        state.held = false;
        return true;
    }
    if state.held {
        return false;
    }
    let Some(index) = state
        .automation
        .schedules
        .iter()
        .enumerate()
        .filter(|(_, s)| s.enabled && s.next <= t && available(s.chat) && available_chat(state, s.chat))
        .min_by_key(|(_, s)| (s.next, s.id))
        .map(|(index, _)| index)
    else {
        return false;
    };
    let s = &mut state.automation.schedules[index];
    let due = if s.interval == 0 { s.next } else { t - (t - s.next) % s.interval };
    if s.interval == 0 {
        s.enabled = false;
    } else {
        s.next += ((t - s.next) / s.interval + 1) * s.interval;
    }
    state.serial += 1;
    state.automation.runs.insert(state.serial, ScheduleRun {
        id: state.serial, schedule: s.id, chat: s.chat, title: s.title.clone(),
        model: s.model.clone(), due, started: t, finished: None,
        status: RunStatus::Queued, detail: "Waiting for the first model step.".into(),
    });
    state.queue.push_front(Task {
        run_id: Some(state.serial),
        parent_model: None,
        helper_conversation: None,
        coordinating_swarm: None,
        subagent: false,
        queued_follow_up: false,
        queued_at: Some(t),
        steps: 0,
        tool_result: false,
        pastes: vec![],
        images: vec![],
        continuation: Default::default(),
        hold_reason: None,
        retry_at: None,
        id: state.serial,
        text: s.prompt.clone(),
        model: s.model.clone(),
        mode: Mode::Chat,
        context: s
            .skill
            .as_ref()
            .map(|(_, definition)| format!("User-selected skill:\n{definition}"))
            .unwrap_or_default(),
        steering: vec![],
        skill: s.skill.clone(),
        chain: s.chain.clone(),
        disconnected: vec![],
        origin: Some(s.chat),
        schedule: Some(s.id),
        actual: None,
    });
    let event = format!("Started schedule #{} in chat #{} with {} (run #{})", s.id, s.chat, s.model, state.serial);
    state.automation.record(event);
    true
}

pub fn next_tick(state: &State, t: i64) -> std::time::Duration {
    let next = state
        .automation
        .wake
        .iter()
        .map(|w| w.at)
        .chain(state.queue.iter().filter_map(|q| q.retry_at).filter(|at| *at > t))
        .chain(
            state
                .automation
                .schedules
                .iter()
                .filter(|s| s.enabled && !state.held && available_chat(state, s.chat))
                .map(|s| s.next),
        )
        .chain((!state.held).then(|| crate::bobbins::next(state)).flatten())
        .min();
    std::time::Duration::from_secs(
        next.map(|n| n.saturating_sub(t).clamp(1, 60) as u64)
            .unwrap_or(86400),
    )
}

impl crate::engine::Engine {
    pub fn automation_command(&mut self, cmd: &str, args: &str) -> Result<String> {
        let (action, rest) = args.split_once(' ').unwrap_or((args, ""));
        let time = now();
        match (cmd, action) {
            ("/automation", "" | "list") => Ok(self
                .state
                .automation
                .schedules
                .iter()
                .map(|s| {
                    format!(
                        "#{}  {}  {}  {}",
                        s.id,
                        s.title,
                        local_time(s.next),
                        if s.enabled { "enabled" } else { "paused" }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")),
            ("/automation", "add") => {
                let (title, prompt, model, next, interval): (String, String, String, i64, i64) =
                    serde_json::from_str(rest).context(
                        "Expected [title, prompt, model, first Unix timestamp, interval seconds]",
                    )?;
                ensure!(
                    !title.trim().is_empty()
                        && title.len() <= 160
                        && !prompt.trim().is_empty()
                        && prompt.len() <= 9000,
                    "Enter a title and prompt within the task size limits"
                );
                ensure!(self.models.contains(&model), "Choose an available model");
                let (prompt, skill) =
                    if let Some(invocation) = prompt.trim_start().strip_prefix('/') {
                        let (name, task) = invocation
                            .split_once(char::is_whitespace)
                            .context("Use /skill followed by an assignment")?;
                        let definition =
                            self.state.skill_definition(name).context(
                                "A scheduled slash command must name an available skill",
                            )?;
                        ensure!(
                            !task.trim().is_empty() && task.len() + definition.len() <= 9000,
                            "Supply an assignment within the skill’s input limit"
                        );
                        (
                            task.trim().to_owned(),
                            Some((name.to_owned(), definition.to_owned())),
                        )
                    } else {
                        (prompt, None)
                    };
                ensure!(
                    next > time
                        && next <= time + 10 * 365 * 86400
                        && (interval == 0 || (60..=365 * 86400).contains(&interval)),
                    "Choose a future time within ten years and a repeat interval of one minute to one year"
                );
                self.state.serial += 1;
                let id = self.state.serial;
                self.state.automation.schedules.push(Schedule {
                    skill,
                    id,
                    title,
                    prompt,
                    model,
                    next,
                    interval,
                    enabled: true,
                    chat: self.state.chat_id,
                    chain: self.state.automation.chain.clone(),
                });
                Ok(format!("Scheduled #{id} for {}", local_time(next)))
            }
            ("/automation", "enable" | "pause" | "remove") => {
                let id = rest.parse::<u64>()?;
                let schedules = &mut self.state.automation.schedules;
                let index = schedules
                    .iter()
                    .position(|s| s.id == id)
                    .context("Unknown schedule")?;
                if action == "remove" {
                    schedules.remove(index);
                } else {
                    ensure!(
                        action == "pause"
                            || schedules[index].interval > 0
                            || schedules[index].next > time,
                        "Choose a new time for a past one-time schedule"
                    );
                    schedules[index].enabled = action == "enable";
                }
                Ok(format!("Updated schedule #{id}"))
            }
            ("/automation", "background") => {
                ensure!(
                    matches!(rest, "on" | "off"),
                    "Use /automation background on or off"
                );
                let enabled = rest == "on";
                background(&self.root, enabled)?;
                self.state.automation.background = enabled;
                Ok("Windows background scheduling updated".into())
            }
            ("/defer", _) => {
                let at = parse_local(args)?;
                ensure!(at > time, "Choose a future time");
                let task = self.state.queue.iter_mut().find(|q| q.origin.unwrap_or(self.state.chat_id) == self.state.chat_id).context("No outstanding task in this chat")?;
                task.retry_at = Some(at);
                task.hold_reason = Some(format!("Scheduled for {}", local_time(at)));
                Ok(format!("Held task #{} until {}", task.id, local_time(at)))
            }
            ("/fallback", "") => Ok(format!(
                "Fallback order: {}",
                self.state.automation.chain.join(" → ")
            )),
            ("/fallback", "set" | "clear") => {
                let chain: Vec<String> = if action == "clear" {
                    vec![]
                } else {
                    rest.split_whitespace().map(String::from).collect()
                };
                for (i, m) in chain.iter().enumerate() {
                    ensure!(
                        self.models.contains(m) && !chain[..i].contains(m),
                        "Choose distinct, connected fallback models"
                    );
                }
                self.state.automation.chain = chain;
                Ok("Fallback order saved for new tasks and schedules".into())
            }
            ("/fallback", "disconnects") => {
                self.state.automation.fallback_on_disconnect = match rest {
                    "on" => true,
                    "off" => false,
                    _ => bail!("Use /fallback disconnects on or off"),
                };
                Ok(format!("Fallback on provider disconnects is {rest}"))
            }
            ("/quota", "resume") => usage_resume::configure(&mut self.state, rest, time),
            ("/quota", "retry" | "cancel") => self.usage_action(action, rest),
            ("/quota", "threshold") => {
                let n = rest.parse()?;
                ensure!((1..=100).contains(&n), "Enter a percentage from 1 to 100");
                self.state.automation.reported_percent = n;
                Ok(format!("Hold at {n}% reported usage"))
            }
            ("/quota", "set") => {
                let r: Rule = serde_json::from_str(rest)?;
                ensure!(
                    self.models
                        .iter()
                        .any(|m| r.applies(m,&self.state.automation.accounts)),
                    "Choose a connected account, provider or model"
                );
                ensure!(
                    matches!(r.period, FIVE_HOURS | WEEK)
                        && r.cap > 0
                        && (1..=100).contains(&r.percent)
                        && r.reset > time
                        && r.reset <= time + r.period + 60,
                    "Check the cap, percentage and next reset within the selected window"
                );
                self.state
                    .automation
                    .rules
                    .retain(|v| v.scope != r.scope || v.period != r.period);
                self.state.automation.rules.push(r);
                Ok("Request budget saved".into())
            }
            ("/quota", "remove") => {
                let (scope, period) = rest.rsplit_once(' ').context("Choose a budget to remove")?;
                let period = period.parse::<i64>()?;
                self.state
                    .automation
                    .rules
                    .retain(|r| r.scope != scope || r.period != period);
                Ok("Request budget removed".into())
            }
            ("/quota", "clear") => {
                ensure!(
                    self.state.automation.limits.remove(rest).is_some(),
                    "Choose an active provider hold"
                );
                Ok("Provider hold cleared. Resume the queue to retry.".into())
            }
            _ => anyhow::bail!(
                "Use the Automations page for schedules, fallback order and usage limits"
            ),
        }
    }
}

fn duration_seconds(value: &str) -> Option<i64> {
    let mut rest = value;
    let mut total = 0f64;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        let n = rest[..end].parse::<f64>().ok()?;
        rest = &rest[end..];
        let (unit, scale) = if rest.starts_with("ms") {
            ("ms", 0.001)
        } else if rest.starts_with('s') {
            ("s", 1.)
        } else if rest.starts_with('m') {
            ("m", 60.)
        } else if rest.starts_with('h') {
            ("h", 3600.)
        } else if rest.starts_with('d') {
            ("d", 86400.)
        } else if rest.starts_with('w') {
            ("w", WEEK as f64)
        } else if rest.is_empty() {
            ("", 1.)
        } else {
            return None;
        };
        total += n * scale;
        rest = &rest[unit.len()..];
    }
    (total > 0. && total.is_finite()).then(|| (total.ceil() as i64).clamp(1, 31_536_000))
}
pub(crate) fn reset_time(v: &str, t: i64) -> Option<i64> {
    let v = v.trim();
    if let Ok(epoch) = v.parse::<i64>() && epoch >= 1_000_000_000 {
        return usage_resume::timestamp(epoch, t);
    }
    DateTime::parse_from_rfc3339(v)
        .or_else(|_| DateTime::parse_from_rfc2822(v))
        .map(|d| d.timestamp())
        .ok()
        .filter(|at| *at > t)
        .or_else(|| duration_seconds(v).map(|n| t + n))
}
pub fn provider_limit(
    headers: &reqwest::header::HeaderMap,
    status: u16,
    threshold: u32,
    t: i64,
) -> Option<Limit> {
    let val = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
    let mut resets = vec![];
    let mut hit = false;
    for window in ["primary", "secondary"] {
        let used = val(&format!("x-codex-{window}-used-percent")).and_then(|v| v.parse::<f64>().ok());
        if used.is_some_and(|n| n >= f64::from(threshold)) || (status == 429 && used.is_none())
        {
            hit = true;
            resets.push(val(&format!("x-codex-{window}-reset-at"))
                .and_then(|v| usage_resume::absolute_reset(v, t))
                .or_else(|| val(&format!("x-codex-{window}-reset-after-seconds"))
                    .and_then(|v| reset_time(v, t))));
        }
    }
    for prefix in ["x-ratelimit", "anthropic-ratelimit"] {
        for unit in ["requests", "tokens", "input-tokens", "output-tokens"] {
            let name = |field: &str| {
                if prefix == "x-ratelimit" {
                    format!("{prefix}-{field}-{unit}")
                } else {
                    format!("{prefix}-{unit}-{field}")
                }
            };
            let cap = val(&name("limit")).and_then(|n| n.parse::<f64>().ok());
            let left = val(&name("remaining")).and_then(|n| n.parse::<f64>().ok());
            if left.is_some_and(|l| {
                l <= 0. || cap.is_some_and(|c| c > 0. && (c - l) * 100. >= c * f64::from(threshold))
            }) || (status == 429 && left.is_none()) {
                hit = true;
                resets.push(val(&name("reset")).and_then(|s| reset_time(s, t)));
            }
        }
    }
    let retry = val("retry-after").and_then(|v| reset_time(v, t));
    if status != 429 && !hit {
        return None;
    }
    let generic = ["x-ratelimit-reset", "ratelimit-reset", "anthropic-ratelimit-unified-reset"]
        .into_iter().filter_map(|k| val(k).and_then(|v| reset_time(v, t)));
    let reset = resets.into_iter().flatten().chain(retry).chain(generic).max();
    Some(Limit {
        reset,
        check_at: None,
        reason: if status == 429 {
            "Provider rate limit (HTTP 429)".into()
        } else {
            format!("Provider-reported usage reached {threshold}%")
        },
    })
}

pub fn background(root: &Path, enable: bool) -> Result<()> {
    #[cfg(windows)]
    {
        use std::{
            hash::{DefaultHasher, Hash, Hasher},
            os::windows::process::CommandExt,
        };
        let mut h = DefaultHasher::new();
        root.hash(&mut h);
        std::env::var_os("LOCALAPPDATA").hash(&mut h);
        let name = format!("Spindle-Project-{:016x}", h.finish());
        let mut c = std::process::Command::new(
            std::path::PathBuf::from(
                std::env::var_os("WINDIR").context("Windows directory unavailable")?,
            )
            .join("System32/schtasks.exe"),
        );
        c.creation_flags(0x08000000);
        if enable {
            let action = format!(
                "\"{}\" --run-due \"{}\"",
                std::env::current_exe()?.display(),
                crate::projects::display_path(root)
            );
            c.args([
                "/Create", "/TN", &name, "/SC", "MINUTE", "/MO", "1", "/IT", "/RL", "LIMITED",
                "/TR", &action, "/F",
            ]);
        } else {
            c.args(["/Delete", "/TN", &name, "/F"]);
        }
        let out = c.output()?;
        ensure!(
            out.status.success(),
            "Windows Task Scheduler: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (root, enable);
        anyhow::bail!("Background scheduling requires Windows");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rule(scope: &str, period: i64, reset: i64, pause: bool) -> Rule {
        Rule {
            scope: scope.into(),
            period,
            cap: 10,
            percent: 80,
            used: 8,
            reset,
            pause,
        }
    }
    #[test]
    fn account_budget_covers_aliases_helpers_fallback_and_reset(){
        let mut a=Automation::default();
        let account="chatgpt-account-test";
        for alias in ["p1","p2"] {a.accounts.insert(alias.into(),account.into());}
        let mut budget=rule(account,FIVE_HOURS,120,false);
        budget.used=6;
        a.rules.push(budget);
        assert!(a.can_run_helpers("@p2/b",1));
        a.debit("@p1/a");
        assert!(!a.can_run_helpers("@p2/b",1));
        a.debit("@p2/b");
        assert_eq!(a.rules[0].used,8);
        assert_eq!(a.select("@p1/a",&["@p2/b".into(),"local".into()],&[],110).unwrap(),"local");
        assert_eq!(a.select("@else/c",&[],&[],110).unwrap(),"@else/c");
        a.rules[0].pause=true;
        assert!(a.select("@p2/b",&["local".into()],&[],110).is_err());
        assert_eq!(a.select("@p2/b",&[],&[],120).unwrap(),"@p2/b");
    }
    #[test]
    fn fallback_and_earliest_eligible_reset() {
        let mut auto = Automation::default();
        auto.rules = vec![
            rule("p1", FIVE_HOURS, 150, false),
            rule("p1", WEEK, 320, false),
        ];
        let chain = vec!["@p2/b".into(), "@ollama-cloud/c".into()];
        assert_eq!(auto.select("@p1/a", &chain, &[], 100).unwrap(), "@p2/b");
        auto.rules.push(rule("p2", FIVE_HOURS, 200, false));
        auto.limits.insert(
            "ollama-cloud".into(),
            Limit {
                reset: None,
                check_at: None,
                reason: "unknown".into(),
            },
        );
        assert_eq!(
            auto.select("@p1/a", &chain, &[], 100).unwrap_err().reset,
            Some(200)
        );
        auto.rules[1].pause = true;
        assert_eq!(
            auto.select("@p1/a", &chain, &[], 100).unwrap_err().reset,
            Some(320)
        );
        assert_eq!(auto.select("@p1/a", &chain, &[], 320).unwrap(), "@p1/a");
        auto.debit("@p1/a");
        assert_eq!(auto.rules[0].used, 1);
        assert_eq!(auto.rules[1].used, 1);
    }
    #[test]
    fn schedule_coalesces_and_remembers_chat() {
        let mut s = State::default();
        s.automation.schedules.push(Schedule {
            skill: None,
            id: 4,
            title: "Review".into(),
            prompt: "Review progress".into(),
            model: "one".into(),
            next: 100,
            interval: 60,
            enabled: true,
            chat: 0,
            chain: vec!["two".into()],
        });
        s.switch_chat(None).unwrap();
        assert!(s.chats.contains_key(&0));
        assert!(due(&mut s, 265));
        assert_eq!(s.automation.schedules[0].next, 280);
        assert!(!due(&mut s, 269));
        let task = &s.queue[0];
        assert_eq!(task.origin, Some(0));
        assert_eq!(task.chain, ["two"]);
        s.held = true;
        s.automation.wake = Some(Wake {
            task: task.id,
            at: 400,
            reason: "held".into(),
        });
        assert!(!due(&mut s, 399));
        assert!(due(&mut s, 400));
        assert!(!s.held);
    }
    #[test]
    fn retry_after_and_reported_thresholds() {
        use reqwest::header::HeaderMap;
        let mut h = HeaderMap::new();
        assert!(provider_limit(&h, 200, 80, 100).is_none());
        assert_eq!(provider_limit(&h, 429, 80, 100).unwrap().reset, None);
        h.insert("retry-after", "17".parse().unwrap());
        assert_eq!(provider_limit(&h, 429, 80, 100).unwrap().reset, Some(117));
        h.clear();
        h.insert("x-ratelimit-limit-requests", "50".parse().unwrap());
        h.insert("x-ratelimit-remaining-requests", "10".parse().unwrap());
        h.insert("x-ratelimit-reset-requests", "5h4m".parse().unwrap());
        assert_eq!(provider_limit(&h, 200, 80, 100).unwrap().reset, Some(18340));
        assert!(provider_limit(&h, 200, 90, 100).is_none());
    }
}
