use super::*;
use crate::engine::tests::fixture;

const PLAN: &str = r#"{"shared":"Use a coherent fictional setting.","items":["Rain moth","Sun owl"],"steps":[{"task":"Describe the silhouette","check":"One distinctive feature"},{"task":"Describe its habitat","check":"Relate it to the feature"}]}"#;
fn input(e: &Engine) -> Result<String> {
    let task = e.state.queue.front().unwrap();
    Ok(request(&e.state, task)?
        .1
        .into_iter()
        .map(|m| m.content.clone())
        .collect::<Vec<_>>()
        .join("\n"))
}

#[test]
fn eight_subjects_get_forty_separate_assignments_in_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let chat = e.state.chat_id;
    e.command(
        "/worklist --count 8 Design a set of fictional creatures",
        false,
    )?;
    assert!(input(&e)?.contains("exactly 8"));
    finish(&mut e.state, PLAN.into())?;
    assert_eq!(e.state.worklists[&chat].phase, Phase::Plan);
    assert!(e.command("/worklist start", false).is_err());
    let plan = Plan {
        shared: "Invent a field guide for a fantasy world.".into(),
        items: (0..8).map(|i| format!("Fable_{i}")).collect(),
        steps: [
            "silhouette",
            "color palette",
            "habitat",
            "behavior",
            "portrait brief",
        ]
        .into_iter()
        .map(|key| Step {
            task: format!("Develop {key}"),
            check: format!("Specify a distinctive {key}"),
        })
        .collect(),
    };
    e.command(
        &format!("/worklist set {}", serde_json::to_string(&plan)?),
        false,
    )?;
    e.command("/worklist start", false)?;
    let run = e.state.queue[0].run_id();
    for i in 0..40 {
        let item = i / 5;
        let step = i % 5;
        assert_eq!(e.state.queue.len(), 1);
        assert_eq!(e.state.queue[0].run_id(), run);
        let prompt = input(&e)?;
        assert!(prompt.contains(&plan.items[item]) && prompt.contains(&plan.steps[step].task));
        assert!(!prompt.contains(&plan.items[(item + 1) % 8]));
        if step < 4 {
            assert!(!prompt.contains(&plan.steps[step + 1].task));
        }
        if step > 0 {
            assert!(prompt.contains(&format!("Result_{}_{}", item, step - 1)));
        }
        if step == 0 && item > 0 {
            assert!(!prompt.contains(&format!("Result_{}_4", item - 1)));
        }
        finish(
            &mut e.state,
            format!(
                "Result_{item}_{step}\nSTEP COMPLETE: Checked unique detail for {item} {step}."
            ),
        )?;
        assert_eq!(e.state.worklists[&chat].receipts.len(), i + 1);
    }
    assert!(e.state.queue.is_empty());
    assert_eq!(e.state.worklists[&chat].phase, Phase::Done);
    Ok(())
}

#[test]
fn plans_first_then_isolates_subjects_and_resumes_after_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    e.command("/worklist Design two fictional creatures", false)?;
    assert!(input(&e)?.contains("Plan only"));
    finish(&mut e.state, PLAN.into())?;
    assert!(e.state.queue.is_empty());
    let id = e.state.chat_id;
    assert_eq!(e.state.worklists[&id].phase, Phase::Ready);
    e.command("/worklist start", false)?;
    let first = input(&e)?;
    assert!(
        first.contains("Rain moth")
            && !first.contains("Sun owl")
            && !first.contains("Describe its habitat")
    );
    let run = e.state.queue[0].run_id();
    finish(&mut e.state,"A triangular wing with a single window.\nSTEP COMPLETE: Window distinguishes the triangular wing.".into())?;
    assert_eq!(e.state.queue.len(), 1);
    assert_eq!(e.state.queue[0].run_id(), run);
    assert!(input(&e)?.contains("triangular wing"));
    e.command("/worklist pause", true)?;
    finish(
        &mut e.state,
        "Rainfall filters through its windows.\nSTEP COMPLETE: Lives in a rainy forest.".into(),
    )?;
    assert!(e.state.queue.is_empty());
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    e.command("/worklist resume", false)?;
    let next = input(&e)?;
    assert!(
        next.contains("Sun owl")
            && !next.contains("triangular wing")
            && !next.contains("Rain moth")
    );
    finish(&mut e.state, "Done".into())?;
    assert!(e.state.queue.is_empty());
    assert_eq!(e.state.worklists[&id].receipts.len(), 2);
    e.command("/worklist resume", false)?;
    for text in ["Golden plumage", "Sunny cliff"] {
        finish(
            &mut e.state,
            format!("{text}\nSTEP COMPLETE: Confirmed the specific details of {text}."),
        )?;
    }
    assert_eq!(e.state.worklists[&id].phase, Phase::Done);
    assert_eq!(e.state.worklists[&id].receipts.len(), 4);
    assert!(e.state.queue.is_empty());
    Ok(())
}

