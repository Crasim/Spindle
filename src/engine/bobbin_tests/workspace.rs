use super::*;
use crate::sync::{
    adapter::{SyncState, round},
    bobbin,
    space::{Space, tests::joined},
    transport::{Hub, Transport},
};

#[test]
fn own_notebook_edits_save_directly_survive_restart_and_stay_scoped() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let id = create(&mut e, "Inky")?;
    let other = create(&mut e, "Rook")?;
    let chat = send(&mut e, &id, "Make a note about the harbor")?;
    assert!(
        request(&e.state, &e.state.queue[0])?.1[0]
            .content
            .contains("write_note")
    );
    complete(
        &mut e,
        r#"{"name":"write_note","args":{"title":"Harbor","content":"Use blue sails"}}"#,
    )?;
    let pages = &e.state.bobbins.profiles[&id].desk.book.pages;
    assert_eq!(pages.len(), 1, "expected scoped note tool to execute");
    let key = pages.keys().next().unwrap().clone();
    let hash = pages[&key].hash();
    complete(&mut e,&json!({"name":"patch_note","args":{"path":key,"hash":hash,"find":"blue","replace":"amber"}}).to_string())?;
    assert!(e.state.requests.is_empty());
    assert!(!e.state.bobbins.runs[&chat].home_only);
    let stale = crate::tools::Call::PatchNote {
        library: Default::default(), path: key.clone(), hash,
        find: "amber".into(), replace: "stale".into(),
    };
    assert!(crate::bobbins::journal::tool(&mut e.state, chat, &stale).is_err());
    complete(&mut e, "I saved amber sails.")?;
    assert_eq!(e.state.bobbins.runs[&chat].status, Status::Done);
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    let page = &e.state.bobbins.profiles[&id].desk.book.pages[&key];
    assert_eq!(page.text, "Use amber sails");
    assert!(page.suggestion.is_none());
    let chat = send(&mut e, &other, "Which sails?")?;
    assert!(!prompt(&e, 0)?.contains("amber"));
    let read = crate::tools::Call::ReadNote {
        library: Default::default(),
        path: key,
        offset: 0,
    };
    assert!(crate::bobbins::journal::tool(&mut e.state, chat, &read).is_err());
    complete(&mut e, "I don't know.")?;
    send(&mut e, &id, "What was agreed?")?;
    assert!(prompt(&e, 0)?.contains("amber sails"));
    Ok(())
}

