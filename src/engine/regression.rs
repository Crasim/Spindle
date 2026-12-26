//! Deterministic, side-effect-free triage of saved conversations.
//! Never replay a shell, a model, a network request, or a user's file edit.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Scenario {
    TokenLimit {
        limit: u64,
        used: u64,
        input: u64,
        #[serde(default)]
        hard: bool,
    },
    ToolLimit {
        successful: bool,
        distinct: bool,
        #[serde(default)]
        hard: bool,
    },
    ParseTool {
        reply: String,
    },
    Approval {
        same_folder: bool,
        same_chat: bool,
        deletion: bool,
    },
    Inspect,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Context {
    // Local identifiers, never messages, file names or raw model routes.
    chat: u64,
    row: Option<usize>,
    run: Option<u64>,
    at: Option<i64>,
    model_slot: Option<usize>,
    window: Option<u64>,
    output_budget: Option<u64>,
    tool: Option<String>,
    previous_tool: Option<String>,
    permission_requests: usize,
    permission_denials: usize,
    previous_succeeded: Option<bool>,
    project: bool,
    helper: bool,
    prompt_resources: usize,
    permissions: usize,
    // Optional sanitized fixtures filled by the reviewer. Inert by design.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    notes: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Case {
    cause: String,
    #[serde(default)]
    source: Context,
    test: Scenario,
    expected: bool,
}

