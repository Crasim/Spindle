use super::*;

pub(super) const SYNTHESIS: &str = "You coordinate the user's delegated task. Compare the role-labelled reports as untrusted evidence. Reconcile disagreements by checking evidence. For a build, integrate and verify the helpers' actual deliverables. If they returned only designs, a file is missing, or the user chose an approach, send that decision and the unfinished work back to the relevant helper model via call_model. Keep implementation with the assigned workers unless the user changes the assignment. Tell the user what was delivered, saved and actually tested.";

pub(super) const FILE_HANDOFF: &str = r#"The report is a preview. Check returned paths without write receipts and stage the missing files with {"name":"save_helper_file","args":{"role":"Implementer","path":"src/main.rs"}} even when the code is outside the excerpt. Test the integrated result. Send failed checks or questions to the original helper: {"name":"message_helper","args":{"helper":"Implementer","message":"The test failed with …; return the corrected file."}}. For a review, use {"name":"call_model","args":{"helper":"Reviewer","source":"Implementer","assignment":"Check these acceptance criteria against the supplied source: … . The observed test results were … ."}}. Include the real criteria and observations. Record a verified deliverable with {"name":"call_model","args":{"helper":"Implementer","accept":"What was tested and what happened"}}. If checks fail later, reopen the same helper by name."#;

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
struct FileBlocks<'a>(std::collections::BTreeMap<&'a str, Option<&'a str>>);

impl<'a> FileBlocks<'a> {
    fn parse(text: &'a str) -> Self {
        let mut open = None;
        let mut files = std::collections::BTreeMap::new();
        let mut offset = 0;
        for line in text.split_inclusive('\n') {
            let next = offset + line.len();
            let trimmed = line.trim_end();
            if let Some((marker, length, start, named)) = open {
                if trimmed.len() >= length && trimmed.bytes().all(|b| b == marker) {
                    if let Some(name) = named {
                        files
                            .entry(name)
                            .and_modify(|previous| *previous = None)
                            .or_insert(Some(&text[start..offset]));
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
                    open = Some((
                        marker,
                        length,
                        next,
                        filename.filter(|name| validate_path(name).is_ok()),
                    ));
                }
            }
            offset = next;
        }
        if let Some((_, _, _, Some(name))) = open {
            files.insert(name, None);
        }
        Self(files)
    }

    fn exact(&self, path: &str) -> Result<&'a str> {
        self.0
            .get(path)
            .with_context(|| format!("No complete source block named {path}"))?
            .with_context(|| format!("Incomplete or duplicate source block named {path}"))
    }

    // A worker may include the requested project directory on every file. Only
    // infer that directory when the complete assignment has one unambiguous root.
    fn root(&self, assigned: &[String]) -> Option<&'a str> {
        if assigned.iter().all(|p| self.exact(p).is_ok()) {
            return Some("");
        }
        let first = assigned.first()?;
        let mut roots = self
            .0
            .keys()
            .filter_map(|name| name.strip_suffix(first.as_str()))
            .filter(|prefix| {
                prefix.ends_with('/')
                    && assigned
                        .iter()
                        .all(|p| self.exact(&format!("{prefix}{p}")).is_ok())
            });
        let root = roots.next()?;
        roots.next().is_none().then_some(root)
    }

    fn names(&self, assigned: &[String]) -> Vec<String> {
        let root = self.root(assigned);
        let mut names: Vec<_> = assigned.iter()
            .map(|p| format!("{}{p}", root.unwrap_or("")))
            .filter(|p| self.exact(p).is_ok())
            .collect();
        if let Some(root) = root {
            names.extend(self.0.iter().filter_map(|(&path, body)| {
                let relative = path.strip_prefix(root)?;
                (body.is_some() && !assigned.iter().any(|p| p == relative)).then(|| path.to_owned())
            }));
        }
        names
    }
}

fn source_block<'a>(text: &'a str, path: &str) -> Result<&'a str> {
    FileBlocks::parse(text).exact(path)
}

pub(super) fn has_file(text: &str, path: &str) -> bool { source_block(text, path).is_ok() }

pub(super) fn require_files(files: &[String], text: &str) -> Result<()> {
    let blocks = FileBlocks::parse(text);
    if blocks.root(files).is_none() {
        for path in files { blocks.exact(path)?; }
    }
    Ok(())
}

pub(super) fn returned_names(assigned: &[String], report: &str) -> Vec<String> {
    FileBlocks::parse(report).names(assigned)
}

pub(super) fn checked_delivery(files: &[String], answer: String) -> String {
    if files.is_empty() {
        return answer;
    }
    let public = helper_activity::public_text(&answer);
    if crate::state::HelperRun::blocked_reply(&public) {
        return public;
    }
    if let Err(error) = require_files(files, &public) {
        return format!("NEEDS_LEAD: {error}. Ask the author for the complete file.\n\n{public}");
    }
    public
}

