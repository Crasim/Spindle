use super::*;
use crate::sync::{
    adapter::{SyncState, round},
    bobbin,
    space::{Space, tests::joined},
    transport::{Hub, Transport},
};

#[test]
fn notebook_actions_are_scoped_proposals_survive_restart_and_require_review() -> Result<()> {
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
    complete(&mut e, "I proposed amber sails.")?;
    assert_eq!(e.state.bobbins.runs[&chat].status, Status::Done);
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    let page = &e.state.bobbins.profiles[&id].desk.book.pages[&key];
    assert_eq!(page.text, "Use blue sails");
    let token = page.suggestion.as_ref().unwrap().id.clone();
    let review = |proposal: &str| json!({"action":"journal","id":id,"edit":{"operation":"decide","page":key,"proposal":proposal,"accept":true}});
    assert!(action(&mut e, review("outdated")).is_err());
    action(&mut e, review(&token))?;
    assert!(action(&mut e, review(&token)).is_err());
    assert_eq!(
        e.state.bobbins.profiles[&id].desk.book.pages[&key].text,
        "Use amber sails"
    );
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
    p.desk.book.insert("Decision", "Own page", None)?;
    p.desk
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