#[test]
fn review_can_return_a_step_but_never_advances_on_a_bad_verdict() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    e.command("/worklist Design two creatures", false)?;
    finish(&mut e.state, PLAN.into())?;
    e.command("/worklist start review", false)?;
    let id = e.state.chat_id;
    for attempt in 0..2 {
        finish(
            &mut e.state,
            format!("White wings {attempt}\nSTEP COMPLETE: They are bright white."),
        )?;
        assert_eq!(e.state.worklists[&id].phase, Phase::Review);
        assert!(input(&e)?.contains("White wings"));
        finish(&mut e.state, "REVISE: Distinguish the wing outline".into())?;
        if attempt == 0 {
            assert!(input(&e)?.contains("Distinguish the wing outline"));
        }
    }
    assert!(e.state.queue.is_empty() && e.state.worklists[&id].receipts.is_empty());
    e.command("/worklist resume", false)?;
    finish(
        &mut e.state,
        "White heart-shaped wings.\nSTEP COMPLETE: The outline is heart-shaped.".into(),
    )?;
    finish(
        &mut e.state,
        "PASS: Identifiable heart-shaped outline specified.".into(),
    )?;
    assert_eq!(e.state.worklists[&id].receipts.len(), 1);
    assert!(input(&e)?.contains("Describe its habitat"));
    Ok(())
}

#[test]
fn a_file_list_is_local_and_a_claim_cannot_replace_read_evidence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("src"))?;
    for name in ["a.txt", "src/b.txt", ".env", "vault.kdbx", "photo.PNG"] {
        std::fs::write(project.join(name), "evidence")?;
    }
    std::fs::File::create(project.join("huge.txt"))?.set_len(crate::tools::MAX_READ + 1)?;
    e.state.thread.project = Some(project);
    let id = e.state.chat_id;
    e.command("/worklist files Inspect for typos", false)?;
    assert!(!input(&e)?.contains("a.txt"));
    finish(&mut e.state, PLAN.into())?;
    assert_eq!(e.state.worklists[&id].plan.items, ["a.txt", "src/b.txt"]);
    let w = &e.state.worklists[&id];
    assert_eq!(w.excluded, 2);
    assert_eq!(
        w.omitted,
        ["Over 2 MB · huge.txt", "Binary format · photo.PNG"]
    );
    let plan: Plan = serde_json::from_str(PLAN)?;
    let begin = |omit: &str| {
        format!(
            "/worklist begin {}",
            serde_json::json!([false, plan, [omit]])
        )
    };
    assert!(e.command(&begin("not-in-inventory"), false).is_err());
    e.command(&begin("src/b.txt"), false)?;
    assert_eq!(e.state.worklists[&id].plan.items, ["a.txt"]);
    assert!(
        e.command("/worklist show", true)?
            .contains("Excluded by you · src/b.txt")
    );
    assert!(!input(&e)?.contains("src/b.txt"));
    assert!(!input(&e)?.contains("Sun owl"));
    finish(
        &mut e.state,
        "No issues.\nSTEP COMPLETE: Read all the files.".into(),
    )?;
    assert!(e.state.queue.is_empty() && e.state.worklists[&id].receipts.is_empty());
    assert!(e.state.worklists[&id].reason.contains("no successful read"));
    Ok(())
}

#[test]
fn planner_can_ask_and_cannot_invoke_tools_or_start_duplicate_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    e.command("/worklist Inspect the drafts", false)?;
    finish(&mut e.state, r#"{"question":"Which drafts?"}"#.into())?;
    assert!(e.state.queue.is_empty());
    e.command("/worklist answer first two", false)?;
    assert!(input(&e)?.contains("first two"));
    finish(
        &mut e.state,
        r#"{"name":"read","args":{"path":"x"}}"#.into(),
    )?;
    assert!(e.state.requests.is_empty() && e.state.queue.is_empty());
    assert!(
        e.command(
            &format!("/worklist set {}", PLAN.replace("Sun owl", "Rain moth")),
            false
        )
        .is_err()
    );
    e.command(&format!("/worklist set {PLAN}"), false)?;
    e.command("/worklist start", false)?;
    assert!(e.command("/worklist start", false).is_err());
    let id = e.state.chat_id;
    e.cancel_reply(id, e.state.queue[0].id)?;
    assert!(e.state.worklists[&id].active.is_none());
    e.command("/worklist resume", false)?;
    stop_failed_task(&mut e.state, "Model unavailable");
    assert_eq!(e.state.worklists[&id].reason, "Model unavailable");
    Ok(())
}