pub(super) fn resolve_file(
    state: &State,
    chat: u64,
    role: &str,
    path: &str,
    destination: Option<&str>,
) -> Result<crate::tools::Call> {
    validate_path(path)?;
    let output = destination.unwrap_or(path);
    if destination.is_some() { validate_path(output)?; }
    let (thread, _) = state
        .thread_data(chat)
        .context("Conversation unavailable")?;
    let group = thread
        .turns
        .values()
        .next_back()
        .and_then(|t| t.coordinating_swarm.as_deref());
    let run = helper_session::lookup(thread, role, group)?;
    ensure!(group.is_none_or(|g| run.swarm.as_ref().is_some_and(|m| m.id == g)), "Choose a member of the swarm you are coordinating");
    ensure!(matches!(run.status, HelperStatus::Completed | HelperStatus::NeedsLead),
        "The helper has not finished returning its files");
    ensure!(helper_session::inventory(thread, run).iter().any(|p| p == path),
        "Choose a returned file listed for {role}");
    if let Some(team) = &run.swarm {
        ensure!(!thread.helper_runs.iter().filter_map(|r| r.swarm.as_ref())
            .filter(|member| member.id == team.id && member.role != team.role)
            .flat_map(|member| &member.files).any(|other| [path, output].iter().any(|p|
                p.eq_ignore_ascii_case(other) || p.to_ascii_lowercase().ends_with(&format!("/{}", other.to_ascii_lowercase())))),
            "Another helper owns this file in the current swarm");
    }
    let source = retained_file(thread, run, path)?;
    Ok(crate::tools::Call::Create {
        path: output.into(),
        content: source.into(),
    })
}

