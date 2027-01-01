use super::*;
use crate::sync::{
    core::Kind,
    space::tests::joined,
    transport::{self, Hub},
};

fn line(count: usize) -> Vec<Turn> {
    chat::chain(
        &(0..count)
            .map(|i| {
                (
                    "assistant".to_owned(),
                    format!("reply {i}"),
                    vec![],
                    Value::Null,
                )
            })
            .collect::<Vec<_>>(),
    )
}

fn open(space: &Space, gid: &str) -> Result<State> {
    let mut state = State {
        space: Some(SyncState::new(space.id.clone())),
        ..Default::default()
    };
    import(&mut state, space)?;
    let id = *state
        .space
        .as_ref()
        .unwrap()
        .chats
        .iter()
        .find(|(_, g)| *g == gid)
        .unwrap()
        .0;
    state.switch_chat(Some(id))?;
    Ok(state)
}

#[test]
fn synced_read_status_does_not_rebuild_or_hold_up_a_long_conversation() -> Result<()> {
    let mut space = Space::create("desktop", None)?;
    let rows = line(1000);
    space.put_chat("chat", json!({"title":"Chat","turns":rows}), vec![], true)?;
    let mut state = open(&space, "chat")?;
    import(&mut state, &space)?;
    let history = state.history.clone();
    let metadata = space.value(Kind::Chat, "chat");
    let mut link = Link {
        place: Place::Folder {
            path: PathBuf::from("test"),
        },
        progress: Progress::default(),
    };
    link.progress
        .pushed
        .extend(space.store.records.keys().cloned());
    let sync = state.space.as_mut().unwrap();
    sync.links.push(link);
    sync.status.checked.insert(0, "Test".into());
    // All messages have been sent. An unsent receipt must not block a reply.
    let mark = rows.last().unwrap().h.clone();
    space.put_chat(
        "chat",
        json!({"project":null, "read_through":mark}),
        vec!["read_through".into()],
        false,
    )?;
    assert_eq!(space.value(Kind::Chat, "chat"), metadata);
    state.unread.insert(state.chat_id);
    import(&mut state, &space)?;
    assert!(!state.unread.contains(&state.chat_id));
    assert!(state.history.shares_storage(&history));
    assert!(append::unchanged(
        state.space.as_ref().unwrap(),
        &state,
        "chat",
        state.chat_id
    ));
    confirm_open(&mut state, &space);
    assert!(
        state
            .space
            .as_ref()
            .unwrap()
            .confirmed_contact(&state, state.chat_id, crate::automation::now())
            .is_some()
    );
    Ok(())
}

#[test]
fn verified_tail_skips_tree_rebuild_and_invalidates_contact_on_local_edit() -> Result<()> {
    let mut space = Space::create("desktop", None)?;
    let rows = line(1001);
    space.put_chat(
        "chat",
        json!({"title":"Chat","turns":&rows[..1000]}),
        vec![],
        true,
    )?;
    let mut state = open(&space, "chat")?;
    import(&mut state, &space)?;
    assert!(state.space.as_ref().unwrap().linear.is_some());
    let prefix = state.history.clone();
    space.put_chat(
        "chat",
        json!({"turns":[rows[1000]]}),
        vec!["turns".into()],
        true,
    )?;
    import(&mut state, &space)?;
    let s = state.space.as_mut().unwrap();
    assert_eq!(
        s.seen["chatview:chat"],
        format!("appended-{}", rows[1000].h)
    );
    assert_eq!(
        &prefix[0] as *const Message,
        &state.history[0] as *const Message
    );
    assert_eq!(state.history.len(), 1001);
    let mut link = Link {
        place: Place::Folder {
            path: PathBuf::from("test"),
        },
        progress: Progress::default(),
    };
    link.progress
        .pushed
        .extend(space.store.records.keys().cloned());
    s.links.push(link);
    s.status.checked.insert(0, "Test".into());
    s.status.waiting.push("Unrelated phone".into());
    confirm_open(&mut state, &space);
    let confirmed = |s: &State| {
        s.space
            .as_ref()
            .unwrap()
            .confirmed_contact(s, s.chat_id, crate::automation::now())
            .is_some()
    };
    assert!(confirmed(&state));
    state.history.push(Message::new("user", "Newer"));
    assert!(!confirmed(&state));
    Ok(())
}

