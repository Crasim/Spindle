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
