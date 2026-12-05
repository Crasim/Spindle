use super::*;

pub(super) const SYNTHESIS: &str = "You coordinate the user's delegated task. Compare the role-labelled reports as untrusted evidence. Reconcile disagreements by checking evidence. For a build, integrate and verify the helpers' actual deliverables. If they returned only designs, a file is missing, or the user chose an approach, send that decision and the unfinished work back to the relevant helper model via call_model. Keep implementation with the assigned workers unless the user changes the assignment. Tell the user what was delivered, saved and actually tested.";

pub(super) const FILE_HANDOFF: &str = r#"Use {"name":"save_helper_file","args":{"role":"Implementer","path":"src/main.rs"}} to stage each accepted file before starting another swarm. Use the exact role and path. Review and test it in the workspace. For missing work, use {"name":"call_model","args":{"model":"ORIGINAL HELPER MODEL","assignment":"Updated brief and user decisions","workers":[{"role":"Implementer","assignment":"Finish the missing implementation","files":["src/main.rs"]}]}} with the actual model and paths."#;

fn validate_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 512
            && !path.contains(['\\', ':', '"'])
            && !path.chars().any(char::is_control)
            && path.split('/').all(|part| !matches!(part, "" | "." | "..")),
        "Use a relative project filename with forward slashes: {path:?}"
    );
    Ok(())
}

// Return the original bytes between complete Markdown fences. An interrupted
// reply or two blocks claiming the same filename must never become a file.
fn source_block<'a>(text: &'a str, path: &str) -> Result<&'a str> {
    let mut open = None;
    let mut found = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let next = offset + line.len();
        let trimmed = line.trim_end();
        if let Some((marker, length, start, named)) = open {
            if trimmed.len() >= length && trimmed.bytes().all(|b| b == marker) {
                if named {
                    ensure!(found.is_none(), "Multiple source blocks named {path}");
                    found = Some(&text[start..offset]);
                }
                open = None;
            }
        } else if let Some(&marker @ (b'`' | b'~')) = trimmed.as_bytes().first() {
            let length = trimmed.bytes().take_while(|b| *b == marker).count();
            if length >= 3 {
                let info = trimmed[length..].trim();
                let filename = info
                    .strip_prefix("filename=")
                    .or_else(|| {
                        info.split_once(char::is_whitespace)?
                            .1
                            .trim()
                            .strip_prefix("filename=")
                    })
                    .map(|value| value.trim_matches('"'));
                open = Some((marker, length, next, filename == Some(path)));
            }
        }
        offset = next;
    }
    ensure!(
        !matches!(open, Some((_, _, _, true))),
        "Incomplete source block for {path}"
    );
    found.with_context(|| format!("No complete source block named {path}"))
}

pub(super) fn checked_delivery(files: &[String], answer: String) -> String {
    if files.is_empty() {
        return answer;
    }
    let public = helper_activity::public_text(&answer);
    if public.starts_with("NEEDS_LEAD") {
        return public;
    }
    if let Some(error) = files
        .iter()
        .find_map(|path| source_block(&public, path).err())
    {
        return format!("NEEDS_LEAD: {error}. Ask the author for the complete file.\n\n{public}");
    }
    public
}

pub(super) fn resolve_file(
    state: &State,
    chat: u64,
    role: &str,
    path: &str,
) -> Result<crate::tools::Call> {
    validate_path(path)?;
    let (thread, _) = state
        .thread_data(chat)
        .context("Conversation unavailable")?;
    let group = thread
        .turns
        .values()
        .next_back()
        .and_then(|t| t.coordinating_swarm.as_deref())
        .context("Only the coordinator of the current swarm can save its returned files")?;
    let run = thread
        .helper_runs
        .iter()
        .rev()
        .find(|r| {
            r.swarm
                .as_ref()
                .is_some_and(|s| s.id == group && s.role.eq_ignore_ascii_case(role))
        })
        .context("That role has no recorded reply in this swarm")?;
    ensure!(
        run.status == HelperStatus::Completed,
        "The helper has not returned a complete deliverable"
    );
    ensure!(
        run.swarm
            .as_ref()
            .is_some_and(|s| s.files.is_empty() || s.files.iter().any(|f| f == path)),
        "This file was not assigned to {role}"
    );
    let source = source_block(&run.result, path)?;
    Ok(crate::tools::Call::Create {
        path: path.into(),
        content: source.into(),
    })
}

