use super::*;
use crate::sync::thread_live::{self, Action, Channel, Input, Watching, Work};
use crate::sync::thread_live::delivery;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Live {
    channel: Channel,
    space: String,
    leases: BTreeMap<u64, (u64, String)>,
    return_to: std::collections::BTreeSet<(u64, String)>,
    pub watching: BTreeMap<u64, Watching>,
    forms: BTreeMap<String, u64>,
    pub delivered: Vec<(u64, bool, String)>,
}

fn limited(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.into();
    }
    format!("…{}", &text[text.ceil_char_boundary(text.len() - bytes)..])
}

const APPROVAL_BYTES: usize = 8192;

impl Live {
    pub fn wake(&mut self) {
        self.channel.wake();
    }
    pub fn dismiss_delivery(&mut self,state:&mut State,id:&str)->Result<()> {
        let chat=state.chat_id;
        let s=state.space.as_mut().context("No shared conversation")?;
        let p=s.delivery.outgoing.get(id).context("Already resolved")?;
        ensure!(p.input.chat==thread_live::gid(s,chat) && p.needs_attention(),
            "The message changed");
        s.delivery.outgoing.remove(id);
        self.channel.abandon(id);
        if let Some(form)=self.forms.remove(id) {
            self.delivered.push((form,false,delivery::UNKNOWN.into()));
        }
        Ok(())
    }
    pub fn continue_here(&mut self, chat: u64, host: &str, run: &str) -> Result<String> {
        let w = self
            .watching
            .get(&chat)
            .context("The remote task has changed")?;
        ensure!(
            w.host == host && w.work.run == run,
            "The remote task has changed"
        );
        self.channel.dismiss(w)?;
        self.watching.remove(&chat);
        Ok("Ready for new work on this device".into())
    }
    pub fn interval(&self) -> std::time::Duration {
        if self.channel.transferring() {
            std::time::Duration::from_millis(250)
        } else {
            thread_live::INTERVAL
        }
    }
    pub fn clear(&mut self) {
        if !self.space.is_empty() {
            for form in std::mem::take(&mut self.forms).into_values() {
                self.delivered.push((form, false, "Sharing stopped. Check the conversation before resending.".into()));
            }
            self.channel.reset();
            self.leases.clear();
            self.return_to.clear();
            self.watching.clear();
            self.space.clear();
        }
    }
    pub fn send(
        &mut self,
        chat: u64,
        host: String,
        run: String,
        action: Action,
        form: Option<u64>,
    ) -> Result<String> {
        let view = self
            .watching
            .get(&chat)
            .context("The running device is no longer available. Your draft was kept.")?;
        ensure!(
            view.host == host && view.work.run == run,
            "The running task changed. Your draft was kept."
        );
        let id = self.channel.submit(view, action)?;
        if let Some(form) = form {
            self.forms.insert(id, form);
        }
        Ok(format!("Sending to {}…", view.name))
    }

    pub fn start(&mut self, state: &mut State, chat: u64, host: &str, name: &str, action: Action, form: Option<u64>) -> Result<String> {
        ensure!(state.chat_host(chat) == Some(host), "The chat destination changed. Your draft was kept.");
        ensure!(thread_live::permitted(state, host, chat), "Enable background conversation sync with {name} first");
        ensure!(!self.watching.contains_key(&chat), "This chat is already running. Send your message to that run.");
        ensure!(matches!(action, Action::Queue(_) | Action::Attach { .. }), "Send a message to start a remote conversation");
        let sync = state.space.as_ref().unwrap();
        if self.space != sync.identity.keys.space {
            self.clear();
            self.space.clone_from(&sync.identity.keys.space);
        }
        self.channel.enter(&self.space);
        let id = self.channel.submit_to(host, &thread_live::gid(sync, chat), &thread_live::start_key(state, chat)?, action)?;
        if let Some(form) = form { self.forms.insert(id, form); }
        crate::sync::live::run_transition(state, host, chat);
        Ok(format!("Sending conversation to {name}…"))
    }
    fn snapshot(&mut self, e: &Engine, active: &BTreeMap<u64, RunningReply>) -> Vec<(u64, Work)> {
        let Some(sync) = &e.state.space else {
            return vec![];
        };
        let mut local = BTreeMap::new();
        for t in &e.state.queue {
            if t.hold_reason.is_none() && t.retry_at.is_none() && !e.state.held {
                let chat = t.origin.unwrap_or(e.state.chat_id);
                local.entry(chat).or_insert((
                    t.id,
                    t.model.as_str(),
                    "Queued".to_string(),
                    if t.tool_result { "" } else { &t.text },
                ));
            }
        }
        for (&chat, r) in active {
            if let Some(t) = e.state.queue.iter().find(|t| t.id == r.task) {
                local.insert(
                    chat,
                    (
                        t.id,
                        t.actual.as_deref().unwrap_or(&t.model),
                        if r.preparing {
                            "Preparing"
                        } else {
                            "Responding"
                        }
                        .into(),
                        if t.tool_result { "" } else { &t.text },
                    ),
                );
            }
        }
        for p in &e.state.requests {
            let entry = local
                .entry(p.chat)
                .or_insert((p.id, &p.model, String::new(), ""));
            entry.2 = if !p.approved {
                format!("Waiting for approval · {}", p.call.call.summary())
            } else {
                p.call.call.summary()
            };
        }
        if let Some(chat) = e.jobs.owner()
            && let Some(job) = &e.jobs.running
        {
            let entry = local.entry(chat).or_insert((
                e.jobs.tool_action.map_or(0, |(_, id)| id),
                e.state.thread_model(chat),
                String::new(),
                "",
            ));
            entry.2 = job.clone();
        }
        for (&chat, search) in &e.jobs.searches {
            local.insert(chat, (search.pending.id, &search.pending.model, search.summary(), ""));
        }
        for (id, t) in e
            .state
            .chats
            .iter()
            .map(|(id, c)| (*id, &c.thread))
            .chain([(e.state.chat_id, &e.state.thread)])
        {
            if let Some(q) = t.questions.first() {
                local
                    .entry(id)
                    .or_insert((q.id, &q.model, "Waiting for your answer".into(), ""));
            }
        }
        self.leases.retain(|chat, _| local.contains_key(chat));
        let mut work = vec![];
        for (chat, (task, model, status, prompt)) in local {
            let Some((thread, _)) = e.state.thread_data(chat) else {
                continue;
            };
            if !sync.project_conversations(thread.project.as_deref()) {
                continue;
            }
            let lease = self.leases.entry(chat).or_default();
            if lease.1.is_empty() || lease.0 != task {
                let Ok(random) = crate::vault::random::<16>() else {
                    continue;
                };
                *lease = (task, crate::sync::core::hex(&random));
            }
            let preview = active
                .get(&chat)
                .map(|r| r.preview.borrow())
                .filter(|p| p.owner == Some((chat, task)));
            let preview = preview
                .as_ref()
                .map(|p| crate::tools::streaming_view(&p.text))
                .unwrap_or_default();
            let permission = e
                .state
                .requests
                .iter()
                .find(|p| p.chat == chat && !p.approved)
                .map(|p| {
                    let mut details = format!("{}\n{}", p.call.call.summary(), p.preview);
                    let complete = details.len() <= APPROVAL_BYTES;
                    if !complete {
                        details.truncate(details.floor_char_boundary(APPROVAL_BYTES));
                        details.push_str("\n… Open the full request on the running device.");
                    }
                    ((p.id, details), complete)
                });
            work.push((
                chat,
                Work {
                    chat: thread_live::gid(sync, chat),
                    run: lease.1.clone(),
                    anchor: thread_live::anchor(&e.state, chat),
                    model: model.into(),
                    status: limited(&status, 500),
                    prompt: limited(prompt, 2000),
                    preview: limited(&preview, 12_000),
                    steered: e
                        .state
                        .queue
                        .iter()
                        .find(|t| t.id == task)
                        .into_iter()
                        .flat_map(|t| &t.steering)
                        .chain(&thread.pending_steering)
                        .map(|text| limited(text, 2000))
                        .collect(),
                    queued: e
                        .state
                        .queue
                        .iter()
                        .filter(|t| {
                            t.id != task
                                && t.origin.unwrap_or(e.state.chat_id) == chat
                                && !t.tool_result
                                && !t.subagent
                        })
                        .take(8)
                        .map(|t| limited(&t.text, 2000))
                        .collect(),
                    questions: thread.questions.clone(),
                    can_decide: permission.as_ref().is_some_and(|(_, complete)| *complete),
                    permission: permission.map(|(prompt, _)| prompt),
                },
            ));
        }
        work
    }

