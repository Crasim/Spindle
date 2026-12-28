use super::super::tests::fixture;
use super::*;

fn begin(e: &mut Engine, watch: Watch) -> Result<u64> {
    e.state.model_access.insert(
        "one".into(),
        Profile {
            normal: Access::Draft,
            ..Default::default()
        },
    );
    e.state.monitor.0.lock().unwrap().owner = Some(Owner::Begin {
        godot: None,
        chat: e.state.chat_id,
        model: "one".into(),
        prompt: "Inspect test.txt and propose a correction".into(),
        files: Files::from([("test.txt".into(), "sample".into())]),
        preset: Preset {
            watch,
            ..Default::default()
        },
        save: true,
    });
    e.command("/supervision", false)?;
    Ok(e.state.queue[0].run_id())
}
fn respond(e: &mut Engine, text: &str) -> Result<()> {
    let _ = request(&e.state, e.state.queue.front().context("no task")?)?;
    finish_turn(&mut e.state, text.into(), Turn::default(), Some(&e.root))?;
    Ok(())
}
const CREATE: &str = r#"{"name":"create","args":{"path":"new.txt","content":"draft"}}"#;
const LIST: &str = r#"{"name":"list","args":{}}"#;

#[test]
fn watch_continues_partial_json_once_and_rechecks_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let run = begin(&mut e, Watch::Live)?;
    let (prefix, suffix) = CREATE.split_at(40);
    let cutoff = Turn {
        model: "one".into(),
        output: 16384,
        output_budget: Some(16384),
        ..Turn::default()
    };
    accept_segment(&mut e.state, prefix.to_string(), true, cutoff, None)?;
    pump(&mut e.state);
    assert!(e.state.monitor.0.lock().unwrap().labs[&run].next.is_none());
    let (_, messages) = request(&e.state, &e.state.queue[0])?;
    assert_eq!(messages[messages.len() - 2].content, prefix);
    assert_eq!(e.state.queue[0].continuation.retry_output, Some(32768));
    accept_segment(
        &mut e.state,
        suffix.to_string(),
        false,
        Turn::default(),
        None,
    )?;
    pump(&mut e.state);
    assert_eq!(
        e.state.monitor.0.lock().unwrap().labs[&run].files["new.txt"],
        "draft"
    );
    assert_eq!(e.state.queue[0].continuation.retry_output, None);
    assert!(e.state.requests.is_empty() && !dir.path().join("new.txt").exists());
    Ok(())
}

#[test]
fn watch_empty_limit_changes_prompt_then_stops_without_approving() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let run = begin(&mut e, Watch::Step)?;
    for count in 1..=2 {
        let cutoff = Turn {
            model: "one".into(),
            output: 16384,
            output_budget: Some(16384),
            ..Turn::default()
        };
        let notice = accept_segment(&mut e.state, "   ".into(), true, cutoff, None)?;
        assert!(notice.contains("Spindle requested up to 16384"));
        let t = &e.state.queue[0];
        assert_eq!(t.continuation.output, 16384 * count);
        if count == 1 {
            let (_, msgs) = request(&e.state, t)?;
            assert!(
                msgs.last()
                    .unwrap()
                    .content
                    .contains("next complete tool call")
            );
        } else {
            assert_eq!(t.hold_reason.as_deref(), Some(CHAT_PAUSED));
        }
    }
    let hub = e.state.monitor.0.lock().unwrap();
    assert!(hub.labs[&run].status.contains("paused"));
    assert!(hub.labs[&run].next.is_none());
    assert_eq!(hub.labs[&run].files, hub.labs[&run].original);
    Ok(())
}