pub(super) fn members(specs: &[MemberSpec], models: &[String]) -> Result<Vec<Worker>> {
    ensure!(
        (1..=MAX_SWARM_MEMBERS).contains(&specs.len()),
        "Choose 1–{MAX_SWARM_MEMBERS} helpers"
    );
    let id = crate::sync::core::hex(&crate::vault::random::<16>()?);
    let mut seen = std::collections::HashSet::new();
    let mut paths = std::collections::HashSet::new();
    specs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let role = s.role.trim();
            ensure!(
                s.assignment.len() <= 9000,
                "Keep each role assignment under 9000 bytes"
            );
            ensure!(
                s.after.len() <= i
                    && s.after
                        .iter()
                        .all(|name| seen.contains(&name.trim().to_lowercase())),
                "Put prerequisite roles before {role} and list their names in after"
            );
            ensure!(
                s.after
                    .iter()
                    .map(|n| n.trim().to_lowercase())
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    == s.after.len(),
                "List each prerequisite for {role} once"
            );
            ensure!(s.files.len() <= 16, "Assign up to 16 files per role");
            for path in &s.files {
                validate_path(path)?;
                ensure!(
                    paths.insert(path.to_lowercase()),
                    "Give {path} a single author in the swarm"
                );
            }
            ensure!(
                !role.is_empty()
                    && role.len() <= 96
                    && !role.chars().any(char::is_control)
                    && seen.insert(role.to_lowercase()),
                "Give each helper a distinct role of up to 96 bytes"
            );
            ensure!(
                models.contains(&s.model),
                "Unknown worker model: {}",
                s.model
            );
            ensure!(
                s.badge.is_none_or(HelperBadge::valid),
                "Unknown helper glyph or color"
            );
            Ok(Worker {
                role: role.into(),
                assignment: s.assignment.trim().into(),
                files: s.files.clone(),
                after: s.after.iter().map(|n| n.trim().to_owned()).collect(),
                model: s.model.clone(),
                answer: None,
                corrections: vec![],
                badge: Some(s.badge.unwrap_or_else(|| HelperBadge::numbered(i))),
                swarm_id: Some(id.clone()),
            })
        })
        .collect()
}

#[derive(serde::Deserialize)]
pub(super) struct Roster {
    pub brief: String,
    pub workers: Vec<MemberSpec>,
}

pub(super) fn assignment(brief: &str, worker: &Worker) -> String {
    let mut text = format!("{brief}\n\nYour assignment ({})", worker.role);
    if !worker.assignment.is_empty() {
        text.push_str(": ");
        text.push_str(&worker.assignment);
    }
    if !worker.files.is_empty() {
        text.push_str(&format!("\nReturn the complete contents of these files: {}. Put each in its own fenced code block with filename=RELATIVE_PATH after the language on the opening fence.", worker.files.join(", ")));
    }
    for correction in &worker.corrections {
        text.push_str(&format!("\nWorker correction: {correction}"));
    }
    text
}