    pub fn tick(
        &mut self,
        e: &mut Engine,
        members: &[(String, String, bool, bool)],
        active: &mut BTreeMap<u64, RunningReply>,
        notice: &mut String,
    ) -> Vec<(u64, u64)> {
        let mut revised = vec![];
        let Some(sync) = &e.state.space else {
            return revised;
        };
        if self.space != sync.identity.keys.space {
            self.clear();
            self.space = sync.identity.keys.space.clone();
        }
        let now=crate::sync::core::Hlc::now_ms();
        let ledger=&mut e.state.space.as_mut().unwrap().delivery;
        if !ledger.received.is_empty() || !ledger.outgoing.is_empty() {
            ledger.prune(now,&e.state.queue.iter().map(|t|t.id).collect());
        }
        let work = self.snapshot(e, active);
        let (incoming, messages) = self.channel.drain(&e.state, members, &work);
        for (id, ok, message) in messages {
            let ledger=&mut e.state.space.as_mut().unwrap().delivery;
            if !ok && (message==delivery::TIMEOUT || message==delivery::UNKNOWN) {
                if let Some(p)=ledger.outgoing.get_mut(&id) && p.exposed {
                    p.uncertain=true;
                }
            } else if let Some(sent) = ledger.outgoing.remove(&id)
                && ok && let Some(chat) = thread_live::start_chat(&e.state, &sent.input.chat)
            {
                // A short reply can finish between two live preview frames.
                crate::sync::live::run_transition(&mut e.state, &sent.host, chat);
            }
            if let Some(form) = self.forms.remove(&id) {
                self.delivered.push((form, ok, message.clone()));
            }
            *notice = message;
        }
        let mut started = false;
        for (from, input) in incoming {
            let tracked=delivery::tracked(&input);
            let receipt_key=format!("{from}/{}",input.id);
            if tracked {
                if input.id.len()!=32 || !input.id.bytes().all(|c|c.is_ascii_hexdigit()) {continue;}
                if let Some(r)=e.state.space.as_ref().unwrap().delivery.received.get(&receipt_key) {
                    let same=r.fingerprint==delivery::fingerprint(&input);
                    let ok=same && r.job.is_some();
                    let msg=if !same {"The delivery ID belongs to a different request"}
                        else if ok {"Request already accepted on the original device"}
                        else {"The original device declined this request"};
                    self.channel.acknowledge(from,input.id,ok,msg.into());
                    continue;
                }
            }
            let rollback=(tracked && e.store.is_some()).then(||e.state.clone());
            let result = if input.run.starts_with("start/") {
                let receipt = format!("{from}/{}", input.id);
                if input.id.len() != 32 || !input.id.bytes().all(|c| c.is_ascii_hexdigit()) {
                    Err(anyhow::anyhow!("Invalid conversation delivery identifier"))
                } else if !thread_live::allows_start(&e.state, &from) {
                    Err(anyhow::anyhow!("On the selected host, open Settings › Sync, select the sending device and enable ‘Allow this device to run conversations here’"))
                } else if e.state.space.as_ref().unwrap().accepted_starts.contains_key(&receipt) {
                    Ok("Conversation already received on the selected host".into())
                } else if let Some(chat) = thread_live::start_chat(&e.state, &input.chat) {
                    let expected_len = thread_live::Start::decode(&input.run).ok().map(|s| s.turns);
                    if thread_live::permitted(&e.state, &from, chat) && expected_len.is_some_and(|n|
                        e.state.thread_data(chat).is_some_and(|(_, history)| history.len() < n)) {
                        crate::sync::live::want(&mut e.state, crate::sync::adapter::Want::Activity);
                        continue;
                    }
                    start_received(e, chat, &from, &input, active).map(|msg| {
                        let now = crate::sync::core::Hlc::now_ms();
                        let receipts = &mut e.state.space.as_mut().unwrap().accepted_starts;
                        receipts.retain(|_, time| now.saturating_sub(*time) < 120_000);
                        receipts.insert(receipt, now);
                        started = true;
                        msg
                    })
                } else {
                    // A newly shared chat can arrive after its first prompt. Leave the input pending until then.
                    crate::sync::live::want(&mut e.state, crate::sync::adapter::Want::Activity);
                    continue;
                }
            } else { self
                .channel
                .accept_target(&e.state, &from, &input, &work)
                .context("The task or sharing permissions changed before the input arrived")
                .and_then(|chat| {
                    let (task, _) = self.leases.get(&chat).context("Work already finished")?;
                    let outcome = apply(e, chat, *task, &from, &input, active)?;
                    if matches!(input.action, Action::Steer(_) | Action::Answer(..)) {
                        revised.push((chat, *task));
                    }
                    Ok(outcome)
                }) };
            let ok = result.is_ok();
            if tracked {
                let job=if ok {e.state.queue.back().map(|t|t.id)} else {None};
                let receipt=delivery::Decision{at:now,chat:input.chat.clone(),job,
                    fingerprint:delivery::fingerprint(&input)};
                e.state.space.as_mut().unwrap().delivery.received.insert(receipt_key,receipt);
                // Barrier before acknowledgement. The job and its receipt belong
                // to the same encrypted session snapshot, including on restart.
                if let Some(store)=&e.store && let Err(err)=store.save(&e.state) {
                    e.state=rollback.unwrap();
                    self.channel.acknowledge(from,input.id,false,"Could not save remote request. Your draft was kept.".into());
                    *notice=format!("Saving remote request failed: {err}");
                    continue;
                }
            }
            if ok && let Some(chat) = thread_live::start_chat(&e.state, &input.chat) {
                self.return_to.insert((chat, from.clone()));
                crate::sync::live::run_transition(&mut e.state, &from, chat);
            }
            let message = result.unwrap_or_else(|err| format!("Input was not applied: {err}"));
            self.channel.acknowledge(from, input.id, ok, message);
        }
        let work = if started { self.snapshot(e, active) } else { work };
        let watching = self.channel.watching(&e.state, members);
        // Finishing a remote run needs both halves: push the committed
        // answer from the host and pull on the device where the user waits.
        self.return_to.retain(|(chat, peer)| {
            if work.iter().any(|(id, _)| id == chat) { return true; }
            crate::sync::live::run_transition(&mut e.state, peer, *chat);
            false
        });
        for (chat, old) in &self.watching {
            if !watching.get(chat).is_some_and(|new|
                new.host == old.host && new.work.run == old.work.run) {
                crate::sync::live::run_transition(&mut e.state, &old.host, *chat);
            }
        }
        self.watching = watching;
        // A local run always owns this device's composer.
        for (chat, _) in &work {
            self.watching.remove(chat);
        }
        self.channel.recover(&e.state,members);
        let staged=self.channel.stage(&mut e.state);
        let saved=staged.and_then(|changed| {
            if changed && let Some(store)=&e.store { store.save(&e.state)?; }
            Ok(())
        });
        if let Err(err)=saved {
            // Do not expose an uncommitted ID or the last chunk after a disk error.
            self.clear();
            *notice=format!("Could not save outgoing request: {err}");
            return revised;
        }
        if let Err(err) = self.channel.publish(&e.state, members, &work) {
            *notice = format!("Live thread update: {err}");
        }
        revised
    }
}