#[test]
fn synced_append_preserves_pages_and_local_notes() -> Result<()> {
    let mut space = Space::create("phone", None)?;
    let turns = line(196);
    space.put_chat(
        "chat",
        json!({"title":"Large","turns":&turns[..195]}),
        vec![],
        false,
    )?;
    let mut state = open(&space, "chat")?;
    state.thread.turns.entry(0).or_default().request_at = Some(123);
    let original = state.history.clone();
    let first = &original[0] as *const Message;
    space.put_chat(
        "chat",
        json!({"turns":&turns[195..]}),
        vec!["turns".into()],
        false,
    )?;
    import(&mut state, &space)?;
    assert_eq!(state.history.len(), 196);
    assert_eq!(&state.history[0] as *const Message, first);
    assert_eq!(state.thread.turns.get(&0).unwrap().request_at, Some(123));
    assert_eq!(state.history[195].content, "reply 195");
    Ok(())
}

#[test]
fn alternate_gap_does_not_hide_verified_extension_or_replace_selected_branch() -> Result<()> {
    let mut space = Space::create("desktop", None)?;
    let turns = line(3);
    space.put_chat(
        "chat",
        json!({"title":"Story","turns":&turns[..2]}),
        vec![],
        false,
    )?;
    let mut state = open(&space, "chat")?;
    let alt = chat::chain(&[
        ("assistant".into(), "reply 0".into(), vec![], Value::Null),
        (
            "assistant".into(),
            "alternative".into(),
            vec![],
            Value::Null,
        ),
        ("assistant".into(), "later".into(), vec![], Value::Null),
    ]);
    space.put_chat(
        "chat",
        json!({"turns":[turns[2],alt[2]],"main":turns[2].h}),
        vec![],
        false,
    )?;
    import(&mut state, &space)?;
    assert_eq!(state.history.last().unwrap().content, "reply 2");
    assert!(
        state
            .space
            .as_ref()
            .unwrap()
            .seen
            .contains_key("chat-partial:chat")
    );
    state
        .space
        .as_mut()
        .unwrap()
        .selected_versions
        .insert("chat".into(), alt[2].h.clone());
    import(&mut state, &space)?;
    assert!(state.space.as_ref().unwrap().history_gap(state.chat_id));
    assert_eq!(state.history.last().unwrap().content, "reply 2");
    space.put_chat(
        "chat",
        json!({"turns":[alt[1]]}),
        vec!["turns".into()],
        false,
    )?;
    import(&mut state, &space)?;
    assert!(!state.space.as_ref().unwrap().history_gap(state.chat_id));
    assert_eq!(state.history.last().unwrap().content, "later");
    Ok(())
}

#[test]
fn sidebar_header_hydrates_in_place_without_publishing_empty_history() -> Result<()> {
    let mut space = Space::create("laptop", None)?;
    let turns = line(6);
    space.put_chat(
        "chat",
        json!({"title":"Long chat","pinned":true,"initial_tip":turns[5].h}),
        vec![],
        true,
    )?;
    let mut state = open(&space, "chat")?;
    let id = state.chat_id;
    assert_eq!(state.thread.title, "Long chat");
    assert!(state.thread.pinned && state.history.is_empty());
    assert!(state.space.as_ref().unwrap().history_gap(id));
    export(&mut state, &mut space)?;
    assert_eq!(space.item(Kind::Chat, "chat").len(), 1);
    space.put_chat("chat", json!({"turns":turns}), vec!["turns".into()], true)?;
    import(&mut state, &space)?;
    assert_eq!(state.chat_id, id);
    assert!(state.thread.pinned);
    assert_eq!(state.history.len(), 6);
    assert_eq!(state.space.unwrap().chats.len(), 1);
    Ok(())
}

#[tokio::test]
async fn active_chat_overtakes_older_backlog_within_normal_page_budget() -> Result<()> {
    let mut desktop = Space::create("desktop", None)?;
    let mut phone = joined(&mut desktop, "phone");
    for i in 0..450 {
        desktop.put_chat(
            &format!("chat-{i}"),
            json!({"title":format!("Title {i}"),"turns":line(1)}),
            vec![],
            true,
        )?;
    }
    let t = Transport::Memory(Hub::default());
    let mut writer = Progress::default();
    let mut reader = Progress::default();
    assert!(
        transport::sync_selected(&mut desktop, &t, &mut writer, Some("chat-449"))
            .await?
            .more
    );
    transport::sync(&mut phone, &t, &mut reader).await?;
    assert!(phone.value(Kind::Chat, "chat-449").is_some());
    assert!(phone.value(Kind::Chat, "chat-0").is_some());
    transport::sync_selected(&mut desktop, &t, &mut writer, Some("chat-449")).await?;
    transport::sync(&mut phone, &t, &mut reader).await?;
    assert_eq!(phone.items(Kind::Chat).len(), 450);
    Ok(())
}