#[test]
fn step_by_step_copy_isolated_and_expires() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let run = begin(&mut e, Watch::Step)?;
    let hub = e.state.monitor.clone();
    respond(&mut e, CREATE)?;
    pump(&mut e.state);
    assert!(e.state.queue.is_empty());
    {
        let mut h = hub.0.lock().unwrap();
        let l = h.labs.get_mut(&run).unwrap();
        assert!(l.needs_review() && !l.files.contains_key("new.txt"));
        l.released = Some(l.next.as_ref().unwrap().ticket);
        l.pause("pause");
        assert!(l.released.is_none());
        l.resume();
        l.released = Some(l.next.as_ref().unwrap().ticket);
    }
    pump(&mut e.state);
    assert_eq!(e.state.queue[0].run_id(), run);
    assert!(
        request(&e.state, &e.state.queue[0])?
            .1
            .last()
            .unwrap()
            .content
            .contains("Created new.txt")
    );
    assert_eq!(hub.0.lock().unwrap().labs[&run].files["new.txt"], "draft");
    assert!(!dir.path().join("new.txt").exists());
    let bytes = serde_json::to_vec(&e.state)?;
    let restored: State = serde_json::from_slice(&bytes)?;
    assert!(restored.monitor.0.lock().unwrap().labs.is_empty());
    assert!(request(&restored, &e.state.queue[0]).is_err());
    respond(&mut e, "Ready")?;
    assert!(hub.0.lock().unwrap().labs[&run].ended);
    assert_eq!(profile(&e.state, "one").normal, Access::Draft);
    assert!(e.command("/supervision", false).is_err());
    Ok(())
}
#[test]
fn watch_does_not_ask_for_reads_and_stops_before_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let run = begin(&mut e, Watch::Changes)?;
    respond(&mut e, LIST)?;
    pump(&mut e.state);
    assert!(e.state.requests.is_empty());
    let (_, msgs) = request(&e.state, &e.state.queue[0])?;
    assert!(msgs.last().unwrap().content.contains("test.txt"));
    respond(&mut e, CREATE)?;
    pump(&mut e.state);
    assert!(e.state.monitor.0.lock().unwrap().labs[&run].needs_review());
    Ok(())
}
#[test]
fn monitor_loss_expiry_and_switch_invalidate_access() -> Result<()> {
    for why in 0..4 {
        let dir = tempfile::tempdir()?;
        let mut e = fixture(dir.path());
        let run = begin(&mut e, Watch::Live)?;
        respond(&mut e, CREATE)?;
        {
            let mut h = e.state.monitor.0.lock().unwrap();
            let l = h.labs.get_mut(&run).unwrap();
            match why {
                0 => l.pulse = Instant::now() - Duration::from_secs(10),
                1 => l.until = Instant::now(),
                2 => e.state.model = "two".into(),
                _ => e.state.model_access.get_mut("one").unwrap().locked = true,
            }
        }
        pump(&mut e.state);
        let h = e.state.monitor.0.lock().unwrap();
        let l = &h.labs[&run];
        assert!(l.cancel.load(Ordering::Acquire));
        assert!(l.ended || l.paused);
        assert!(!l.files.contains_key("new.txt"));
    }
    Ok(())
}
#[test]
fn never_route_unavailable_tools_or_inherit_supervision() -> Result<()> {
    for text in [
        r#"{"name":"host_shell","args":{"shell":"powershell","command":"pwd"}}"#,
        r#"{"name":"create","args":{"path":"../sibling","content":"x"}}"#,
        r#"{"name":"test","args":{"path":"outside"}}"#,
        r#"{"name":"call_model","args":{"model":"two","assignment":"test"}}"#,
    ] {
        let dir = tempfile::tempdir()?;
        let mut e = fixture(dir.path());
        let run = begin(&mut e, Watch::Live)?;
        respond(&mut e, text)?;
        pump(&mut e.state);
        assert!(e.state.requests.is_empty() && e.state.queue.is_empty());
        assert!(e.state.monitor.0.lock().unwrap().labs[&run].ended);
        assert!(e.jobs.started.is_none());
    }
    Ok(())
}
#[test]
fn profile_owner_lock_and_plain_chat() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    e.state.model_access.insert(
        "one".into(),
        Profile {
            normal: Access::Chat,
            locked: true,
            ..Default::default()
        },
    );
    e.state.monitor.0.lock().unwrap().owner = Some(Owner::Begin {
        godot: None,
        model: "one".into(),
        chat: e.state.chat_id,
        preset: Default::default(),
        files: Default::default(),
        prompt: "Ignored".into(),
        save: false,
    });
    assert!(e.command("/supervision", false).is_err());
    e.command("tell me a story", false)?;
    respond(&mut e, CREATE)?;
    assert!(e.state.requests.is_empty() && !dir.path().join("new.txt").exists());
    Ok(())
}
#[test]
fn filename_validation_and_stale_edits() {
    for x in [
        "../x", ".ssh/id", "/a", "\\\\host", "a:stream", "CON", "LPT1.txt", "a/./b", "x/../a",
    ] {
        assert!(!valid_path(x), "{x}");
    }
    assert!(valid_path("subfolder/test_one.py"));
    let s = State::default();
    let mut l = Lab::new(
        &s,
        s.chat_id,
        "one",
        "t".into(),
        Files::from([("a".into(), "old".into())]),
        Preset::default(),
        false,
    );
    let bad = Call::Patch {
        path: "a".into(),
        hash: "bad".into(),
        find: "old".into(),
        replace: "new".into(),
    };
    assert!(apply(&mut l, &bad).is_err());
    assert_eq!(l.files["a"], "old");
}