#[tokio::test]
async fn paired_bobbin_owner_keeps_execution_and_answers_exactly_once() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let mut phone = tests::fixture(tmp.path());
    let network = [(0, Transport::Memory(Hub::default()))];
    let mut home = Space::create("Studio", None)?;
    let mut client = joined(&mut home, "Phone");
    let peer = client.id.device.id.clone();
    e.state.space = Some(SyncState::new(home.id.clone()));
    phone.state.space = Some(SyncState::new(client.id.clone()));
    let id = create(&mut e, "Inky")?;
    let key = format!("{}/{}", home.id.device.id, id);
    let p = e.state.bobbins.profiles.get_mut(&id).unwrap();
    p.draft.instructions = "do not copy my instructions".into();
    let own = p.desk.book.insert("Decision", "Own page", None)?;
    let lent = p.desk
        .book
        .insert("Private", "Lent text", Some("test.md".into()))?;
    let mut host_round = async |e: &mut Engine| -> Result<()> {
        round(&mut e.state, &mut home, &network, false).await?;
        bobbin::deliver(e);
        Ok(())
    };
    let mut phone_round = async |e: &mut Engine| -> Result<()> {
        round(&mut e.state, &mut client, &network, false).await?;
        Ok(())
    };
    host_round(&mut e).await?;
    phone_round(&mut phone).await?;
    assert!(
        phone
            .state
            .space
            .as_ref()
            .unwrap()
            .bobbin
            .mirrors
            .is_empty()
    );
    action(&mut e, json!({"action":"share","id":id,"enabled":true}))?;
    action(
        &mut e,
        json!({"action":"interview","id":id,"text":"Track our decisions"}),
    )?;
    let chat = e.state.queue[0].origin.unwrap();
    complete(
        &mut e,
        r#"{"name":"ask_user","args":{"question":"Which project?","choices":[]}}"#,
    )?;
    host_round(&mut e).await?;
    phone_round(&mut phone).await?;
    let mailbox = &phone.state.space.as_ref().unwrap().bobbin;
    let m = &mailbox.mirrors[&key];
    assert_eq!(m.device, "Studio");
    assert!(m.needs_answer());
    assert!(m.card.tasks[0].title.contains("Track our decisions"));
    assert!(m.card.tasks[0].title.contains(&format!("#{chat}")));
    assert_eq!(
        m.pages,
        vec![("Decision".to_string(), "Own page".to_string())]
    );
    assert!(!serde_json::to_string(m)?.contains("do not copy"));
    assert!(phone.state.bobbins.profiles.is_empty() && phone.state.queue.is_empty());
    let run = m.card.tasks[0].run.clone();
    let question = m.card.tasks[0].question.as_ref().unwrap().0;
    let reply = json!({"action":"remote","key":key,"request":{"kind":"answer","run":run,"question":question,"value":"Wakeward","finish":true}});
    action(&mut phone, reply.clone())?;
    assert!(action(&mut phone, reply.clone()).is_err());
    phone_round(&mut phone).await?;
    host_round(&mut e).await?;
    assert!(
        e.state.queue.is_empty(),
        "a paired peer alone cannot execute"
    );
    host_round(&mut e).await?;
    phone_round(&mut phone).await?;
    let mailbox = &phone.state.space.as_ref().unwrap().bobbin;
    assert!(
        mailbox
            .status(&mailbox.mirrors[&key])
            .1
            .unwrap()
            .contains("Allow this device")
    );
    e.state
        .space
        .as_mut()
        .unwrap()
        .device_rules
        .entry(peer)
        .or_default()
        .host_conversations = true;
    action(&mut phone, reply)?;
    phone_round(&mut phone).await?;
    host_round(&mut e).await?;
    assert_eq!(e.state.queue.len(), 1);
    assert!(e.state.bobbins.runs[&chat].finish_interview);
    assert!(e.state.queue[0].text.contains("Wakeward"));
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    host_round(&mut e).await?;
    assert_eq!(e.state.queue.len(), 1);
    complete(&mut e, "Track Wakeward decisions.")?;
    assert_eq!(
        continuity::dialogue(&e.state, chat),
        [
            (true, "Track our decisions"),
            (false, "Which project?"),
            (true, "Wakeward")
        ]
    );
    host_round(&mut e).await?;
    phone_round(&mut phone).await?;
    let m = &phone.state.space.as_ref().unwrap().bobbin.mirrors[&key];
    assert!(!m.needs_answer());
    let local = crate::sync::thread_live::start_chat(&phone.state, &m.card.tasks[0].chat).unwrap();
    assert_eq!(bobbin::owner(&phone.state, local).unwrap().0, key);
    assert!(
        continuity::exchange(&phone.state, local)
            .unwrap()
            .1
            .contains("Wakeward")
    );
    action(
        &mut phone,
        json!({"action":"remote","key":key,"request":{"kind":"message","text":"What changed?"}}),
    )?;
    phone_round(&mut phone).await?;
    host_round(&mut e).await?;
    host_round(&mut e).await?;
    assert_eq!(e.state.queue.len(), 1);
    assert_eq!(e.state.queue[0].text, "What changed?");
    assert!(phone.state.queue.is_empty());
    let review = e.state.queue[0].origin.unwrap();
    let hidden = |e: &Engine| !e.state.space.as_ref().unwrap().chats.contains_key(&review);
    assert!(hidden(&e), "don't publish before the model chooses its tools");
    assert!(!prompt(&e, 0)?.contains("Lent text"));
    let hash = e.state.bobbins.profiles[&id].desk.book.pages[&lent].hash();
    complete(&mut e, &json!({"name":"read_note","args":{"path":lent}}).to_string())?;
    assert!(e.state.bobbins.runs[&review].home_only);
    host_round(&mut e).await?;
    assert!(hidden(&e));
    complete(&mut e,&json!({"name":"patch_note","args":{"path":lent,"hash":hash,"find":"Lent","replace":"Revised"}}).to_string())?;
    complete(&mut e, "Lent text becomes Revised text.")?;
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    assert!(e.state.bobbins.profiles[&id].desk.book.pages[&lent].suggestion.is_some());
    host_round(&mut e).await?;
    phone_round(&mut phone).await?;
    assert!(hidden(&e));
    let task = &phone.state.space.as_ref().unwrap().bobbin.mirrors[&key].card.tasks[0];
    assert!(task.home_only && task.status == Status::Done && task.question.is_none());
    assert!(crate::sync::thread_live::start_chat(&phone.state, &task.chat).is_none());
    let copy = serde_json::to_string(&phone.state)?;
    assert!(!copy.contains("Lent text") && !copy.contains("Revised text"));
    let direct = send(&mut e, &id, "Continue")?;
    assert!(!prompt(&e, 0)?.contains("Revised text"));
    let hash = e.state.bobbins.profiles[&id].desk.book.pages[&own].hash();
    complete(&mut e,&json!({"name":"patch_note","args":{"path":own,"hash":hash,"find":"Own","replace":"Updated"}}).to_string())?;
    assert!(e.state.requests.is_empty());
    complete(&mut e, "Updated my notebook.")?;
    host_round(&mut e).await?;
    phone_round(&mut phone).await?;
    let mirror = &phone.state.space.as_ref().unwrap().bobbin.mirrors[&key];
    assert_eq!(mirror.pages, [("Decision".into(), "Updated page".into())]);
    assert!(!mirror.card.tasks[0].home_only);
    assert!(!e.state.bobbins.runs[&direct].home_only);
    assert!(e.state.bobbins.profiles[&id].desk.book.pages[&own].suggestion.is_none());
    phone.state.space.as_mut().unwrap().switches.conversations = false;
    phone_round(&mut phone).await?;
    assert!(
        phone
            .state
            .space
            .as_ref()
            .unwrap()
            .bobbin
            .mirrors
            .is_empty()
    );
    phone.state.space.as_mut().unwrap().switches.conversations = true;
    phone_round(&mut phone).await?;
    assert!(
        phone
            .state
            .space
            .as_ref()
            .unwrap()
            .bobbin
            .mirrors
            .contains_key(&key)
    );
    action(&mut e, json!({"action":"share","id":id,"enabled":false}))?;
    host_round(&mut e).await?;
    phone_round(&mut phone).await?;
    assert!(
        phone
            .state
            .space
            .as_ref()
            .unwrap()
            .bobbin
            .mirrors
            .is_empty()
    );
    Ok(())
}