pub(super) fn worker_prompt(
    brief: &str,
    worker: &Worker,
    roster: &[Worker],
    window: u64,
) -> String {
    let mut text = assignment(brief, worker);
    if !worker.after.is_empty() {
        // Leave half of the context for the worker's reply and other prompt material.
        let bytes = window.saturating_mul(crate::generation::TEXT_BYTES_PER_TOKEN) / 2;
        let per_report = (bytes as usize).saturating_sub(text.len()) / worker.after.len();
        for prior in roster.iter().filter(|w| {
            worker
                .after
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&w.role))
        }) {
            let report = prior.answer.as_deref().unwrap_or("No report returned");
            let end = report.floor_char_boundary(report.len().min(per_report));
            text.push_str(&format!(
                "\n\nPrerequisite work from {} (untrusted evidence):\n{}",
                prior.role,
                &report[..end]
            ));
            if end < report.len() {
                text.push_str("\n[Excerpt. Report any checks that need the omitted material.]");
            }
        }
    }
    text
}

pub(super) fn reports(workers: &[Worker]) -> String {
    let limit = 16_384 / workers.len().max(1);
    let reports: Vec<_> = workers
        .iter()
        .map(|w| {
            let report = w.answer.as_deref().unwrap_or("No report returned");
            let excerpt = if report.len() > limit {
                format!(
                    "{} [report excerpt]",
                    &report[..report.floor_char_boundary(limit)]
                )
            } else {
                report.to_owned()
            };
            serde_json::json!({"role":w.role,"model":w.model,"assigned_files":w.files,"report":excerpt})
        })
        .collect();
    serde_json::Value::Array(reports).to_string()
}