#[test]
fn supervision_restricted_work_survives_chat_trust_and_profile_change() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    e.command("/trust chat full", false)?;
    e.command("Summarize only", false)?;
    let apply_profile = |e: &mut Engine, normal: Access| -> Result<()> {
        e.state.monitor.0.lock().unwrap().owner = Some(Owner::Profile(
            "one".into(),
            Profile {
                normal,
                ..Default::default()
            },
        ));
        e.command("/supervision", true)?;
        Ok(())
    };
    apply_profile(&mut e, Access::Draft)?;
    let (_, messages) = request(&e.state, &e.state.queue[0])?;
    assert!(messages[0].content.contains("No tools"));
    apply_profile(&mut e, Access::Configured)?;
    assert!(request(&e.state, &e.state.queue[0]).is_err());
    finish_turn(
        &mut e.state,
        CREATE.into(),
        Turn::default(),
        Some(dir.path()),
    )?;
    assert!(e.state.requests.is_empty() && !dir.path().join("new.txt").exists());
    Ok(())
}

#[test]
#[ignore = "requires the installed Spindle Python runtime and an OS sandbox"]
fn supervision_live_sandbox_success_and_cancel() -> Result<()> {
    let tests = |body: &str| {
        Files::from([(
            "test_demo.py".to_string(),
            format!(
                "import time, unittest\nclass Fixture(unittest.TestCase):\n    def test_fixture(self):\n        {body}\n"
            ),
        )])
    };
    let s = State::default();
    let mut lab = Lab::new(
        &s,
        s.chat_id,
        "one",
        "temporary check".into(),
        Files::new(),
        Preset::default(),
        true,
    );
    let success = check(tests("self.assertEqual(6 * 7, 42)"), lab.cancel.clone())?;
    assert!(success.contains("Ran 1 test"), "{success}");
    let stop = lab.cancel.clone();
    let worker = std::thread::spawn(move || check(tests("time.sleep(30)"), stop));
    std::thread::sleep(Duration::from_secs(2));
    let start = Instant::now();
    lab.pause("Pause clicked");
    let error = worker.join().unwrap().unwrap_err().to_string();
    assert!(error.contains("stopped by the user"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}

#[test]
fn repeated_reads_are_suppressed_across_intervening_calls() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    let run = begin(&mut e, Watch::Live)?;
    let read = r#"{"name":"read","args":{"path":"test.txt"}}"#;
    for call in [read, LIST, read] {
        respond(&mut e, call)?;
        pump(&mut e.state);
    }
    let hub = e.state.monitor.clone();
    let mut h = hub.0.lock().unwrap();
    let lab = h.labs.get_mut(&run).unwrap();
    assert_eq!(lab.repeats, 1);
    assert_eq!(
        lab.events
            .iter()
            .filter(|(_, k, s)| k == "Started" && s == "Read test.txt")
            .count(),
        1
    );
    lab.files.insert("test.txt".into(), "updated".into());
    drop(h);
    respond(&mut e, read)?;
    pump(&mut e.state);
    assert!(
        hub.0.lock().unwrap().labs[&run]
            .transcript
            .last()
            .unwrap()
            .content
            .contains("updated")
    );
    Ok(())
}

#[test]
fn godot_scope_cannot_select_commands_or_patch_unselected_files() {
    assert!(
        describe(
            &Call::Test {
                path: Some("foreign.exe".into())
            },
            Scope::Godot
        )
        .is_err()
    );
    assert!(describe(&Call::Test { path: None }, Scope::Edit).is_err());
    assert!(
        godot::edit(
            r#"{"path":"outside.gd","find":"a","replace":"b"}"#,
            &Files::new()
        )
        .is_none()
    );
    assert!(
        godot::edit(
            r#"{"path":"inside.gd","find":"a","replace":"b","exec":"bad"}"#,
            &Files::from([("inside.gd".into(), "a".into())])
        )
        .is_none()
    );
}

#[cfg(windows)]
#[test]
#[ignore = "requires a local editor, template and verified Windows sandbox"]
fn godot_private_fixture() -> Result<()> {
    let editor = PathBuf::from(std::env::var_os("SPINDLE_QA_EDITORS").context("editor folder")?);
    let templates = PathBuf::from(std::env::var_os("SPINDLE_QA_TEMPLATES").context("templates")?);
    let kit = godot::discover(&editor, &templates)?;
    let files=Files::from([
        ("project.godot".into(),"config_version=5\n[application]\nconfig/name=\"Check\"\nrun/main_scene=\"res://main.tscn\"\n[rendering]\nrenderer/rendering_method=\"gl_compatibility\"\n".into()),
        ("main.tscn".into(),"[gd_scene format=3]\n[node name=\"Main\" type=\"Node\"]\n".into()),
        ("tests/simple.gd".into(),"extends SceneTree\nfunc _init():\n    print(\"fixture passed\")\n    quit(0)\n".into()),
    ]);
    let mut flow = godot::Flow::new(kit, &files)?;
    while *flow.step() != godot::Phase::Done {
        let report = flow
            .job()
            .execute(files.clone(), Arc::new(AtomicBool::new(false)))?;
        println!("{}", report.output);
        ensure!(report.passed, "Fixture failed");
        flow.accept(report)?;
    }
    assert!(flow.build.unwrap().is_file());
    Ok(())
}

#[cfg(windows)]
#[test]
fn repair_context_targets_one_diagnostic() -> Result<()> {
    let kit = godot::Kit {
        editor: "editor.exe".into(),
        template: "template.exe".into(),
        version: "4.7.stable".into(),
    };
    let files = Files::from([
        ("project.godot".into(), String::new()),
        ("unrelated.gd".into(), "unrelated source".into()),
        (
            "scene.gd".into(),
            (1..=500).map(|n| format!("# line {n}\n")).collect(),
        ),
    ]);
    let mut flow = godot::Flow::new(kit, &files)?;
    flow.issue=Some("SCRIPT ERROR: Parse Error: Could not preload resource script res://unrelated.gd\nSCRIPT ERROR: Parse Error: Expected identifier\nat: GDScript::reload (res://scene.gd:245)".into());
    let focused = flow.instruction(&files, "");
    assert!(focused.contains("# line 245") && !focused.contains("# line 400"));
    assert!(!focused.contains("unrelated source"));
    assert!(focused.contains("Expected identifier"));
    Ok(())
}
