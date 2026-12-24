//! One local ledger per root request, independent of the number of task IDs it uses.
use super::*;

const RECENT: usize = 100;

const TOKEN_HOLD: &str = "Run token limit reached.";

pub(crate) fn held(task: &Task) -> bool {
    task.hold_reason
        .as_deref()
        .is_some_and(|r| r.starts_with(TOKEN_HOLD))
}

pub(super) fn token_cap(state: &State, run: u64) -> u64 {
    let cap = state.preferences.run_limits.tokens;
    if cap == 0 {
        return 0;
    }
    cap.saturating_add(state.run_usage.get(&run).map_or(0, |u| u.extra_tokens))
}

pub(super) fn pause(state: &mut State, reason: &str) -> bool {
    if !reason.starts_with(TOKEN_HOLD) {
        return false;
    }
    let Some(task) = state.queue.front_mut() else {
        return false;
    };
    task.hold_reason = Some(reason.to_owned());
    task.retry_at = None;
    state
        .automation
        .update_run(task.run_id(), automation::RunStatus::WaitingInput, reason);
    true
}

/// Stop before packing history or preparing attachments into an empty window.
pub(super) fn exhausted(state: &State, task: &Task) -> Option<String> {
    if !state.preferences.run_limits.pause_at_tokens {
        return None;
    }
    let id = task.run_id();
    let limit = token_cap(state, id);
    let used = state.run_usage.get(&id)?.tokens;
    (limit > 0 && used >= limit)
        .then(|| format!("{TOKEN_HOLD} Progress saved. Run #{id} used {used} of {limit} tokens."))
}

/// Requeue only token pauses from the previous version or manual mode. No
/// provider, trust or account decisions are carried over from the old attempt.
pub(super) fn release_token_holds(state: &mut State) {
    let limits = state.preferences.run_limits;
    if limits.pause_at_tokens && limits.tokens > 0 {
        return;
    }
    for task in &mut state.queue {
        if held(task) && task.retry_at.is_none() {
            task.hold_reason = None;
            if let Some(used) = state.run_usage.get_mut(&task.run_id()) {
                used.reason = None;
            }
        }
    }
}

pub(super) fn extend(state: &mut State, args: &str) -> Result<String> {
    let (id, offered) = args.split_once(' ').context("Missing run allowance")?;
    let (id, offered) = (id.parse::<u64>()?, offered.parse::<u64>()?);
    ensure!(
        offered == state.preferences.run_limits.tokens,
        "The run limit changed. Review it before continuing."
    );
    let chat = state.chat_id;
    let task = state
        .queue
        .iter_mut()
        .find(|q| q.id == id && q.origin.unwrap_or(chat) == chat && held(q))
        .context("This request is no longer waiting for tokens.")?;
    let used = state
        .run_usage
        .get_mut(&task.run_id())
        .context("Missing run history")?;
    used.extra_tokens = used.extra_tokens.saturating_add(offered);
    used.reason = None;
    task.hold_reason = None;
    Ok("Continuing from the saved step".into())
}