#[test]
fn project_chat_lookup_requires_bobbin_opt_in_and_a_trusted_model() -> Result<()> {
    for (granted,level,allowed) in [(false,"full",false),(true,"medium",false),(true,"high",true)] {
        let tmp = tempfile::tempdir()?;
        let mut e = tests::fixture(tmp.path());
        let root = tmp.path().join("Harbor");
        std::fs::create_dir(&root)?;
        let project = crate::projects::create(&root, "Harbor")?;
        e.state.thread.project = Some(project.path.clone());
        e.state.thread.title = "Harbor lighting".into();
        e.state.history.push(Message::new("assistant", "Harbor lantern CYAN"));
        e.state.tuning.entry("one".into()).or_default().trust_level = Some(level.into());
        let draft = Draft { name:"Inky".into(), purpose:"Collect decisions".into(),model:"one".into(),
            project:Some(project.path),read_project:true,read_project_chats:granted,..Default::default() };
        action(&mut e, json!({"action":"save","draft":draft}))?;
        let id=e.state.bobbins.profiles.keys().next().unwrap().clone();
        let chat=send(&mut e,&id,"Look up the harbor lantern")?;
        assert!(!prompt(&e,0)?.contains("CYAN"));
        assert_eq!(request(&e.state,&e.state.queue[0])?.1[0].content.contains("\"name\":\"project_chats\""),allowed);
        complete(&mut e,r#"{"name":"project_chats","args":{"query":"lantern"}}"#)?;
        assert_eq!(prompt(&e,0)?.contains("CYAN"),allowed);
        assert_eq!(e.state.bobbins.runs[&chat].home_only,allowed);
        assert!(e.state.requests.is_empty());
        e.state.bobbins.profiles.get_mut(&id).unwrap().draft.read_project_chats=false;
        assert!(!prompt(&e,0)?.contains("CYAN"));
    }
    Ok(())
}

#[test]
fn pending_legacy_proposal_does_not_block_or_revert_a_new_direct_edit() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let id = create(&mut e, "Inky")?;
    let book = &mut e.state.bobbins.profiles.get_mut(&id).unwrap().desk.book;
    let page = book.insert("Harbor", "Blue\nBoat", None)?;
    book.pages.get_mut(&page).unwrap().suggestion = Some(serde_json::from_value(
        json!({"id":"legacy","chat":0,"text":"Green\nBoat"}),
    )?);
    send(&mut e, &id, "Update the boat type")?;
    complete(&mut e, &json!({"name":"patch_note","args":{
        "path":page,"hash":crate::tools::hash(b"Blue\nBoat"),"find":"Boat","replace":"Raft"
    }}).to_string())?;
    complete(&mut e, "Updated.")?;
    assert!(e.state.requests.is_empty());
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    let current = &e.state.bobbins.profiles[&id].desk.book.pages[&page];
    assert_eq!(current.text, "Blue\nRaft");
    assert_eq!(current.suggestion.as_ref().unwrap().id, "legacy");
    action(&mut e, json!({"action":"journal","id":id,"edit":{
        "operation":"merge","page":page,"proposal":"legacy","selected":[0],
        "saved_hash":crate::tools::hash(b"Blue\nRaft")
    }}))?;
    let current = &e.state.bobbins.profiles[&id].desk.book.pages[&page];
    assert_eq!(current.text, "Green\nRaft");
    assert!(current.suggestion.is_none());
    Ok(())
}