fn start_received(e: &mut Engine, chat: u64, from: &str, input: &Input, active: &mut BTreeMap<u64, RunningReply>) -> Result<String> {
    ensure!(thread_live::permitted(&e.state, from, chat), "Conversation sharing is disabled for this device or project");
    ensure!(matches!(input.action, Action::Queue(_) | Action::Attach { .. }), "Invalid conversation submission");
    let requested = thread_live::Start::decode(&input.run)?;
    ensure!(requested.matches_history(&thread_live::start_context(&e.state, chat)?), "The host has a different conversation history or project. Sync both devices before resending.");
    if let Some(project) = &e.state.thread_data(chat).unwrap().0.project {
        ensure!(project.is_dir() && crate::projects::existing(project)?.is_some(),
            "The project folder is missing on this host. Open or restore the project here before resending.");
    }
    ensure!(!active.contains_key(&chat) && !e.state.queue.iter().any(|t| t.origin.unwrap_or(e.state.chat_id) == chat)
        && !e.state.requests.iter().any(|r| r.chat == chat) && !e.jobs.owns(chat),
        "This chat already has work on the host. Wait for its activity to appear before resending.");
    ensure!(e.state.placement.host(chat).is_none(), "This host has assigned that conversation to another device");
    let model = if requested.model.is_empty() {
        e.state.model.clone()
    } else {
        let host_route = format!("@relay-{}/", e.state.space.as_ref().unwrap().identity.device.id);
        requested.model.strip_prefix(&host_route).unwrap_or(&requested.model).to_owned()
    };
    ensure!(!model.is_empty() && !crate::sync::model_relay::is_relay(&model) && e.models.contains(&model), "The selected model ‘{model}’ is unavailable on this host. Connect it on the host or choose another model before resending.");
    let result = apply_with_model(e, chat, 0, from, input, active, &model)?;
    e.state.thread_mut(chat)?.started = true;
    Ok(result)
}

fn apply(
    e: &mut Engine,
    chat: u64,
    task: u64,
    from: &str,
    input: &Input,
    active: &mut BTreeMap<u64, RunningReply>,
) -> Result<String> {
    let model = e.state.queue.iter().find(|t| t.id == task && t.origin.unwrap_or(e.state.chat_id) == chat)
        .map_or_else(|| e.state.thread_model(chat).to_owned(), |t| t.model.clone());
    apply_with_model(e, chat, task, from, input, active, &model)
}