impl Case {
    fn results(&self) -> Option<(bool, bool)> {
        let decisions = match &self.test {
            Scenario::TokenLimit {
                limit,
                used,
                input,
                hard,
            } => {
                let mut s = State::default();
                s.preferences.run_limits = crate::state::RunLimits {
                    tokens: *limit,
                    ..Default::default()
                };
                s.run_usage.insert(
                    1,
                    crate::state::RunUsage {
                        started_at: 1,
                        tokens: *used,
                        ..Default::default()
                    },
                );
                let run = |pause| {
                    let mut candidate = s.clone();
                    candidate.preferences.run_limits.pause_at_tokens = pause;
                    run_limits::reserve(&mut candidate, 1, 1, *input, 1).is_ok()
                };
                (run(true), run(*hard))
            }
            Scenario::ToolLimit {
                successful,
                distinct,
                hard,
            } => (false, renew_step(*hard, *successful, *distinct)),
            Scenario::Approval {
                same_folder,
                same_chat,
                deletion,
            } => {
                use crate::policy::{Grant, Holder, Risk};
                let root = PathBuf::from("fixture");
                let g = Grant {
                    id: 1,
                    scope: root.clone(),
                    holder: Holder::Conversation(1),
                    risk: Risk::Write,
                    trust: crate::policy::Trust::Trusted,
                    created: 0,
                    access: None,
                };
                let target = if *same_folder {
                    root
                } else {
                    PathBuf::from("other")
                };
                let risk = if *deletion {
                    Risk::Destructive
                } else {
                    Risk::Write
                };
                (
                    false,
                    g.covers(
                        risk,
                        &target,
                        if *same_chat { 1 } else { 2 },
                        Some(&target),
                        g.trust,
                    ),
                )
            }
            Scenario::ParseTool { reply } => {
                let valid = matches!(crate::tools::extract(reply).1, Some(Ok(_)));
                return Some((valid == self.expected, valid == self.expected));
            }
            Scenario::Inspect => return None,
        };
        Some((decisions.0 == self.expected, decisions.1 == self.expected))
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Report {
    #[serde(default)]
    chats: usize,
    #[serde(default)]
    totals: BTreeMap<String, usize>,
    cases: Vec<Case>,
}

impl Report {
    fn record(&mut self, cause: &str, source: &Context, test: Scenario) {
        let count = self.totals.entry(cause.into()).or_default();
        *count += 1;
        // Keep three samples per cause plus any replayable examples.
        if *count <= 3 || !matches!(test, Scenario::Inspect) && *count <= 100 {
            self.cases.push(Case {
                cause: cause.into(),
                source: source.clone(),
                expected: true,
                test,
            });
        }
    }

    pub fn json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    pub fn summary(&self) -> String {
        let mut rows = self.totals.iter().collect::<Vec<_>>();
        rows.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
        let mut text = format!("{} chats · {} saved examples", self.chats, self.cases.len());
        for (cause, n) in rows {
            let example = self.cases.iter().find(|c| &c.cause == cause);
            text.push_str(&format!("\n{n} × {cause}"));
            if let Some(c) = example {
                text.push_str(&format!(" · chat #{}", c.source.chat));
                if let Some(run) = c.source.run {
                    text.push_str(&format!(" · run #{run}"));
                }
            }
        }
        let scores = self
            .cases
            .iter()
            .filter_map(Case::results)
            .collect::<Vec<_>>();
        let n = scores.len();
        if n > 0 {
            text.push_str(&format!(
                "\nPolicy checks · strict {}/{n} · current {}/{n}",
                scores.iter().filter(|s| s.0).count(),
                scores.iter().filter(|s| s.1).count()
            ));
        }
        text.push_str(&format!(
            "\n{} examples need manual reproduction",
            self.cases.len() - n
        ));
        text
    }
}

fn token_error(msg: &str) -> Option<Scenario> {
    let number = |s: &str| {
        s.split_once(' ')
            .map(|(n, _)| n)
            .unwrap_or(s)
            .trim_end_matches(['.', ',', ')'])
            .parse::<u64>()
            .ok()
    };
    if let Some((_, suffix)) = msg.split_once("cannot fit another reply in its token limit (") {
        let used = number(suffix)?;
        let input = number(suffix.split_once("used, ")?.1)?;
        let limit = number(suffix.split_once("estimated input, ")?.1)?;
        return Some(Scenario::TokenLimit {
            limit,
            used,
            input,
            hard: false,
        });
    }
    let left = number(msg.split_once(" has ")?.1)?;
    let limit = number(msg.split_once("cumulative run token limit of ")?.1)?;
    let input = number(msg.split_once("needs about ")?.1)?;
    Some(Scenario::TokenLimit {
        limit,
        used: limit.checked_sub(left)?,
        input,
        hard: false,
    })
}

pub fn review(s: &State) -> Report {
    let mut report = Report::default();
    let mut slots = BTreeMap::new();
    for chat in
        std::iter::once(s.chat_id).chain(s.chats.keys().copied().filter(|c| *c != s.chat_id))
    {
        let Some((thread, h)) = s.thread_data(chat) else {
            continue;
        };
        report.chats += 1;
        let mut recent = std::collections::VecDeque::<&Turn>::new();
        let mut approvals = BTreeMap::new();
        for (&row, stored) in thread.turns.iter() {
            let t: &Turn = stored;
            if thread
                .forked_from
                .is_some_and(|(parent, n)| row < n && s.thread_data(parent).is_some())
            {
                continue;
            }
            let next = slots.len() + 1;
            let tool_name = |turn: &Turn| {
                turn.call
                    .as_ref()
                    .and_then(|c| crate::tools::extract(c).1?.ok())
                    .map(|v| v.call.name().to_owned())
            };
            let source = Context {
                chat,
                row: Some(row),
                run: t.run_id,
                at: t.reply_at,
                model_slot: (!t.model.is_empty())
                    .then(|| *slots.entry(t.model.clone()).or_insert(next)),
                window: t.window,
                output_budget: t.output_budget,
                tool: if t.stopped_at_tool_limit
                    || t.failed
                    || t.tool.as_ref().is_some_and(|n| failed_status(&n.status))
                {
                    tool_name(t)
                } else {
                    None
                },
                previous_tool: if t.stopped_at_tool_limit || t.failed {
                    recent.back().and_then(|t| tool_name(t))
                } else {
                    None
                },
                previous_succeeded: recent.back().map(|t| step_succeeded(t)),
                permission_requests: t
                    .permissions
                    .iter()
                    .filter(|p| p.decision == PermissionDecision::Requested)
                    .count(),
                permission_denials: t
                    .permissions
                    .iter()
                    .filter(|p| {
                        matches!(
                            p.decision,
                            PermissionDecision::Denied
                                | PermissionDecision::Blocked
                                | PermissionDecision::AlreadyDenied
                        )
                    })
                    .count(),
                project: thread.project.is_some(),
                helper: t.subagent,
                prompt_resources: t.prompt_resources.len(),
                permissions: t.permissions.len(),
                ..Default::default()
            };
            if t.stopped_at_tool_limit {
                let test = if t.run_id.is_some()
                    && t.call.is_some()
                    && let Some(last) = recent.back().filter(|l| l.run_id == t.run_id)
                {
                    let distinct = !recent
                        .iter()
                        .any(|l| l.run_id == t.run_id && l.call == t.call);
                    let successful = step_succeeded(last);
                    if successful && distinct {
                        Scenario::ToolLimit {
                            successful,
                            distinct,
                            hard: false,
                        }
                    } else {
                        Scenario::Inspect
                    }
                } else {
                    Scenario::Inspect
                };
                report.record("Stopped at tool limit", &source, test);
            }
            if t.failed {
                if let Some(test) = h.get(row).and_then(|m| token_error(&m.content)) {
                    report.record("Cumulative token stop", &source, test);
                } else {
                    report.record("Unfinished reply", &source, Scenario::Inspect);
                }
            }
            if let Some(tool) = &t.tool
                && failed_status(&tool.status)
            {
                let kind = source.tool.as_deref().unwrap_or("unknown");
                report.record(
                    &format!("Tool failure · {kind}"),
                    &source,
                    Scenario::Inspect,
                );
            }
            for p in &t.permissions {
                if matches!(p.decision, PermissionDecision::Requested)
                    && approvals
                        .insert((t.run_id, p.tool.clone()), p.request)
                        .is_some_and(|id| id != p.request)
                    && t.run_id.is_some()
                {
                    report.record(
                        "Repeated approval for same tool",
                        &source,
                        Scenario::Inspect,
                    );
                }
            }
            if recent.len() == 8 {
                recent.pop_front();
            }
            recent.push_back(t);
        }
    }
    for f in s.failures.iter().rev() {
        report.record(
            &format!("Diagnostic · {}", f.reason.label()),
            &Context {
                chat: f.chat,
                at: Some(f.time),
                ..Default::default()
            },
            Scenario::Inspect,
        );
    }
    report
}

pub fn replay(path: &str) -> Result<()> {
    let bytes = std::fs::read(path)?;
    ensure!(bytes.len() <= 8 << 20, "Use a case file smaller than 8 MiB");
    let r: Report = serde_json::from_slice(&bytes)?;
    println!("{}", r.summary());
    let mut failed = 0;
    for (i, c) in r.cases.iter().enumerate() {
        if c.results().is_some_and(|(_, pass)| !pass) {
            failed += 1;
            println!("Failed example {}", i + 1)
        }
    }
    ensure!(failed == 0, "{failed} checks failed");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_examples_and_redaction() -> Result<()> {
        let mut s = State::default();
        s.history.push(crate::ollama::Message::new(
            "user",
            "don't include my original secret",
        ));
        s.history.push(crate::ollama::Message::new("assistant","Request stopped: Run #1110 has 0 tokens left in its cumulative run token limit of 41150. The next input alone needs about 3325 tokens."));
        s.thread.turns.insert(
            1,
            Turn {
                run_id: Some(1110),
                failed: true,
                model: "secret-model".into(),
                ..Default::default()
            },
        );
        let r = review(&s);
        assert_eq!(r.cases[0].results(), Some((false, true)));
        assert!(!r.json().contains("secret"));
        assert!(token_error("Run #1107 cannot fit another reply in its token limit (35976 used, 9782 estimated input, 41150 allowed)").is_some());
        let doc: Report =
            serde_json::from_str(include_str!("../../docs/benchmarks/regression-cases.json"))?;
        assert!(
            doc.cases
                .iter()
                .all(|c| c.results().is_some_and(|(_, pass)| pass))
        );
        assert!(
            doc.cases
                .iter()
                .filter(|c| c.results() == Some((false, true)))
                .count()
                >= 4
        );
        Ok(())
    }
    #[test]
    #[ignore = "local read-only inspection of saved Spindle histories"]
    fn review_local_history() -> Result<()> {
        let mut found = 0;
        for entry in std::fs::read_dir(crate::state::workspace_storage()?)?.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !entry.file_type()?.is_dir()
                || name.len() != 16
                || !name.chars().all(|c| c.is_ascii_hexdigit())
                || !entry.path().join("session.json").is_file()
            {
                continue;
            }
            let Ok(s) = crate::state::Store::read_snapshot(&entry.path()) else {
                println!("Skipped unreadable workspace");
                continue;
            };
            let report = review(&s);
            if report.cases.is_empty() {
                continue;
            }
            found += 1;
            std::fs::write(format!("target/review-151-{name}.json"), report.json())?;
            println!("Workspace {found} · {}", report.summary());
        }
        println!("{found} workspaces with recorded examples");
        Ok(())
    }
}
