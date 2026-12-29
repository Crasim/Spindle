use super::*;
use crate::state::Store;
use crate::sync::{
    adapter::SyncState,
    placement::{Selection, Target},
    space::{Space, tests::joined},
};

fn restart(e: &mut Engine, dir: &std::path::Path) -> Result<()> {
    drop(e.store.take());
    let (store, state) = Store::open_directory(dir)?;
    e.state = state;
    e.store = Some(store);
    Ok(())
}

#[tokio::test]
async fn lost_ack_restart_and_partial_upload_never_duplicate_the_job() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut a = Space::create("Workstation", None)?;
    let b = joined(&mut a, "Phone");
    let hid = a.id.device.id.clone();
    let pid = b.id.device.id.clone();
    let peers = |own: &str| {
        vec![
            (hid.clone(), "Workstation".into(), own == hid, false),
            (pid.clone(), "Phone".into(), own == pid, false),
        ]
    };
    let hd = dir.path().join("desktop");
    let pd = dir.path().join("phone");
    let mut host = super::super::tests::fixture(&hd);
    let mut phone = super::super::tests::fixture(&pd);
    for (e, id, d) in [
        (&mut host, a.id.clone(), &hd),
        (&mut phone, b.id.clone(), &pd),
    ] {
        e.store = Some(Store::open_directory(d)?.0);
        let mut s = SyncState::new(id);
        s.chats.insert(e.state.chat_id, "example".into());
        e.state.space = Some(s);
    }
    host.state
        .space
        .as_mut()
        .unwrap()
        .device_rules
        .entry(pid.clone())
        .or_default()
        .host_conversations = true;
    let chat = phone.state.chat_id;
    Selection::ChatDevice {
        chat,
        device: Target::Device(hid.clone()),
    }
    .apply(&mut phone.state)?;
    let mut tx = Live::default();
    let mut rx = Live::default();
    let mut work = BTreeMap::new();
    let mut note = String::new();
    let text = "section of the attachment\n".repeat(10_000);
    tx.start(
        &mut phone.state,
        chat,
        &hid,
        "Workstation",
        Action::Attach {
            prompt: "Analyze".into(),
            files: vec![("log.txt".into(), text.clone())],
            images: vec![],
        },
        None,
    )?;
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    thread_live::transfer_test_frame(&b.id, &a.id);
    rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
    assert!(host.state.queue.is_empty());
    // The partial request did not reach the last chunk. Crash the sender and
    // restore from the on-disk session, without calling a final shutdown save.
    tx.clear();
    restart(&mut phone, &pd)?;
    assert_eq!(
        phone.state.space.as_ref().unwrap().delivery.outgoing.len(),
        1
    );
    for _ in 0..8 {
        thread_live::transfer_test_frame(&a.id, &b.id);
        tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
        thread_live::transfer_test_frame(&b.id, &a.id);
        rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
        if !host.state.queue.is_empty() {
            break;
        }
    }
    assert_eq!(host.state.queue.len(), 1, "{note}");
    assert_eq!(host.state.queue[0].pastes[0].text, text);
    let original = host.state.queue[0].id;
    // Lose the acknowledgement. Neither process can use the in-memory channel.
    tx.clear();
    rx.clear();
    restart(&mut host, &hd)?;
    restart(&mut phone, &pd)?;
    assert_eq!(host.state.queue[0].id, original);
    assert!(
        phone
            .state
            .space
            .as_ref()
            .unwrap()
            .delivery
            .outgoing
            .values()
            .next()
            .unwrap()
            .exposed
    );
    host.state.space.as_mut().unwrap().accepted_starts.clear();
    host.state
        .space
        .as_mut()
        .unwrap()
        .delivery
        .received
        .values_mut()
        .next()
        .unwrap()
        .at -= 180_000;
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    thread_live::transfer_test_frame(&b.id, &a.id);
    rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
    thread_live::transfer_test_frame(&a.id, &b.id);
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    assert!(
        phone
            .state
            .space
            .as_ref()
            .unwrap()
            .delivery
            .outgoing
            .is_empty(),
        "{note}"
    );
    assert!(
        note.contains("accepted") && note.contains("paused"),
        "{note}"
    );
    assert_eq!(host.state.queue.len(), 1);
    assert_eq!(host.state.queue[0].id, original);
    // Spindle opens recovered jobs on hold. A receipt must not bypass that.
    assert!(host.state.held && tx.watching.is_empty());
    host.state.held = false;
    rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
    thread_live::transfer_test_frame(&a.id, &b.id);
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    let run = tx.watching[&chat].work.run.clone();
    tx.send(
        chat,
        hid.clone(),
        run,
        Action::Queue("Follow up".into()),
        None,
    )?;
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    thread_live::transfer_test_frame(&b.id, &a.id);
    rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
    assert_eq!(host.state.queue.len(), 2);
    rx.clear();
    restart(&mut host, &hd)?;
    // The sender is still retrying the same ID. The receiving live lease has changed.
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    thread_live::transfer_test_frame(&b.id, &a.id);
    rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
    assert_eq!(host.state.queue.len(), 2);
    assert_eq!(
        host.state.space.as_ref().unwrap().delivery.received.len(),
        2
    );
    // A host restored without its receipts cannot confirm execution. Even a
    // second reconnect only asks for the ID. It must not enqueue the input.
    tx.clear();
    rx.clear();
    restart(&mut phone, &pd)?;
    host.state.space.as_mut().unwrap().delivery.received.clear();
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    thread_live::transfer_test_frame(&b.id, &a.id);
    rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
    thread_live::transfer_test_frame(&a.id, &b.id);
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    assert_eq!(note, delivery::UNKNOWN);
    // A peer repeats its last receipt in ordinary activity packets. Only
    // surface the warning once until the user requests another check.
    note.clear();
    rx.tick(&mut host, &peers(&hid), &mut work, &mut note);
    thread_live::transfer_test_frame(&a.id, &b.id);
    tx.tick(&mut phone, &peers(&pid), &mut work, &mut note);
    assert!(note.is_empty(), "{note}");
    assert_eq!(host.state.queue.len(), 2);
    assert!(
        phone
            .state
            .space
            .as_ref()
            .unwrap()
            .delivery
            .outgoing
            .values()
            .any(|p| p.uncertain)
    );
    Ok(())
}

#[test]
fn live_controls_never_become_replayable_deliveries() {
    for action in [
        Action::Steer("revise".into()),
        Action::Stop,
        Action::Answer(4, serde_json::Value::Null),
        Action::Decide(9, true),
    ] {
        assert!(!delivery::tracked(&Input {
            action,
            chat: "chat".into(),
            run: "run".into(),
            id: "example".into()
        }));
    }
}