fn apply_with_model(e: &mut Engine, chat: u64, task: u64, from: &str, input: &Input,
    active: &mut BTreeMap<u64, RunningReply>, model: &str) -> Result<String> {
    ensure!(
        !e.state.bobbins.runs.contains_key(&chat),
        "Use the Bobbin controls for this run"
    );
    if let Action::Steer(text) | Action::Queue(text) = &input.action {
        ensure!(
            !text.trim().is_empty() && text.len() <= 9000,
            "Invalid message length"
        );
    }
    match &input.action {
        Action::Answer(id, text) => {
            let running = active.get(&chat).map(|r| r.task);
            let outcome = e.answer_in(chat, *id, text.clone(), running)?;
            if active.get(&chat).is_some_and(|r| !r.consulting)
                && let Some(r) = active.remove(&chat)
            {
                r.handle.abort();
            }
            Ok(outcome)
        }
        Action::Decide(id, allow) => {
            ensure!(
                e.state
                    .space
                    .as_ref()
                    .and_then(|s| s.device_rules.get(from))
                    .is_some_and(|r| r.thread_approvals),
                "Enable permission decisions for this device on the running host"
            );
            let p = e
                .state
                .requests
                .iter()
                .find(|p| p.id == *id && p.chat == chat && !p.approved)
                .context("The permission request is no longer open")?;
            ensure!(
                p.call.call.summary().len() + 1 + p.preview.len() <= APPROVAL_BYTES,
                "Review the full permission request on the running device"
            );
            e.command(
                &if *allow {
                    format!("/approve {id} once")
                } else {
                    format!("/deny {id}")
                },
                active.contains_key(&chat),
            )
        }
        Action::Queue(text) => {
            let chain = e.state.automation.chain.clone();
            e.queue_message(chat, model.to_owned(), text, Mode::Chat, String::new(), chain);
            Ok("Message queued on the running device".into())
        }
        Action::Attach {
            prompt,
            files,
            images,
        } => {
            ensure!(
                prompt.len() <= 9000 && !(images.is_empty() && files.is_empty()),
                "Invalid attached message"
            );
            let model = model.to_owned();
            if !images.is_empty() {
                e.validate_attachment_images(&model, images)?;
            }
            let (text, pastes) = if files.is_empty() {
                (
                    if prompt.trim().is_empty() {
                        "Describe this image.".to_owned()
                    } else {
                        prompt.clone()
                    },
                    vec![],
                )
            } else {
                let (names, pastes) = files.iter().cloned().unzip();
                e.prepare_pastes(crate::pastes::Submission {
                    thread: chat,
                    model: model.clone(),
                    prompt: if prompt.trim().is_empty() && !images.is_empty() {
                        "Review the attached files and images.".into()
                    } else {
                        prompt.clone()
                    },
                    names,
                    pastes,
                    images: vec![],
                })?
            };
            let vision = (!images.is_empty()).then(|| e.models_with(
                "vision", Provider::sees, crate::providers::vision_name));
            let chain = e
                .state
                .automation
                .chain
                .iter()
                .filter(|m| media::same_provider(m, &model) && vision.as_ref().is_none_or(|v| v.contains(*m)))
                .cloned()
                .collect();
            e.queue_message(chat, model, &text, Mode::Chat, String::new(), chain);
            let queued = e.state.queue.back_mut().unwrap();
            queued.pastes = pastes;
            queued.images = images.clone();
            Ok("Attachments queued on the running device".into())
        }
        Action::Steer(text) => {
            if e.state
                .queue
                .iter()
                .any(|t| t.id == task && t.origin.unwrap_or(e.state.chat_id) == chat)
            {
                e.steer_task(chat, task, text)?;
                if active.get(&chat).is_some_and(|r| !r.consulting)
                    && let Some(r) = active.remove(&chat)
                {
                    r.handle.abort();
                }
            } else if e.awaiting_tool(chat) {
                e.steer_waiting_tool(chat, text)?;
            } else {
                bail!("The running step finished");
            }
            Ok("Steering received on the running device".into())
        }
        Action::Stop => {
            if !active.contains_key(&chat) && e.jobs.owns(chat) {
                ensure!(e.jobs.searches.get(&chat).is_none_or(|search| search.pending.id == task),
                    "The running search changed");
                return e.stop_run_in(chat);
            }
            let message = e.cancel_reply(chat, task)?;
            if let Some(r) = active.remove(&chat) {
                r.handle.abort();
            }
            Ok(message)
        }
    }
}

