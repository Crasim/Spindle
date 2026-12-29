//! Count framed TCP payload in both directions, including handshake and inventory.
use super::*;
use crate::sync::{
    adapter, chat,
    space::{Space, tests::joined},
    transport::{self, Progress, Transport},
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static PORT: AtomicUsize = AtomicUsize::new(0);
static UP: AtomicUsize = AtomicUsize::new(0);
static DOWN: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);

pub(super) fn count(socket: &TcpStream, len: usize) {
    let port = PORT.load(Relaxed);
    if port == 0 {
        return;
    }
    if socket.local_addr().is_ok_and(|x| x.port() as usize == port) {
        DOWN.fetch_add(len, Relaxed);
    } else if socket.peer_addr().is_ok_and(|x| x.port() as usize == port) {
        UP.fetch_add(len, Relaxed);
        CALLS.fetch_add(1, Relaxed);
    }
}

#[tokio::test]
#[ignore = "manual direct TCP benchmark, run alone"]
async fn measure_conversation_chatter() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut desktop = Space::create("Desktop", Some(dir.path().into()))?;
    let mut phone = joined(&mut desktop, "Phone");
    let (addr, task) = loopback(
        &desktop.id,
        dir.path(),
        desktop.members().into_iter().map(|m| m.id).collect(),
    )
    .await?;
    PORT.store(
        addr.parse::<std::net::SocketAddr>()?.port() as usize,
        Relaxed,
    );
    let mut progress = Progress::default();
    const SMALL: usize = 1000;
    const LONG: usize = 3;
    let mut tails: BTreeMap<String, String> = BTreeMap::new();
    for (label, count) in [
        ("initial", SMALL + LONG),
        ("idle", 0),
        ("one_long", 1),
        ("all_short", SMALL),
        ("idle_again", 0),
        ("one_short", 1),
        ("focused_idle", 0),
        ("switch_during_burst", SMALL),
    ] {
        for i in 0..count {
            let index = if label == "one_long" { SMALL } else { i };
            let gid = format!("conversation-{index}");
            let first = label == "initial";
            let rows = if !first {
                1
            } else if index < SMALL {
                4
            } else {
                10_000
            };
            let mut turns = chat::chain(&(0..rows).map(|j| (
                if j % 2 == 0 { "user" } else { "assistant" }.into(),
                format!("Chat {index} / {label} / {j}: inspected the project files and captured the result. {}", (index*71+j*17)%933),
                vec![], Value::Null)).collect::<Vec<_>>());
            if !first {
                let t = &mut turns[0];
                t.p = tails[&gid].clone();
                t.h = chat::turn_hash(&t.p, &t.role, &t.content, &[]);
            }
            tails.insert(gid.clone(), turns.last().unwrap().h.clone());
            let meta = if first {
                json!({"title":gid})
            } else {
                json!({})
            };
            adapter::publish_chat_updates(
                &mut desktop,
                &gid,
                meta,
                vec![],
                turns.into_iter(),
                first,
                true,
            )?;
        }
        desktop.save()?;
        UP.store(0, Relaxed);
        DOWN.store(0, Relaxed);
        CALLS.store(0, Relaxed);
        let mut rounds = 0;
        let mut received = 0;
        let start = std::time::Instant::now();
        loop {
            let peer = Transport::Peer(Client::new(
                Me {
                    identity: phone.id.clone(),
                    members: vec![desktop.id.device.id.clone()],
                    port: 0,
                },
                &addr,
                Some(&desktop.id.device.id),
            ));
            let focus = match (label, rounds) {
                ("switch_during_burst", 0) | ("one_short" | "focused_idle", _) => {
                    Some("conversation-0")
                }
                ("switch_during_burst", _) => Some("conversation-999"),
                _ => None,
            };
            let o = transport::sync_selected(&mut phone, &peer, &mut progress, focus).await?;
            received += o.received;
            rounds += 1;
            if label == "switch_during_burst" && rounds <= 2 {
                // The second round's conditional inventory now matches every
                // bucket, including the 600 IDs that still need to be fetched.
                let end = phone.item(crate::sync::core::Kind::Chat, "conversation-999");
                let caught_up = end.len()
                    == desktop
                        .item(crate::sync::core::Kind::Chat, "conversation-999")
                        .len();
                assert_eq!(caught_up, rounds == 2);
                assert!(o.more);
            }
            assert!(rounds <= 10);
            if !o.more {
                break;
            }
        }
        println!(
            "wire {label} rounds={rounds} calls={} up={} down={} received={received} ms={:.1}",
            CALLS.load(Relaxed) - 2 * rounds,
            UP.load(Relaxed),
            DOWN.load(Relaxed),
            start.elapsed().as_secs_f64() * 1000.
        );
        assert_eq!(phone.store.records.len(), desktop.store.records.len());
        assert!(phone.store.waiting.is_empty());
        if count == 0 {
            assert_eq!(received, 0);
            assert_eq!(CALLS.load(Relaxed) - 2 * rounds, 1);
            assert!(UP.load(Relaxed) + DOWN.load(Relaxed) < 3000);
        }
        if label == "one_long" || label == "one_short" {
            assert_eq!(received, 1);
            assert_eq!(CALLS.load(Relaxed) - 2 * rounds, 2);
        }
        if label == "all_short" || label == "switch_during_burst" {
            assert_eq!(received, SMALL);
            assert_eq!(CALLS.load(Relaxed) - 2 * rounds, 13);
        }
    }
    PORT.store(0, Relaxed);
    task.abort();
    for (id, tip) in tails {
        let transcript = chat::collect(&phone.item(crate::sync::core::Kind::Chat, &id));
        assert!(!transcript.has_gaps());
        assert_eq!(
            chat::view_transcript(
                &transcript,
                &desktop.id.device.id,
                None,
                &Default::default()
            )
            .main
            .last()
            .unwrap()
            .turn
            .h,
            tip
        );
    }
    Ok(())
}