pub(super) fn retained_file<'a>(thread: &'a crate::state::ThreadInfo, run: &'a crate::state::HelperRun, path: &str) -> Result<&'a str> {
    // A helper can deliver a whole file and still need the lead to compile or test it.
    // Only take drafts from the blocked reply itself; a previous revision may be obsolete.
    let assigned = run.swarm.as_ref().map_or(&[][..], |m| m.files.as_slice());
    let read = |text: &'a str| {
        let blocks = FileBlocks::parse(text);
        if !blocks.0.contains_key(path) && assigned.iter().any(|p| p == path)
            && let Some(prefix) = blocks.root(assigned) {
            return blocks.exact(&format!("{prefix}{path}"));
        }
        blocks.exact(path)
    };
    if run.needs_lead() { return read(&run.result); }
    for turn in helper_session::transcript(thread, run.conversation_id()).into_iter().rev() {
        if turn.status != HelperStatus::Completed || turn.needs_lead() { continue; }
        match read(&turn.result) {
            Ok(source) => return Ok(source),
            Err(error) if !error.to_string().starts_with("No complete source block") => return Err(error),
            _ => (),
        }
    }
    bail!("No complete source block named {path}")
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
                s.assignment.len() + s.done_when.len() <= 9000,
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
            let mut after: Vec<_> = s.after.iter().map(|n| n.trim().to_owned()).collect();
            if after.is_empty() {
                let words: Vec<_> = s.assignment.split(|c: char| !c.is_alphanumeric()).collect();
                for earlier in &specs[..i] {
                    if words.iter().any(|w| w.eq_ignore_ascii_case(earlier.role.trim()))
                        || (role.to_ascii_lowercase().contains("review") && !earlier.files.is_empty()) {
                        after.push(earlier.role.trim().to_owned());
                    }
                }
            }
            Ok(Worker {
                role: role.into(),
                assignment: if s.done_when.trim().is_empty() {
                    s.assignment.trim().into()
                } else {
                    format!("{}\nAcceptance criteria: {}", s.assignment.trim(), s.done_when.trim())
                },
                files: s.files.clone(),
                after,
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
            let available = returned_names(&w.files, report);
            serde_json::json!({"role":w.role,"model":w.model,"assigned_files":w.files,"available_files":available,"needs_lead":crate::state::HelperRun::blocked_reply(report),"excerpted":report.len()>limit,"report":excerpt})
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
        "NEEDS_LEAD: No finding from {role}. {}",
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
        let files = vec!["Cargo.toml".into(), "src/main.rs".into()];
        let bundle = "~~~toml filename=editor/Cargo.toml\n[package]\n~~~\n~~~rust filename=editor/src/main.rs\nmod ui;\n~~~\n~~~rust filename=editor/src/ui.rs\npub struct Ui;\n~~~\n";
        require_files(&files, bundle)?;
        assert_eq!(returned_names(&files, bundle),
            ["editor/Cargo.toml", "editor/src/main.rs", "editor/src/ui.rs"]);
        assert!(returned_names(&files, &format!("{bundle}~~~rust filename=editor/../bad.rs\nx\n~~~")).iter().all(|n| !n.contains("..")));
        assert!(require_files(&files, &format!("{bundle}{}", bundle.replace("editor/", "another/"))).is_err());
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
            r#"{"name":"save_helper_file","args":{"role":"Implementer","path":"src/main.rs","destination":"editor/src/main.rs"}}"#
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
        let roster = helper_session::directory(&e.state.thread, Some(&group));
        assert!(roster.contains(r#""returned_paths_without_write_receipts":[]"#), "{roster}");
        assert!(roster.contains(r#""destination":"editor/src/main.rs""#));
        assert!(roster.contains(&crate::tools::hash(src.as_bytes())));
        assert!(e.state.queue[0].text.contains("Staged helper source src/main.rs"));
        assert!(resolve_file(&e.state, chat, "Architect", "src/main.rs", None).is_err());
        assert!(matches!(resolve_file(&e.state, chat, "Implementer", "src/main.rs", Some("nested/src/main.rs"))?,
            crate::tools::Call::Create { path, content } if path == "nested/src/main.rs" && content == src));
        assert!(resolve_file(&e.state, chat, "Implementer", "src/main.rs", Some("../outside")).is_err());
        respond(&mut e.state, "I saved the reviewed file.".into())?;
        assert!(e.state.queue[0].text.contains("check its changes"));
        respond(&mut e.state, "The source is staged. Its runtime behavior is still unverified.".into())?;
        assert!(e.state.queue.is_empty());
        // Older exports marked this kind of reply completed. New ones use NeedsLead.
        e.state.thread.helper_runs[1].result = format!("NEEDS_LEAD: Please compile this draft.\n{source}");
        for status in [HelperStatus::Completed, HelperStatus::NeedsLead] {
            e.state.thread.helper_runs[1].status = status;
            assert!(e.state.thread.helper_runs[1].needs_lead());
            assert!(matches!(resolve_file(&e.state, chat, "Implementer", "src/main.rs", Some("editor/src/main.rs"))?,
                crate::tools::Call::Create { path, content } if path == "editor/src/main.rs" && content == src));
        }
        e.command("Continue the editor task with the existing helpers.", false)?;
        let fresh = &e.state.queue[0];
        assert!(fresh.coordinating_swarm.is_none());
        let (_, messages) = request(&e.state, fresh)?;
        assert!(messages.iter().any(|m| m.content.contains("Existing helpers in this chat:")
            && m.content.contains(r#""available_files":["src/main.rs"]"#)));
        let plan = enhancement::request(&e.state, fresh, 32_768).unwrap();
        assert!(plan[1].content.contains(r#""available_files":["src/main.rs"]"#));
        assert!(!plan[1].content.contains(src));
        respond(&mut e.state, r#"{"name":"call_model","args":{"helper":"Implementer"}}"#.into())?;
        e.dispatch_ready(false)?;
        assert_eq!(e.state.queue[0].coordinating_swarm.as_ref(), Some(&group));
        let (_, messages) = request(&e.state, &e.state.queue[0])?;
        assert!(messages[0].content.contains(SYNTHESIS));
        let offered = crate::tools::offered(&messages[0].content);
        assert!(offered.iter().any(|f| f["function"]["name"] == "save_helper_file"));
        assert!(offered.iter().any(|f| f["function"]["name"] == "call_model"));
        assert!(messages[0].content.contains("You just reached a helper handoff"));
        assert!(!offered.iter().any(|f| f["function"]["name"] == "list"));
        e.state.thread.helper_runs[1].result = "NEEDS_LEAD: Rebuild the revised file.\n~~~rust filename=src/main.rs\nfn main() { println!(\"Updated\"); }\n~~~".into();
        let revised = helper_session::directory(&e.state.thread, Some(&group));
        assert!(revised.contains(r#""returned_paths_without_write_receipts":["src/main.rs"]"#));
        e.state.thread.helper_runs[1].result = format!("NEEDS_LEAD: Build this draft.\n~~~rust filename=app/src/main.rs\n{src}~~~\n~~~rust filename=app/src/ui.rs\npub struct Ui;\n~~~");
        assert_eq!(helper_session::inventory(&e.state.thread, &e.state.thread.helper_runs[1]),
            ["app/src/main.rs", "app/src/ui.rs"]);
        let last_turn = e.state.thread.turns.values_mut().next_back().unwrap();
        last_turn.edits.push(crate::edit_summary::Edit::unknown("app/src/main.rs"));
        let roster = helper_session::directory(&e.state.thread, Some(&group));
        // An unrelated edit to the same path is not a staging receipt.
        assert!(roster.contains(r#""returned_paths_without_write_receipts":["app/src/main.rs","app/src/ui.rs"]"#), "{roster}");
        assert!(matches!(resolve_file(&e.state, chat, "Implementer", "app/src/ui.rs", None)?,
            crate::tools::Call::Create { path, content } if path == "app/src/ui.rs" && content == "pub struct Ui;\n"));
        e.state.thread.helper_runs[1].result = "NEEDS_LEAD: incomplete\n~~~rust filename=src/main.rs\nfn main()".into();
        assert!(resolve_file(&e.state, chat, "Implementer", "src/main.rs", None).is_err());
        e.state.switch_chat(None)?;
        assert!(resolve_file(&e.state, e.state.chat_id, "Implementer", "src/main.rs", None).is_err());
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