#[cfg(test)]
mod delivery_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::{
        adapter::{Link, Place, SyncState},
        space::{Space, tests::joined},
    };
    use std::time::Duration;
    #[test]
    fn disabling_sharing_returns_all_pending_drafts() {
        let mut live = Live::default();
        live.space = "space".into();
        live.forms.insert("a".into(), 10);
        live.forms.insert("b".into(), 11);
        live.clear();
        live.clear();
        assert_eq!(live.delivered.iter().map(|(id, accepted, _)| (*id, *accepted)).collect::<Vec<_>>(),
            [(10, false), (11, false)]);
    }

    #[test]
    fn remote_queue_and_stale_answers_keep_the_visible_question_open() -> Result<()> {
        let mut e = super::super::tests::fixture(Path::new("."));
        let chat = e.state.chat_id;
        e.state.thread.questions.push(ChatQuestion {
            id: 19, row: 0, model: "one".into(), prompt: "Which model?".into(),
            choices: vec!["Sol".into(), "Luna".into()],
        });
        let input = |action| Input {
            id: "receipt".into(), chat: "chat".into(), run: "run".into(), action,
        };
        let mut active = BTreeMap::new();
        apply(&mut e, chat, 19, "phone", &input(Action::Queue("2".into())), &mut active)?;
        for (id, choice) in [(18, 1), (19, 8)] {
            let stale = input(Action::Answer(id, serde_json::json!(choice)));
            assert!(apply(&mut e, chat, 19, "phone", &stale, &mut active).is_err());
        }
        assert_eq!(e.state.thread.questions[0].id, 19);
        assert_eq!(e.state.queue.len(), 1);
        assert_eq!(e.state.queue[0].text, "2");
        let answer = input(Action::Answer(19, serde_json::json!(1)));
        apply(&mut e, chat, 19, "phone", &answer, &mut active)?;
        assert!(e.state.thread.questions.is_empty());
        assert!(e.state.queue.back().unwrap().text.contains("2. Luna"));
        Ok(())
    }

    enum Connection {
        Folder,
        Peer,
        Hosted,
    }

    #[tokio::test]
    async fn shared_model_runs_on_host_but_its_file_tool_runs_on_phone() -> Result<()> {
        exercise_model_relay(false).await
    }

    #[tokio::test]
    async fn desktop_uses_phone_models_across_hosted_sync_without_a_direct_route() -> Result<()> {
        exercise_model_relay(true).await
    }

    async fn exercise_model_relay(via_gateway: bool) -> Result<()> {
        use crate::sync::{adapter,model_relay::Service,peer,hosted,model_gateway,transport};
        use axum::{Json,Router,routing::{get,post}};
        use serde_json::{Value,json};
        let temp = tempfile::tempdir()?;
        let (host_name,caller_name) = if via_gateway {("Phone","Workstation")} else {("Workstation","Phone")};
        let mut space = Space::create(host_name,None)?;
        let mut joined_space = joined(&mut space,caller_name);
        let host_id = space.id.device.id.clone();
        let phone_id = joined_space.id.device.id.clone();
        let members = |own: &str| vec![(host_id.clone(),host_name.into(),own == host_id,false),
            (phone_id.clone(),caller_name.into(),own == phone_id,false)];
        let mut host = super::super::tests::fixture(&temp.path().join("host"));
        let mut phone = super::super::tests::fixture(&temp.path().join("phone"));
        let socket = tokio::net::TcpListener::bind(("127.0.0.1",0)).await?;
        let base = format!("http://{}/v1",socket.local_addr()?);
        let app = Router::new()
            .route("/v1/models",get(|| async { Json(json!({"data":[{"id":"inkling","context_length":32768},{"id":"private"}]})) }))
            .route("/v1/chat/completions",post(|Json(body): Json<Value>| async move {
                assert_eq!(body["model"],"inkling");
                assert_eq!(body["messages"][1]["content"],"Read the file on my phone");
                if body["messages"][0]["content"] == "Check the output cap" { assert_eq!(body["max_tokens"],23); }
                let delta = json!({"choices":[{"delta":{"content":r#"{"name":"read","args":{"path":"local.txt"}}"#},"finish_reason":"stop"}]});
                let usage = json!({"choices":[],"usage":{"prompt_tokens":17,"completion_tokens":9}});
                format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
            }));
        let provider_server = tokio::spawn(async { axum::serve(socket,app).await.unwrap() });
        let native = "@test-provider/inkling";
        host.state.providers.push(Provider::connect(crate::providers::Connection {
            name:"GPU".into(),base,protocol:crate::providers::Protocol::PolyStrata,key:String::new()
        },"test-provider".into(),"unused".into(),&host.api.0).await?);
        host.sync_catalog();
        host.state.space = Some(SyncState::new(space.id.clone()));
        phone.state.space = Some(SyncState::new(joined_space.id.clone()));
        let mut hosted_links=None;
        let mut alternate=None;
        let mut listener = if via_gateway {
            let (url,server)=hosted::tests::start_in(temp.path(),hosted::Mode::Both,Duration::from_secs(60)).await;
            let a=hosted::Client::new(&url,&space.id.keys.space,&space.id.device)?;
            a.create_space("admin-token").await?;
            a.add_device(&phone_id).await?;
            let b=hosted::Client::new(&url,&joined_space.id.keys.space,&joined_space.id.device)?;
            for engine in [&mut host,&mut phone] {
                engine.state.space.as_mut().unwrap().links.push(Link{place:Place::Hosted{url:url.clone()},progress:Default::default()});
            }
            hosted_links=Some((transport::Transport::Hosted(a),transport::Transport::Hosted(b)));
            server
        } else {
            let names=std::env::var("SPINDLE_TEST_ROAM_HOSTS").unwrap_or_else(|_|"localhost,127.0.0.1".into());
            let (home,vpn)=names.split_once(',').context("Expected LAN hostname,VPN hostname")?;
            async fn bind_name(name:&str)->Result<tokio::net::TcpListener>{
                for addr in tokio::net::lookup_host((name,0)).await?.filter(|a|a.is_ipv4()) {
                    if let Ok(listener)=tokio::net::TcpListener::bind(addr).await { return Ok(listener); }
                }
                anyhow::bail!("Could not bind a local test listener for {name}")
            }
            let first=bind_name(home).await?;
            let next=bind_name(vpn).await?;
            let routes=format!("{home}:{},{vpn}:{}",first.local_addr()?.port(),next.local_addr()?.port());
            let (_,listener)=peer::serve_test_listener(&space.id,temp.path(),vec![host_id.clone(),phone_id.clone()],first)?;
            phone.state.space.as_mut().unwrap().links.push(Link{place:Place::Peer{device:Some(host_id.clone()),addr:routes},progress:Default::default()});
            alternate=Some(next);
            host.command("/sync direct-model-api on",false)?;
            listener
        };
        host.state.space.as_mut().unwrap().set_device_rule(&phone_id,&format!("relay-model:{native}"),true,Default::default())?;
        adapter::export(&mut host.state,&mut space)?;
        if let Some((up,down))=&hosted_links {
            transport::sync(&mut space,up,&mut Default::default()).await?;
            transport::sync(&mut joined_space,down,&mut Default::default()).await?;
        } else {
            joined_space.receive(space.store.records.values().map(|e| e.bytes()).collect::<Result<_>>()?)?;
        }
        adapter::import(&mut phone.state,&joined_space)?;
        let source_members = members(&phone_id);
        let host_members = members(&host_id);
        let mut hosting = Service::new();
        hosting.tick(&mut host,&host_members,true);
        if !via_gateway {
            let port=host.state.space.as_ref().unwrap().direct_api_port.context("Direct API listener")?;
            let aliases="phone.local:47613,phone.example-tail.ts.net:47613";
            space.put_changes(crate::sync::core::Kind::Settings,&format!("peer-routes:{host_id}"),json!(aliases),vec![])?;
            adapter::export(&mut host.state,&mut space)?;
            joined_space.receive(space.store.records.values().map(|e|e.bytes()).collect::<Result<_>>()?)?;
            adapter::import(&mut phone.state,&joined_space)?;
            let addresses=model_gateway::direct_addresses(phone.state.space.as_ref().unwrap(),&host_id);
            for name in ["phone.local","phone.example-tail.ts.net"] {
                assert!(addresses.contains(&format!("http://{name}:{port}/v1")));
            }
        }
        let http=crate::local_servers::client(Duration::from_secs(5))?;
        let receiver=phone.state.space.as_ref().unwrap();
        let gateway=model_gateway::address(receiver,&host_id);
        let paired=model_gateway::paired_api_key(receiver,&host_id).context("Missing synced API key")?;
        if let Some(url)=&gateway {
            tokio::time::timeout(Duration::from_secs(12),async{
                loop{
                    let code=http.get(format!("{url}/models")).bearer_auth("0".repeat(64)).send().await?.status();
                    if code==reqwest::StatusCode::UNAUTHORIZED {break}
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
                Ok::<_,anyhow::Error>(())
            }).await??;
        }
        let mut client = Service::new();
        phone.models.clear();
        phone.state.providers.clear();
        phone.state.model.clear();
        client.tick(&mut phone,&source_members,true);
        let routed = format!("@relay-{host_id}/{native}");
        let test = async {
            let fresh = client.rx.recv().await.context("No catalog")?;
            client.handle(&mut phone,&source_members,fresh);
            assert_eq!(phone.models,[routed.as_str()]);
            phone.command(&format!("/model {routed}"),false)?;
            assert_eq!(phone.model_window(&routed).await,Some(32768));
            assert!(phone.state.model_label(&routed).contains(host_name));
            phone.command("Read the file on my phone",false)?;
            let msgs = [Message::new("system","Work on the phone"),Message::new("user","Read the file on my phone")];
            let (obs,reply) = model_reply(&phone.api,&routed,None,&msgs,100,Default::default()).await;
            let reply = reply?;
            assert_eq!((obs.input,obs.output),(17,9));
            let chat = phone.state.chat_id;
            let (folder,_) = tool_folder(&phone.state,chat,Some(&phone.root)).context("Phone workspace")?;
            std::fs::write(folder.join("local.txt"),"Phone-only receipt")?;
            phone.state.tuning.entry(routed.clone()).or_default().trust_level = Some("medium".into());
            finish_turn(&mut phone.state,reply,Turn { model:routed.clone(),..Default::default() },Some(&phone.root))?;
            phone.dispatch_ready(false)?;
            assert!(phone.state.queue.front().is_some_and(|q| q.text.contains("Phone-only receipt")));
            let (_,result) = model_reply(&phone.api,&format!("@relay-{host_id}/@test-provider/private"),None,&msgs,100,Default::default()).await;
            assert!(result.unwrap_err().to_string().contains("no longer shared"));
            Ok::<_,anyhow::Error>(())
        };
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::pin!(test);
            loop { tokio::select! {
                r = &mut test => return r,
                Some(event) = hosting.rx.recv() => hosting.handle(&mut host,&host_members,event),
            } }
        }).await??;
        assert!(host.state.queue.is_empty() && host.state.history.is_empty());
        assert_eq!(host.state.automation.meters[native].attempts,1);
        if let Some(alternate)=alternate {
            // Home disappears. The caller keeps its catalog, selected model and credentials.
            listener.abort();
            let _=listener.await;
            listener=peer::serve_test_listener(&space.id,temp.path(),vec![host_id.clone(),phone_id.clone()],alternate)?.1;
        }
        phone.command("/sync model-api on",false)?;
        client.tick(&mut phone,&source_members,true);
        let sync = phone.state.space.as_ref().unwrap();
        let url = sync.api_status.clone();
        let token = crate::sync::model_api::credential(sync)?;
        let http = crate::local_servers::client(Duration::from_secs(5))?;
        let direct=host.state.space.as_ref().unwrap().direct_api_port.map(|p|format!("http://localhost:{p}/v1"));
        let api_call = async {
            if let Some(gateway)=gateway.as_ref().or(direct.as_ref()) {
                let data:Value=http.get(format!("{gateway}/models")).bearer_auth(&paired).send().await?.error_for_status()?.json().await?;
                assert_eq!(data["data"].as_array().unwrap().len(),1);
                assert_eq!(data["data"][0]["id"],native);
                let body=json!({"model":native,"stream":true,"max_completion_tokens":23,"stream_options":{"include_usage":true},"messages":[{"role":"developer","content":"Check the output cap"},{"role":"user","content":"Read the file on my phone"}]});
                let stream=http.post(format!("{gateway}/chat/completions")).bearer_auth(&paired).json(&body).send().await?.error_for_status()?.text().await?;
                assert!(stream.contains("local.txt") && stream.contains("[DONE]") && stream.contains("\"total_tokens\":26"));
                let mut private=body;
                private["model"]=json!("@test-provider/private");
                assert!(!http.post(format!("{gateway}/chat/completions")).bearer_auth(&paired).json(&private).send().await?.status().is_success());
            }
            let catalog: Value = http.get(format!("{url}/models")).bearer_auth(&token).send().await?.error_for_status()?.json().await?;
            assert!(catalog["data"].as_array().unwrap().iter().any(|m| m["id"] == routed && m["context_length"] == 32768));
            let body = json!({"model":routed,"messages":[{"role":"system","content":"Work on the phone"},{"role":"user","content":"Read the file on my phone"}]});
            let answer: Value = http.post(format!("{url}/chat/completions")).bearer_auth(token).json(&body).send().await?.error_for_status()?.json().await?;
            assert!(answer["choices"][0]["message"]["content"].as_str().unwrap().contains("local.txt"));
            Ok::<_,anyhow::Error>(())
        };
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::pin!(api_call);
            loop { tokio::select! {
                r = &mut api_call => return r,
                Some(event) = hosting.rx.recv() => hosting.handle(&mut host,&host_members,event),
                Some(event) = client.rx.recv() => client.handle(&mut phone,&source_members,event),
            } }
        }).await??;
        assert_eq!(host.state.automation.meters[native].attempts,3);
        if !via_gateway && let Ok(names)=std::env::var("SPINDLE_TEST_ROAM_HOSTS") {
            eprintln!("Completed another inference after switching routes ({names}) with the original key and model selection");
        }
        host.state.space.as_mut().unwrap().set_device_rule(&phone_id,&format!("relay-model:{native}"),false,Default::default())?;
        adapter::export(&mut host.state,&mut space)?;
        joined_space.receive(space.store.records.values().map(|e| e.bytes()).collect::<Result<_>>()?)?;
        adapter::import(&mut phone.state,&joined_space)?;
        client.tick(&mut phone,&source_members,true);
        assert!(!phone.models.contains(&routed));
        assert!(phone.api.7.lock().unwrap().is_empty());
        assert!(model_gateway::paired_api_key(phone.state.space.as_ref().unwrap(),&host_id).is_none());
        hosting.tick(&mut host,&host_members,true);
        if let Some(base)=gateway {
            tokio::time::timeout(Duration::from_secs(8),async {
                loop{
                    let result=http.get(format!("{base}/session")).bearer_auth(&paired).send().await?;
                    if result.status()==reqwest::StatusCode::SERVICE_UNAVAILABLE {break}
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
                Ok::<_,anyhow::Error>(())
            }).await??;
        }
        listener.abort();
        provider_server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn phone_starts_empty_chat_on_host_and_gets_its_tool_result_back() -> Result<()> {
        use crate::sync::{adapter, placement::{Selection, Target}};
        let dir = tempfile::tempdir()?;
        let mut desktop_space = Space::create("Office PC", None)?;
        let mut phone_space = joined(&mut desktop_space, "Phone");
        let host_id = desktop_space.id.device.id.clone();
        let phone_id = phone_space.id.device.id.clone();
        let members = |own: &str| vec![
            (host_id.clone(), "Office PC".into(), own == host_id, false),
            (phone_id.clone(), "Phone".into(), own == phone_id, false),
        ];
        let mut host = super::super::tests::fixture(&dir.path().join("workstation"));
        let mut phone = super::super::tests::fixture(&dir.path().join("phone"));
        for (engine, identity) in [(&mut host, desktop_space.id.clone()), (&mut phone, phone_space.id.clone())] {
            let mut sync = SyncState::new(identity);
            sync.links.push(Link { place: Place::Folder { path: dir.path().into() }, progress: Default::default() });
            engine.state.space = Some(sync);
        }
        let chat = phone.state.chat_id;
        phone.models.clear();
        phone.state.model.clear();
        Selection::ChatDevice { chat, device: Target::Device(host_id.clone()) }.apply(&mut phone.state)?;
        let mut sender = Live::default();
        let mut receiver = Live::default();
        let mut active = BTreeMap::new();
        let mut notice = String::new();
        for (form, allow) in [(1, false), (2, true)] {
            host.state.space.as_mut().unwrap().device_rules.entry(phone_id.clone()).or_default().host_conversations = allow;
            sender.start(&mut phone.state, chat, &host_id, "Office PC", Action::Queue("Read the host file".into()), Some(form))?;
            adapter::export(&mut phone.state, &mut phone_space)?;
            desktop_space.receive(phone_space.store.records.values().map(|e| e.bytes()).collect::<Result<_>>()?)?;
            adapter::import(&mut host.state, &desktop_space)?;
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    receiver.tick(&mut host, &members(&host_id), &mut active, &mut notice);
                    sender.tick(&mut phone, &members(&phone_id), &mut active, &mut notice);
                    if sender.delivered.iter().any(|(id, _, _)| *id == form) { break; }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            }).await?;
            assert_eq!(sender.delivered.pop().map(|(id, ok, _)| (id, ok)), Some((form, allow)), "{notice}");
            assert_eq!(host.state.queue.len(), usize::from(allow));
            assert!(phone.state.queue.is_empty());
        }
        let owner = host.state.queue[0].origin.unwrap();
        assert_ne!(owner, host.state.chat_id);
        assert_eq!(host.state.queue[0].model, "one");
        let (root, _) = tool_folder(&host.state, owner, Some(&host.root)).unwrap();
        std::fs::write(root.join("host-only.txt"), "workstation receipt")?;
        finish_turn(&mut host.state, r#"{"name":"read","args":{"path":"host-only.txt"}}"#.into(), Turn::default(), Some(&host.root))?;
        host.dispatch_ready(false)?;
        assert!(host.state.queue.front().is_some_and(|t| t.text.contains("workstation receipt")));
        finish(&mut host.state, "Read the workstation receipt.".into())?;
        adapter::export(&mut host.state, &mut desktop_space)?;
        phone_space.receive(desktop_space.store.records.values().map(|e| e.bytes()).collect::<Result<_>>()?)?;
        adapter::import(&mut phone.state, &phone_space)?;
        assert_eq!(phone.state.history.last().unwrap().content, "Read the workstation receipt.");
        assert!(phone.state.queue.is_empty());
        let mut stale = Input {
            chat: thread_live::gid(phone.state.space.as_ref().unwrap(), chat),
            run: thread_live::start_key(&phone.state, chat)?,
            action: Action::Queue("Use this branch".into()),
            id: "00000000000000000000000000000000".into(),
        };
        assert!(thread_live::Start::decode(&stale.run)?.matches_history(&thread_live::start_context(&host.state, owner)?));
        let mut missing_model = thread_live::Start::decode(&stale.run)?;
        missing_model.model = "absent-on-host".into();
        stale.run = format!("start/{}", serde_json::to_string(&missing_model)?);
        assert!(start_received(&mut host, owner, &phone_id, &stale, &mut active).unwrap_err().to_string().contains("absent-on-host"));
        phone.state.history.push(Message::new("user","Only on the phone"));
        stale.run = thread_live::start_key(&phone.state,chat)?;
        assert!(start_received(&mut host, owner, &phone_id, &stale, &mut active).unwrap_err().to_string().contains("different conversation history"));
        let missing = dir.path().join("project-moved-after-sync");
        host.state.space.as_mut().unwrap().projects.insert(missing.clone(), crate::sync::adapter::ProjectSync {
            id: "project-without-folder".into(), ..Default::default()
        });
        host.state.thread_mut(owner)?.project = Some(missing);
        stale.run = thread_live::start_key(&host.state,owner)?;
        assert!(start_received(&mut host,owner,&phone_id,&stale,&mut active).unwrap_err().to_string().contains("project folder is missing"));
        assert!(host.state.queue.is_empty());
        Ok(())
    }
    #[tokio::test]
    async fn phone_watches_and_steers_the_original_offscreen_chat() -> Result<()> {
        exchange(Connection::Folder).await
    }
    #[tokio::test]
    async fn phone_steers_through_one_outbound_peer_connection() -> Result<()> {
        exchange(Connection::Peer).await
    }
    #[tokio::test]
    async fn phone_steers_over_the_hosted_websocket_relay() -> Result<()> {
        exchange(Connection::Hosted).await
    }
    async fn exchange(connection: Connection) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut a = Space::create("Workstation", None)?;
        let b = joined(&mut a, "Phone");
        let mut host = super::super::tests::fixture(dir.path());
        let mut phone = super::super::tests::fixture(dir.path());
        let owner = host.state.chat_id;
        host.command("Build the sample", false)?;
        let task = host.state.queue.front().unwrap().id;
        host.state.switch_chat(None)?;
        phone.state.switch_chat(None)?;
        let viewer = phone.state.chat_id;
        let hid = a.id.device.id.clone();
        let pid = b.id.device.id.clone();
        let peers = |me: &str| {
            vec![
                (hid.clone(), "Workstation".into(), me == hid, false),
                (pid.clone(), "Phone".into(), me == pid, false),
            ]
        };
        let group = format!("{}-{owner}", &hid[..12]);
        use crate::sync::{hosted, peer};
        let (host_links, phone_links, server) = match connection {
            Connection::Folder => {
                // A Windows live frame has two full device IDs in its filename.
                // A nested sync root must still support atomically replacing it.
                let place = Place::Folder {
                    path: dir.path().join("shared-workspace".repeat(8)),
                };
                (vec![place.clone()], vec![place], None)
            }
            Connection::Peer => {
                let (addr, server) = peer::loopback(&a.id, dir.path(), vec![pid.clone()]).await?;
                (
                    vec![],
                    vec![Place::Peer {
                        device: Some(hid.clone()),
                        addr,
                    }],
                    Some(server),
                )
            }
            Connection::Hosted => {
                let (url, server) = hosted::tests::start_in(
                    dir.path(),
                    hosted::Mode::Both,
                    Duration::from_secs(60),
                )
                .await;
                let ca = hosted::Client::new(&url, &a.id.keys.space, &a.id.device)?;
                ca.create_space("admin-token").await?;
                ca.add_device(&pid).await?;
                let cb = hosted::Client::new(&url, &b.id.keys.space, &b.id.device)?;
                crate::sync::live::watch(&ca, &hid);
                crate::sync::live::watch(&cb, &pid);
                let place = Place::Hosted { url };
                (vec![place.clone()], vec![place], Some(server))
            }
        };
        for (engine, id, identity, links) in [
            (&mut host, owner, a.id.clone(), host_links),
            (&mut phone, viewer, b.id.clone(), phone_links),
        ] {
            let mut sync = SyncState::new(identity);
            sync.links = links
                .into_iter()
                .map(|place| Link {
                    place,
                    progress: Default::default(),
                })
                .collect();
            sync.chats.insert(id, group.clone());
            engine.state.space = Some(sync);
        }
        let (tx, preview) = tokio::sync::watch::channel(crate::ollama::ReplyPreview {
            owner: Some((owner, task)),
            text: "Halfway through the sample".into(),
        });
        let job = tokio::spawn(std::future::pending::<()>());
        let mut running = BTreeMap::from([(
            owner,
            RunningReply {
                task,
                preparing: false,
                consulting: false,
                enhancement_brief: None,
                handle: job.abort_handle(),
                preview,
            },
        )]);
        let (mut host_live, mut phone_live) = (Live::default(), Live::default());
        let mut none = BTreeMap::new();
        let mut notice = String::new();
        let mut submitted = false;
        let mut attached = false;
        let file_text = "section of the attachment\n".repeat(10_000);
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                host_live.tick(&mut host, &peers(&hid), &mut running, &mut notice);
                phone_live.tick(&mut phone, &peers(&pid), &mut none, &mut notice);
                if !submitted && let Some(w) = phone_live.watching.get(&viewer) {
                    assert_eq!(w.work.preview, "Halfway through the sample");
                    let run = w.work.run.clone();
                    phone_live.send(
                        viewer,
                        hid.clone(),
                        run,
                        Action::Steer("Change the title".into()),
                        Some(21),
                    )?;
                    submitted = true;
                }
                if !attached && phone_live.delivered.iter().any(|(id, ok, _)| *id == 21 && *ok) {
                    let run = phone_live.watching[&viewer].work.run.clone();
                    phone_live.send(
                        viewer,
                        hid.clone(),
                        run,
                        Action::Attach {
                            prompt: "Use these notes".into(),
                            files: vec![("notes.txt".into(), file_text.clone())],
                            images: vec![],
                        },
                        Some(22),
                    )?;
                    attached = true;
                }
                if phone_live.delivered.iter().any(|(id, ok, _)| *id == 22 && *ok) {
                    break;
                }
                if phone_live.delivered.iter().any(|(_, ok, _)| !ok) {
                    bail!("Delivery failed: {notice}");
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert_ne!(host.state.chat_id, owner);
        assert!(phone.state.queue.is_empty());
        assert_eq!(
            host.state.queue.front().unwrap().steering,
            ["Change the title"]
        );
        let queued = &host.state.queue[1];
        assert_eq!(queued.origin, Some(owner));
        assert_eq!(queued.pastes[0].text, file_text);
        assert_eq!(host.state.queue.len(), 2);
        assert!(running.is_empty());
        if let Some(job) = server {
            job.abort();
        }
        drop(tx);
        Ok(())
    }
}