/// Older versions committed token stops as failed turns and dropped the queue item.
pub(crate) fn legacy_stop(state: &State) -> bool {
    let chat = state.chat_id;
    let Some(row) = state.history.len().checked_sub(1) else {
        return false;
    };
    if !state
        .thread
        .turns
        .get(&row)
        .is_some_and(|t| t.failed && !t.subagent)
        || state.bobbins.runs.contains_key(&chat)
        || state.queue.iter().any(|q| q.origin.unwrap_or(chat) == chat)
        || state.requests.iter().any(|p| p.chat == chat)
    {
        return false;
    }
    let text = &state.history[row].content;
    text.starts_with("Request stopped: Run #")
        && (text.contains("cumulative run token limit")
            || text.contains("cannot fit another reply in its token limit"))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Charge {
    id: u64,
    input: u64,
    replay: u64,
    pub(super) fallback_output: u64,
    pub(super) output: Option<u64>,
    pub(super) deadline: Option<i64>,
}

impl Charge {
    pub(super) fn with_input(mut self, input: u64) -> Self {
        self.input = input;
        self
    }

    // A delegated helper's historical context is assembled after its model
    // window is known. Check it before delivering the final messages.
    pub(super) fn include_replay(&mut self, full_input: u64) -> Result<()> {
        let extra = full_input.saturating_sub(self.input);
        if let Some(output) = &mut self.output {
            ensure!(
                *output > extra,
                "Helper history does not fit the remaining run token limit."
            );
            *output -= extra;
        }
        self.replay = extra;
        Ok(())
    }
}

pub(super) fn pending_id(state: &State, p: &Pending) -> Option<u64> {
    let thread = state.thread_data(p.chat)?.0;
    match p.permission_row {
        Some(row) => thread.turns.get(&row)?.run_id,
        None => thread.turns.values().next_back()?.run_id,
    }
}

/// A new provider has not been approved to receive the tool's results.
pub(super) fn continuation(
    runs: &std::collections::BTreeMap<u64, RunUsage>,
    id: u64,
    model: &str,
) -> (Vec<String>, Vec<String>) {
    let Some(run) = runs.get(&id) else {
        return Default::default();
    };
    let chain = run
        .chain
        .iter()
        .filter(|m| m.as_str() != model && media::same_provider(m, model))
        .cloned()
        .collect();
    (chain, run.disconnected.clone())
}

fn trim(state: &mut State) {
    if state.run_usage.len() <= RECENT {
        return;
    }
    let mut keep: std::collections::BTreeSet<_> = state.queue.iter().map(Task::run_id).collect();
    keep.extend(state.requests.iter().filter_map(|p| pending_id(state, p)));
    // Tools can have left the approval queue while their model is waiting.
    for t in state
        .chats
        .values()
        .map(|c| &c.thread)
        .chain([&state.thread])
    {
        if let Some((_, turn)) = t.turns.last_key_value()
            && (turn.call.is_some() || !t.questions.is_empty())
            && let Some(id) = turn.run_id
        {
            keep.insert(id);
        }
    }
    keep.extend(state.run_usage.keys().rev().take(RECENT).copied());
    state.run_usage.retain(|id, _| keep.contains(id));
}

pub(super) fn estimate(messages: &[Message], provider: Option<&Provider>) -> u64 {
    let schema = provider
        .zip(messages.first())
        .map_or(0, |(p, m)| p.protocol.tool_prompt_tokens(m));
    crate::generation::message_tokens(messages).saturating_add(schema)
}

fn deadline(limits: RunLimits, used: &RunUsage) -> Option<i64> {
    (limits.minutes > 0).then(|| {
        used.started_at
            .saturating_add(i64::from(limits.minutes) * 60)
    })
}

/// Bound replay before selecting history, files and optional guidance. The run
/// ledger spans multiple requests, whereas the model window resets each call.
pub(super) fn fit_history(
    state: &State,
    task: &Task,
    window: u64,
    schema: u64,
    messages: &mut [Message],
) -> u64 {
    // A renewing allowance can fit a fresh interval of history even when the
    // last call exhausted the previous one. Keep optional helpers conservative.
    let limits = state.preferences.run_limits;
    let remaining = if limits.pause_at_tokens {
        enhancement::TokenBudget::remaining(state, task)
    } else if limits.tokens > 0 {
        limits.tokens
    } else {
        u64::MAX
    }
    .saturating_sub(schema);
    if remaining >= window {
        return window;
    }
    // History packing also leaves 10% (up to 1024) for generation. When the
    // ledger binds, protect a little more for the answer and estimation error.
    let window = remaining - (remaining / 8).min(1024);
    if !task.tool_result || task.continuation.pending() {
        return window;
    }
    let input = crate::generation::message_tokens(messages);
    let room = window.saturating_sub((window / 10).min(1024));
    // File pages have their own range-aware allocator. For other long tool
    // results, excerpt only the evidence in the outgoing copy. Preserve the
    // command header, final status, user corrections and surrounding prompt.
    if input.saturating_add(384) > room
        && task.text.starts_with("Tool result ")
        && crate::compaction::file_page_body(&task.text).is_none()
        && let Some((header, body)) = task.text.split_once('\n')
        && let Some(start) = messages[1].content.find(&task.text)
    {
        let body = body
            .split_once("\nCorrection: ")
            .map_or(body, |(text, _)| text);
        let excess = input.saturating_add(384).saturating_sub(room);
        let bytes = body.len().saturating_sub(excess.saturating_mul(3) as usize);
        const GAP: &str = "\n[… tool output shortened to fit the run budget …]\n";
        let keep = bytes.saturating_sub(GAP.len()).max(120);
        if body.len() > keep + GAP.len() {
            let head = body.floor_char_boundary(keep / 2);
            let tail = body.ceil_char_boundary(body.len() - keep / 2);
            let offset = start + header.len() + 1;
            messages[1]
                .content
                .replace_range(offset + head..offset + tail, GAP);
        }
    }
    if limits.pause_at_tokens
        && remaining < input.saturating_add(1024).saturating_mul(2)
        && crate::generation::message_tokens(messages) + 256 < room
    {
        messages[0].content.push_str("\nLittle run budget remains. Finish from the evidence available when possible. State any unfinished work clearly. Avoid unnecessary tool calls.");
    }
    window
}

pub(super) fn expired(state: &State, id: u64, now: i64) -> Option<String> {
    let used = state.run_usage.get(&id)?;
    let limits = state.preferences.run_limits;
    deadline(limits, used).filter(|&at| at <= now).map(|_| {
        format!(
            "Run #{id} reached its elapsed time limit ({} min). Start a new request to continue.",
            limits.minutes
        )
    })
}

pub(super) fn spare_calls(state: &State, id: u64, extra: usize) -> bool {
    let limits = state.preferences.run_limits;
    let used = state.run_usage.get(&id).map_or(0, |u| u.calls);
    limits.calls == 0 || used.saturating_add(extra as u32) < limits.calls
}

/// Debit before dispatch, including cancelled attempts. Parallel helpers divide
/// the output allowance after reserving every prompt in their batch.
pub(super) fn reserve(
    state: &mut State,
    id: u64,
    calls: u32,
    input: u64,
    now: i64,
) -> Result<Charge> {
    if !state.run_usage.contains_key(&id) {
        let chain = state
            .queue
            .iter()
            .find(|q| q.run_id() == id)
            .map(|q| q.chain.clone())
            .unwrap_or_default();
        state.run_usage.insert(
            id,
            RunUsage {
                started_at: now,
                chain,
                ..Default::default()
            },
        );
        trim(state);
    }
    let elapsed = expired(state, id, now);
    let mut limits = state.preferences.run_limits;
    limits.tokens = token_cap(state, id);
    let used = state
        .run_usage
        .get_mut(&id)
        .context("Run no longer available")?;
    let tokens = used.tokens.saturating_add(input);
    let reason = if let Some(reason) = elapsed {
        Some(reason)
    } else if limits.calls > 0 && used.calls.saturating_add(calls) > limits.calls {
        Some(format!(
            "Run #{id} reached its model call limit ({} of {}). Start a new request to continue.",
            used.calls, limits.calls
        ))
    } else if limits.pause_at_tokens
        && limits.tokens > 0
        && tokens.saturating_add(u64::from(calls)) > limits.tokens
    {
        Some(format!(
            "{TOKEN_HOLD} Progress saved. Run #{id} used {} of {} tokens. The next input needs about {input}.",
            used.tokens, limits.tokens
        ))
    } else {
        None
    };
    used.reason = reason.clone();
    if let Some(message) = reason {
        bail!(message);
    }
    used.calls = used.calls.saturating_add(calls);
    used.tokens = tokens;
    // Routing checked the account before this reservation. Extend in place,
    // never re-dispatch a request or reset its time, call or usage counters.
    let interval = state.preferences.run_limits.tokens;
    if !limits.pause_at_tokens && interval > 0 {
        let deficit = tokens
            .saturating_add(u64::from(calls))
            .saturating_sub(limits.tokens);
        let extra = deficit.div_ceil(interval).saturating_mul(interval);
        used.extra_tokens = used.extra_tokens.saturating_add(extra);
    }
    // In automatic mode a provider can finish the response across an interval
    // boundary. Its reported usage is reconciled before the next reservation.
    let output = (limits.pause_at_tokens && limits.tokens > 0)
        .then(|| (limits.tokens - tokens) / u64::from(calls.max(1)));
    Ok(Charge {
        id,
        input,
        replay: 0,
        fallback_output: 0,
        output,
        deadline: deadline(limits, used),
    })
}

pub(crate) fn billing_route(model: &str, provider: Option<&crate::providers::Provider>) -> String {
    use crate::providers::Protocol;
    let (id, tag) = route(model);
    let source = match id {
        "ollama" => "Ollama server".to_string(),
        "ollama-cloud" => "Ollama Cloud".into(),
        _ if id.starts_with("relay-") => "Paired device · account managed on host".into(),
        _ => match provider.filter(|p| p.id == id) {
            Some(p) if p.protocol == Protocol::ChatGpt => {
                #[cfg(any(windows, target_os = "android"))]
                let account = p
                    .registration
                    .as_ref()
                    .map(|r| r.label.as_str())
                    .unwrap_or(&p.name);
                #[cfg(not(any(windows, target_os = "android")))]
                let account = &p.name;
                format!("ChatGPT plan · {account}")
            }
            Some(p) if p.metered() => format!("API · {}", p.name),
            Some(p) => format!("Server · {}", p.name),
            None => format!("Unknown account · {id}"),
        },
    };
    format!("{source} · {tag}")
}

pub(super) fn reconcile(state: &mut State, obs: &Observation) {
    let Some(charge) = obs.run else { return };
    if let Some(reason) = expired(state, charge.id, automation::now())
        && let Some(usage) = state.run_usage.get_mut(&charge.id)
    {
        usage.reason = Some(reason);
    }
    if let Some(used) = state.run_usage.get_mut(&charge.id) {
        used.calls = used.calls.saturating_add(obs.protocol_retries);
        if let Some(route) = &obs.billing_route {
            let row = used.billing.entry(route.clone()).or_default();
            row.attempts = row.attempts.saturating_add(1 + obs.protocol_retries);
            row.helpers = row.helpers.saturating_add(u32::from(obs.helper));
            row.metered = row
                .metered
                .saturating_add(u32::from(obs.input > 0 || obs.output > 0));
            row.input = row.input.saturating_add(obs.input);
            row.output = row.output.saturating_add(obs.output);
            if let Some(cached) = obs.cached_input {
                row.cached = Some(row.cached.unwrap_or(0).saturating_add(cached));
            }
        }
        if obs.input > 0 {
            used.tokens = used
                .tokens
                .saturating_sub(charge.input)
                .saturating_add(obs.input);
        } else {
            used.tokens = used.tokens.saturating_add(charge.replay);
        }
        used.tokens = used.tokens.saturating_add(if obs.output > 0 {
            obs.output
        } else {
            charge.fallback_output
        });
    }
}

pub(super) async fn until_deadline<T>(
    charge: Option<Charge>,
    request: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let Some(at) = charge.and_then(|c| c.deadline) else {
        return request.await;
    };
    let seconds = at.saturating_sub(automation::now());
    let message = "Run reached its elapsed time limit. Start a new request to continue.";
    ensure!(seconds > 0, "{message}");
    tokio::time::timeout(std::time::Duration::from_secs(seconds as u64), request)
        .await
        .context(message)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renews_in_place_without_resetting_counters_or_releasing_other_holds() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(tmp.path());
        e.command("Build", false)?;
        let s = &mut e.state;
        let run = s.queue[0].run_id();
        s.preferences.run_limits =
            serde_json::from_str(r#"{"tokens":41150,"calls":3,"minutes":1}"#)?;
        reserve(s, run, 1, 41_150, 10)?;
        assert!(exhausted(s, &s.queue[0]).is_none());
        let follow = reserve(s, run, 1, 3325, 11)?;
        assert!(follow.output.is_none());
        assert_eq!(token_cap(s, run), 82_300);
        assert_eq!(s.run_usage[&run].tokens, 44_475);
        reserve(s, run, 1, 100_000, 12)?;
        assert_eq!(token_cap(s, run), 164_600);
        assert!(
            reserve(s, run, 1, 50_000, 13)
                .unwrap_err()
                .to_string()
                .contains("call limit")
        );
        assert!(
            reserve(s, run, 1, 50_000, 70)
                .unwrap_err()
                .to_string()
                .contains("elapsed")
        );
        assert_eq!(s.run_usage[&run].calls, 3);
        assert_eq!(token_cap(s, run), 164_600);
        s.queue[0].hold_reason = Some(CHAT_PAUSED.into());
        release_token_holds(s);
        assert!(automation::manual_hold(&s.queue[0]));
        Ok(())
    }

    #[test]
    fn exhausted_run_keeps_its_step_and_requires_one_explicit_grant() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(tmp.path());
        e.command("Build the prototype", false)?;
        let s = &mut e.state;
        s.preferences.run_limits.pause_at_tokens = true;
        s.preferences.run_limits.tokens = 41_150;
        let run = s.queue[0].run_id();
        let id = s.queue[0].id;
        s.queue[0].text = "Tool result · Files created".into();
        s.queue[0].tool_result = true;
        reserve(s, run, 1, 41_149, 10)?;
        s.run_usage.get_mut(&run).unwrap().tokens += 1;
        let reason = reserve(s, run, 1, 3325, 11).unwrap_err().to_string();
        assert!(pause(s, &reason));
        assert!(automation::manual_hold(&s.queue[0]));
        let mut saved: State = serde_json::from_slice(&serde_json::to_vec(s)?)?;
        saved.held = true;
        automation::recover_runs(&mut saved);
        assert!(!saved.held);
        assert!(exhausted(&saved, &saved.queue[0]).is_some());
        assert!(held(&saved.queue[0]));
        assert!(extend(&mut saved, &format!("{id} 555")).is_err());
        let grant = format!("{id} 41150");
        extend(&mut saved, &grant)?;
        assert!(exhausted(&saved, &saved.queue[0]).is_none());
        assert!(extend(&mut saved, &grant).is_err());
        assert_eq!(saved.queue[0].text, "Tool result · Files created");
        assert!(!automation::manual_hold(&saved.queue[0]));
        assert_eq!(token_cap(&saved, run + 1), 41_150);
        assert_eq!(reserve(&mut saved, run, 1, 3325, 12)?.output, Some(37_825));
        assert_eq!(saved.run_usage[&run].calls, 2);
        Ok(())
    }

    #[test]
    fn old_stop_can_start_a_fresh_followup_once() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(tmp.path());
        e.command("Build the prototype", false)?;
        let run = e.state.queue[0].run_id();
        stop_failed_task(
            &mut e.state,
            "Run #1110 has 0 tokens left in its cumulative run token limit of 41150.",
        );
        assert!(legacy_stop(&e.state));
        e.command("/resume", false)?;
        assert!(!legacy_stop(&e.state));
        assert_ne!(e.state.queue[0].run_id(), run);
        assert!(
            e.state
                .history
                .iter()
                .any(|m| m.content == "Build the prototype")
        );
        Ok(())
    }

    #[test]
    fn large_model_preserves_active_question_and_reply_room_in_run_1107() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(tmp.path());
        engine.command("Check the build", false)?;
        let s = &mut engine.state;
        s.preferences.run_limits.pause_at_tokens = true;
        let id = s.queue[0].run_id();
        s.preferences.run_limits.tokens = 41_150;
        reserve(s, id, 1, 35_976, 10)?;
        s.history.extend([
            Message::new("user", "Previous"),
            Message::new("assistant", "x".repeat(27_000)),
            Message::new("user", "Check the build"),
            Message::new("assistant", "Checking"),
        ]);
        s.queue[0].tool_result = true;
        s.queue[0].text = "Tool result · Build\nPassed".into();
        let task = &s.queue[0];
        let (_, mut messages) = request_with_window(s, task, 262_144)?;
        let schema = 192;
        let window = fit_history(s, task, 262_144 - schema, schema, &mut messages);
        s.add_chat_history(s.chat_id, window, &mut messages, true, &[], None)?;
        assert!(messages.iter().any(|m| m.content == "Check the build"));
        assert!(messages.last().unwrap().content.contains("Passed"));
        assert_eq!(s.history[1].content.len(), 27_000);
        let input = estimate(&messages, None) + schema;
        let charge = reserve(s, id, 1, input, 11)?;
        assert!(charge.output.unwrap() >= 512);
        assert_eq!(s.run_usage[&id].tokens + charge.output.unwrap(), 41_150);
        Ok(())
    }

    #[test]
    fn replay_respects_both_small_and_large_windows_with_or_without_a_run_cap() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(tmp.path());
        engine.command("Continue", false)?;
        let s = &mut engine.state;
        let task = &s.queue[0];
        let mut messages = request_messages(task, "Rules".into(), task.text.clone());
        for size in [4096, 32_768, 131_072, 1_048_576] {
            s.preferences.run_limits.tokens = 0;
            assert_eq!(fit_history(s, task, size, 400, &mut messages), size);
            s.preferences.run_limits.tokens = 41_150;
            assert_eq!(
                fit_history(s, task, size, 400, &mut messages),
                size.min(41_150 - 400 - 1024)
            );
        }
        Ok(())
    }

    #[test]
    fn only_excerpt_oversized_tool_evidence_when_the_run_is_tight() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(tmp.path());
        engine.command("Test", false)?;
        let s = &mut engine.state;
        s.queue[0].tool_result = true;
        s.queue[0].text = format!(
            "Tool result · Test\nstart {} end\nCorrection: verify",
            "🌏".repeat(8000)
        );
        let task = &s.queue[0];
        let mut messages = request_messages(
            task,
            "Rules".into(),
            format!("{}\nUser follow-up: check", task.text),
        );
        assert_eq!(fit_history(s, task, 131_072, 0, &mut messages), 131_072);
        assert!(messages[1].content.contains(&task.text));
        s.preferences.run_limits.tokens = 5174;
        fit_history(s, task, 131_072, 0, &mut messages);
        assert!(messages[1].content.contains("start"));
        assert!(
            messages[1]
                .content
                .ends_with("end\nCorrection: verify\nUser follow-up: check")
        );
        assert!(estimate(&messages, None) < 4500);
        Ok(())
    }

    #[test]
    fn a_delayed_tool_keeps_its_original_budget_and_approved_fallbacks() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(tmp.path());
        engine.state.preferences.run_limits.calls = 1;
        engine.state.automation.chain = vec!["two".into(), "@foreign/other".into()];
        engine.command("Inspect the attached project", false)?;
        let s = &mut engine.state;
        let first = s.queue[0].run_id();
        assert!(!spare_calls(s, first, 1));
        reserve(s, first, 1, 40, 10)?;
        s.queue.pop_front();
        let chat = s.chat_id;
        s.thread.turns.insert(
            1,
            Turn {
                run_id: Some(first),
                ..Default::default()
            },
        );
        s.thread.turns.insert(
            3,
            Turn {
                run_id: Some(500),
                ..Default::default()
            },
        );
        continue_tool_at(
            s,
            chat,
            "one",
            0,
            false,
            Some(1),
            "Tool result".into(),
            false,
        );
        let next = s.queue[0].run_id();
        assert_eq!(next, first);
        assert_ne!(s.queue[0].id, first);
        assert_eq!(s.queue[0].chain, ["two"]);
        assert!(reserve(s, next, 1, 30, 20).is_err());
        assert_eq!(s.run_usage[&first].tokens, 40);
        Ok(())
    }

    #[tokio::test]
    async fn expired_deadline_never_polls_the_provider() -> Result<()> {
        let mut state = State::default();
        state.preferences.run_limits.minutes = 1;
        let expired = reserve(&mut state, 1, 1, 4, automation::now() - 61)?;
        let mut polled = false;
        let result = until_deadline(Some(expired), async {
            polled = true;
            Ok(())
        })
        .await;
        assert!(result.is_err() && !polled);
        Ok(())
    }

    #[test]
    fn retries_and_parallel_calls_share_one_ledger() -> Result<()> {
        let mut s = State::default();
        s.preferences.run_limits = RunLimits {
            pause_at_tokens: true,
            calls: 3,
            tokens: 100,
            minutes: 0,
        };
        let first = reserve(&mut s, 7, 1, 10, 42)?;
        reconcile(
            &mut s,
            &Observation {
                run: Some(first),
                input: 12,
                output: 8,
                ..Default::default()
            },
        );
        let pair = reserve(&mut s, 7, 2, 30, 43)?;
        assert_eq!(pair.output, Some(25));
        assert_eq!(s.run_usage[&7].tokens, 50);
        assert!(
            reserve(&mut s, 7, 1, 1, 43)
                .unwrap_err()
                .to_string()
                .contains("model call limit")
        );
        assert_eq!(s.run_usage[&7].calls, 3);
        assert_eq!(reserve(&mut s, 8, 1, 99, 43)?.output, Some(1));
        assert!(
            reserve(&mut s, 8, 1, 1, 43)
                .unwrap_err()
                .to_string()
                .contains("token limit")
        );
        Ok(())
    }

    #[test]
    fn compatibility_retry_counts_as_a_request_without_inventing_extra_tokens() -> Result<()> {
        let mut s = State::default();
        let model = "@p1/remote";
        let route = billing_route(model, None);
        let charge = reserve(&mut s, 11, 1, 30, 100)?;
        s.automation.debit(model);
        super::super::record_inference_usage(
            &mut s,
            model,
            &Observation {
                run: Some(charge),
                billing_route: Some(route.clone()),
                protocol_retries: 1,
                input: 30,
                output: 5,
                ..Default::default()
            },
        );
        let usage = &s.run_usage[&11];
        assert_eq!((usage.calls, usage.tokens), (2, 35));
        assert_eq!(usage.billing[&route].attempts, 2);
        assert_eq!(s.automation.meters[model].attempts, 2);
        assert_eq!(crate::meter::activity(&s, "p1", 0), (2, 30, 5));
        Ok(())
    }

    #[test]
    fn usage_follows_actual_routes_and_keeps_missing_cache_counts_unknown() -> Result<()> {
        let mut s = State::default();
        for (model, cached, helper) in [
            ("local", None, false),
            ("@p1/remote", Some(20), true),
            ("@p1/remote", Some(0), false),
        ] {
            let charge = reserve(&mut s, 11, 1, 30, 100)?;
            let obs = Observation {
                run: Some(charge),
                billing_route: Some(billing_route(model, None)),
                helper,
                cached_input: cached,
                input: 30,
                output: 5,
                ..Default::default()
            };
            reconcile(&mut s, &obs);
        }
        let state: State = serde_json::from_slice(&serde_json::to_vec(&s)?)?;
        let usage = &state.run_usage[&11];
        assert_eq!(usage.billing.len(), 2);
        assert_eq!(usage.tokens, 105);
        assert_eq!(usage.billing[&billing_route("local", None)].cached, None);
        let row = &usage.billing[&billing_route("@p1/remote", None)];
        assert_eq!(
            (row.attempts, row.helpers, row.input, row.output, row.cached),
            (2, 1, 60, 10, Some(20))
        );
        Ok(())
    }

    #[test]
    fn elapsed_limit_and_usage_survive_reopen() -> Result<()> {
        let mut s = State::default();
        s.preferences.run_limits.minutes = 1;
        reserve(&mut s, 1, 1, 10, 20)?;
        let mut s: State = serde_json::from_slice(&serde_json::to_vec(&s)?)?;
        assert!(expired(&s, 1, 79).is_none());
        assert!(
            reserve(&mut s, 1, 1, 10, 80)
                .unwrap_err()
                .to_string()
                .contains("elapsed time")
        );
        for id in 2..=110 {
            reserve(&mut s, id, 1, 5, 81)?;
        }
        assert_eq!(s.run_usage.len(), RECENT);
        assert!(!s.run_usage.contains_key(&1));
        Ok(())
    }
}