#[test]
fn real_read_results_must_cover_the_assigned_file_before_advancing() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let mut e = fixture(&root);
    let project = crate::projects::create(&root, "Audit")?;
    std::fs::write(project.path.join("a.txt"), "first\nsecond\nthird")?;
    std::fs::write(project.path.join("b.txt"), "next file")?;
    e.state.thread.project = Some(project.path);
    let chat = e.state.chat_id;
    e.command("/worklist files Check every line", false)?;
    finish(
        &mut e.state,
        r#"{"steps":[{"task":"Identify typos","check":"Cite specific lines"}]}"#.into(),
    )?;
    e.command("/worklist start", false)?;
    let read = |e: &mut Engine, start, lines| -> Result<()> {
        finish_turn(
            &mut e.state,
            serde_json::json!({"name":"read","args":{"path":"a.txt","start":start,"lines":lines}})
                .to_string(),
            Turn::default(),
            Some(&root),
        )?;
        e.dispatch_ready(false)?;
        assert!(
            e.state.queue.front().is_some_and(|q| q.tool_result),
            "requests: {}",
            e.state.requests.len()
        );
        assert!(input(e)?.contains("Acceptance check: Cite specific lines"));
        Ok(())
    };
    read(&mut e, 1, 1)?;
    read(&mut e, 3, 1)?;
    let report = "No typos in lines 1–3.\nSTEP COMPLETE: I checked three lines.";
    finish(&mut e.state, report.into())?;
    assert!(e.state.queue.is_empty());
    assert!(
        e.state.worklists[&chat].reason.contains("before line 2"),
        "{}",
        e.state.worklists[&chat].reason
    );
    e.command("/worklist resume", false)?;
    read(&mut e, 1, 3)?;
    finish(&mut e.state, report.into())?;
    assert_eq!(e.state.worklists[&chat].receipts.len(), 1);
    assert!(input(&e)?.contains("b.txt"));
    Ok(())
}

#[test]
fn disk_checkpoint_keeps_next_assignment_in_its_original_chat() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let chat = e.state.chat_id;
    e.command("/worklist Draft a field guide", false)?;
    finish(&mut e.state, PLAN.into())?;
    e.command("/worklist start", false)?;
    let run = e.state.queue[0].run_id();
    finish(
        &mut e.state,
        "Mirrored wings.\nSTEP COMPLETE: Distinctive mirrored wings.".into(),
    )?;
    e.state.switch_chat(None)?;
    let other = e.state.chat_id;
    assert_ne!(other, chat);
    let (store, _) = crate::state::Store::open_directory(dir.path())?;
    store.save(&e.state)?;
    drop(store);
    let (_store, state) = crate::state::Store::open_directory(dir.path())?;
    e.state = state;
    reconcile(&mut e);
    assert_eq!(e.state.queue.len(), 1);
    assert_eq!(e.state.queue[0].run_id(), run);
    assert!(input(&e)?.contains("Mirrored wings"));
    finish(
        &mut e.state,
        "Forest habitat.\nSTEP COMPLETE: Reflects green leaves.".into(),
    )?;
    assert_eq!(e.state.chat_id, other);
    assert!(e.state.history.is_empty());
    assert_eq!(e.state.worklists[&chat].receipts.len(), 2);
    assert!(input(&e)?.contains("Sun owl"));
    e.state.queue.clear();
    reconcile(&mut e);
    assert!(e.state.worklists[&chat].active.is_none());
    assert_eq!(e.state.worklists[&chat].receipts.len(), 2);
    Ok(())
}

#[test]
fn audit_disallows_edits_and_reads_outside_the_assignment() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let mut e = fixture(&root);
    let project = crate::projects::create(&root, "Audit")?;
    std::fs::write(project.path.join("a.txt"), "original")?;
    std::fs::write(project.path.join("b.txt"), "outside material")?;
    e.state.thread.project = Some(project.path.clone());
    e.command("/worklist files Check for typos", false)?;
    finish(&mut e.state, PLAN.into())?;
    e.command("/worklist start", false)?;
    for call in [
        r#"{"name":"read","args":{"path":"b.txt"}}"#,
        r#"{"name":"write","args":{"path":"a.txt","content":"changed"}}"#,
    ] {
        finish_turn(&mut e.state, call.into(), Turn::default(), Some(&root))?;
        assert!(e.state.requests.is_empty());
        assert!(input(&e)?.contains("only reads of the assigned file"));
        assert!(!input(&e)?.contains("outside material"));
    }
    assert_eq!(
        std::fs::read_to_string(project.path.join("a.txt"))?,
        "original"
    );
    assert!(e.state.worklists[&e.state.chat_id].receipts.is_empty());
    Ok(())
}