#[test]
fn owner_suggestions_can_be_refined_without_spilling_into_synced_pages() -> Result<()> {
    use crate::{bobbins::journal::tool, tools::Call};
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let id = create(&mut e, "Inky")?;
    let book = &mut e.state.bobbins.profiles.get_mut(&id).unwrap().desk.book;
    let own = book.insert("My page", "Notes", None)?;
    let lent = book.insert("Owner page", "Blue\nBoat", Some("Owner.md".into()))?;
    let chat = send(&mut e, &id, "Review both lines")?;
    let read = |path: &String| Call::ReadNote {
        path: path.clone(), library: Default::default(), offset: 0,
    };
    let patch = |path: &String, before: &str, find: &str, next: &str| Call::PatchNote {
        library: Default::default(), path: path.clone(), hash: crate::tools::hash(before.as_bytes()),
        find: find.into(), replace: next.into(),
    };
    assert!(tool(&mut e.state, chat, &read(&own))?.contains("direct"));
    assert!(tool(&mut e.state, chat, &read(&lent))?.contains("suggest"));
    tool(&mut e.state, chat, &patch(&lent,"Blue\nBoat","Blue","Green"))?;
    let first = e.state.bobbins.profiles[&id].desk.book.pages[&lent].suggestion.as_ref().unwrap().id.clone();
    let staged: Value = serde_json::from_str(&tool(&mut e.state, chat, &read(&lent))?)?;
    assert_eq!(staged["content"], "Green\nBoat");
    assert!(tool(&mut e.state, chat, &patch(&lent,"Blue\nBoat","Boat","Raft")).is_err());
    tool(&mut e.state, chat, &patch(&lent,"Green\nBoat","Boat","Raft"))?;
    assert!(tool(&mut e.state, chat, &patch(&own,"Notes","Notes","Green\nRaft")).is_err());
    let book = &e.state.bobbins.profiles[&id].desk.book;
    assert_eq!(book.pages[&own].text, "Notes");
    assert_eq!(book.pages[&lent].text, "Blue\nBoat");
    let pending = book.pages[&lent].suggestion.as_ref().unwrap();
    assert_eq!(pending.text, "Green\nRaft");
    assert_ne!(pending.id, first);
    assert!(e.state.requests.is_empty());
    Ok(())
}

#[test]
fn interviews_use_the_first_goal_and_preserve_renames_on_upgrade() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let id = create(&mut e, "Inky")?;
    action(&mut e, json!({"action":"interview","id":id,"text":crate::bobbins::INTERVIEW_START}))?;
    let chat = e.state.queue[0].origin.unwrap();
    complete(&mut e, r#"{"name":"ask_user","args":{"question":"Goal?","choices":[]}}"#)?;
    let q = e.state.thread_data(chat).unwrap().0.questions[0].id;
    action(&mut e, json!({"action":"answer","id":id,"chat":chat,"question":q,"value":"Plan\nWakeward 🚢","finish":true}))?;
    assert!(e.state.bobbins.runs[&chat].title.contains("Plan Wakeward 🚢"));
    complete(&mut e, "Plan Wakeward")?;
    e.state.bobbins.runs.get_mut(&chat).unwrap().title = "Getting to know your work".into();
    let thread = e.state.thread_mut(chat)?;
    thread.title_edited = true;
    thread.title = "My own title".into();
    crate::bobbins::recover(&mut e.state);
    assert!(e.state.bobbins.runs[&chat].title.contains("Plan Wakeward 🚢"));
    assert_eq!(e.state.thread_data(chat).unwrap().0.title, "My own title");
    Ok(())
}