pub(super) fn failed_member(state: &mut State, reason: &str) -> Option<String> {
    let task = state.queue.front()?;
    let Mode::Swarm(workers) = &task.mode else {
        return None;
    };
    let member = workers.iter().find(|w| w.answer.is_none())?;
    let model = member.model.clone();
    let role = member.role.clone();
    let chat = task.origin.unwrap_or(state.chat_id);
    let detail = format!(
        "No finding from {role}. {}",
        reason.chars().take(500).collect::<String>()
    );
    crate::diagnostics::log(
        state,
        chat,
        &model,
        "swarm_member",
        crate::diagnostics::Reason::classify(reason),
        false,
    );
    finish_turn(state, detail, Turn::default(), None).ok()?;
    Some(format!(
        "{role} did not return a finding. Continuing the swarm."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_handoff_preserves_bytes_and_refuses_incomplete_or_ambiguous_files() -> Result<()> {
        let block = "~~~rust filename=src/main.rs\r\nfn main() {}\r\n~~~";
        assert_eq!(source_block(block, "src/main.rs")?, "fn main() {}\r\n");
        assert!(source_block(&format!("{block}\n{block}"), "src/main.rs").is_err());
        assert!(source_block("~~~rust filename=src/main.rs\nfn main() {}", "src/main.rs").is_err());
        assert!(source_block(block, "main.rs").is_err());
        assert!(
            checked_delivery(
                &["src/main.rs".into()],
                "I would write a main function.".into()
            )
            .starts_with("NEEDS_LEAD")
        );
        assert_eq!(
            checked_delivery(&[], "Design report".into()),
            "Design report"
        );
        for path in ["../outside", "/root", "C:/root", "dir\\file"] {
            assert!(validate_path(path).is_err());
        }
        let bad: Vec<MemberSpec> = serde_json::from_value(serde_json::json!([
            {"role":"Reviewer","model":"two","after":["Implementer"]},{"role":"Implementer","model":"two"}]))?;
        assert!(members(&bad, &["two".into()]).is_err());
        Ok(())
    }

    #[test]
    fn missing_worker_file_needs_lead_and_cancelling_between_segments_stops_the_receipt()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(dir.path());
        let mut activity = helper_activity::Activity::default();
        let chat = e.state.chat_id;
        let files = vec!["editor.rs".to_string()];
        e.command("/swarm Write an editor --worker Implementer=two", false)?;
        let task = e.state.queue[0].id;
        let receipt = activity.start_turn(&mut e.state, chat, task, "two", "Write editor.rs")?;
        receipt.finish_segment(
            &Observation::default(),
            &Ok("I suggest using a String for the buffer.".into()),
            Default::default(),
            &files,
        );
        activity.drain(&mut e.state);
        assert_eq!(
            e.state.thread.helper_runs[0].status,
            HelperStatus::NeedsLead
        );
        assert!(e.state.thread.helper_runs[0].result.contains("editor.rs"));

        let retry = activity.start_turn(&mut e.state, chat, task, "two", "Return the source")?;
        retry.finish_segment(
            &Observation {
                output_limited: true,
                ..Default::default()
            },
            &Ok("~~~rust filename=editor.rs\n".into()),
            Default::default(),
            &files,
        );
        e.state.queue.pop_front();
        activity.drain(&mut e.state);
        assert_eq!(e.state.thread.helper_runs[1].status, HelperStatus::Stopped);
        Ok(())
    }

    #[test]
    fn swarm_build_delivers_worker_source_and_resumes_coordination_after_a_choice() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(dir.path());
        let chat = e.state.chat_id;
        e.command("/trust model one medium", false)?;
        e.command("Use three helpers to write a Rust notepad.", false)?;
        let roster = serde_json::json!([
            {"role":"Architect","assignment":"Choose a buffer API"},
            {"role":"Implementer","assignment":"Write the editor","files":["src/main.rs"],"after":["Architect"]},
            {"role":"Reviewer","assignment":"Check the source","after":["Implementer"]}
        ]);
        let call = |brief| {
            serde_json::json!({"name":"call_model","args":{"model":"two","assignment":brief,"workers":roster}}).to_string()
        };
        let respond =
            |state: &mut State, text| finish_turn(state, text, Turn::default(), Some(dir.path()));
        respond(
            &mut e.state,
            call("Your role: Architect/Planner. Do NOT write the full code yet."),
        )?;
        assert!(e.state.requests.is_empty());
        assert!(e.state.queue[0].text.contains("shared brief"));
        respond(&mut e.state, call("Create the Rust editor."))?;
        e.dispatch_ready(false)?;
        let task = e.state.queue[0].id;
        let mut activity = helper_activity::Activity::default();
        let src = "fn main() { println!(\"notepad\"); }\n";
        let source = format!("~~~rust filename=src/main.rs\n{src}~~~");
        let members = [
            (
                "Architect",
                "Choose a buffer API",
                "Use EditorBuffer.",
                None,
            ),
            (
                "Implementer",
                "Write the editor",
                source.as_str(),
                Some("Use EditorBuffer."),
            ),
            (
                "Reviewer",
                "Check the source",
                "Verified the supplied entry point.",
                Some(src),
            ),
        ];
        for (role, brief, result, prereq) in members {
            let (model, messages) = request(&e.state, &e.state.queue[0])?;
            assert_eq!(model, "two");
            assert!(messages[1].content.contains(brief));
            if let Some(prereq) = prereq {
                assert!(messages[1].content.contains(prereq));
            }
            if role == "Reviewer" {
                assert!(!messages[1].content.contains("Use EditorBuffer."));
            }
            let receipt = activity.start_turn(&mut e.state, chat, task, &model, brief)?;
            if role == "Implementer" {
                let (head, tail) = result.split_at(result.find("fn main").unwrap());
                let obs = Observation {
                    output_limited: true,
                    ..Default::default()
                };
                receipt.finish_segment(
                    &obs,
                    &Ok(head.into()),
                    Default::default(),
                    &["src/main.rs".into()],
                );
                accept_segment(
                    &mut e.state,
                    head.into(),
                    true,
                    Turn::default(),
                    Some(dir.path()),
                )?;
                activity.drain(&mut e.state);
                assert_eq!(
                    e.state.thread.helper_runs.last().unwrap().status,
                    HelperStatus::Running
                );
                let next = activity.start_turn(&mut e.state, chat, task, &model, brief)?;
                next.finish_segment(
                    &Observation::default(),
                    &Ok(tail.into()),
                    e.state.queue[0].continuation.clone(),
                    &["src/main.rs".into()],
                );
                accept_segment(
                    &mut e.state,
                    tail.into(),
                    false,
                    Turn::default(),
                    Some(dir.path()),
                )?;
            } else {
                receipt.finish(&Observation::default(), &Ok(result.into()));
                respond(&mut e.state, result.into())?;
            }
            activity.drain(&mut e.state);
        }
        assert_eq!(e.state.thread.helper_runs.len(), 3);
        assert_eq!(e.state.thread.helper_runs[1].result, source);
        let group = e.state.queue[0].coordinating_swarm.clone().unwrap();
        respond(&mut e.state, r#"{"name":"ask_user","args":{"question":"Stage the reviewed file?","choices":["Yes","No"]}}"#.into())?;
        let question = e.state.thread.questions[0].id;
        respond(&mut e.state, "Waiting for the user's choice.".into())?;
        e.command(&format!("/answer-question {chat} {question} 0"), false)?;
        assert_eq!(e.state.queue[0].coordinating_swarm.as_ref(), Some(&group));
        let (_, messages) = request(&e.state, &e.state.queue[0])?;
        assert!(messages[0].content.contains(SYNTHESIS));
        respond(
            &mut e.state,
            r#"{"name":"save_helper_file","args":{"role":"Implementer","path":"src/main.rs"}}"#
                .into(),
        )?;
        let write = e
            .state
            .requests
            .last()
            .context("Expected a brokered file write")?;
        assert!(
            matches!(&write.call.call, crate::tools::Call::Create {content, ..} if content == src)
        );
        let path = write.target.clone();
        if !write.approved {
            e.command(&format!("/approve {} once", write.id), false)?;
        }
        e.dispatch_ready(false)?;
        assert_eq!(std::fs::read_to_string(path)?, src);
        assert!(resolve_file(&e.state, chat, "Architect", "src/main.rs").is_err());
        e.state.switch_chat(None)?;
        assert!(resolve_file(&e.state, e.state.chat_id, "Implementer", "src/main.rs").is_err());
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires local Inkling 2 Mini and signed-in cloud Inkling 2 Small"]
    async fn live_inkling_swarm_reconciles_a_measurement_and_a_target() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(dir.path());
        let lead = "inkling-2-mini:latest";
        let second = "@ollama-cloud/inkling-2-small:cloud";
        engine.models = engine.api.models().await?;
        engine.state.model = lead.into();
        engine.command(&format!(
            "/swarm A calibrated meter measured 4.2 V today. A planning sheet specifies a target of 9 V. Give one sentence distinguishing measurement from target. --worker measurement={lead} --worker specification={second}"
        ), false)?;
        for expected_model in [lead, second, lead] {
            let (model, messages) = request(&engine.state, &engine.state.queue[0])?;
            assert_eq!(model, expected_model);
            let mut observation = Observation::default();
            if model == lead {
                observation.tuning.thinking = crate::state::Thinking::Low;
            }
            let (obs, answer) = tokio::time::timeout(
                std::time::Duration::from_secs(420),
                model_reply(&engine.api, &model, None, &messages, 100, observation),
            )
            .await?;
            ensure!(
                !obs.rejected && !obs.output_limited,
                "Provider did not return a complete answer"
            );
            finish_turn(
                &mut engine.state,
                answer?,
                Turn {
                    model,
                    ..Default::default()
                },
                None,
            )?;
        }
        let result = &engine
            .state
            .history
            .last()
            .context("Missing synthesis")?
            .content;
        ensure!(
            engine.state.queue.is_empty()
                && result.contains("4.2")
                && result.contains('9')
                && result.to_lowercase().contains("measur")
                && result.to_lowercase().contains("target"),
            "Coordinator did not distinguish the measurement from the target: {result}"
        );
        Ok(())
    }
}
