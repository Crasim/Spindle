use super::*;
use crate::pastes::Submission;
use base64::Engine as _;
use std::collections::BTreeMap;

pub(super) type ImageDraft = (String, Vec<u8>, Option<egui::TextureHandle>);

pub(super) enum Dispatch {
    Handled,
    Sent,
    Rejected,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    Send,
    Steer,
    Queue,
}

enum Destination {
    Chat(u64),
    ImageEditor(u64),
    Project(PathBuf),
}

struct Draft {
    destination: Destination,
    text: String,
    files: Vec<paste::Draft>,
    images: Vec<ImageDraft>,
}

#[derive(Default)]
pub(super) struct Submissions {
    next: u64,
    pending: BTreeMap<u64, (Draft, crate::diagnostics::Timing)>,
    pub(super) remote_notice: BTreeMap<u64, String>,
}

fn restore_text(target: &mut String, mut original: String) {
    if !target.is_empty() {
        if !original.is_empty() {
            original.push('\n');
        }
        original.push_str(target);
    }
    *target = original;
}

impl Desktop {
    pub(super) fn any_submission_pending(&self) -> bool {
        !self.submissions.pending.is_empty()
    }

    pub(super) fn awaiting_submission(&self) -> bool {
        self.submissions.pending.values().any(|(draft, _)| match &draft.destination {
            Destination::Chat(id) | Destination::ImageEditor(id) =>
                self.page != Page::Project && *id == self.view.state.chat_id,
            Destination::Project(path) => self.page == Page::Project
                && self.projects.home.as_ref().is_some_and(|project| &project.path == path),
        })
    }

    pub(super) fn followup_needs_attachments(&self) -> bool {
        let state = &self.view.state;
        // Steering only carries text. Keep approved files and note snapshots
        // with the next task even when enhancements are disabled.
        state.attachment.is_some() || self.page == Page::Notes || state.thread.note.is_some()
            || state.thread.project.as_ref().and_then(|path| state.project_notes.get(path))
                .is_some_and(|notes| !notes.is_empty())
    }

    pub(super) fn automatic_followups(&self) -> bool {
        let state = &self.view.state;
        self.view.can_steer && state.preferences.enhancement_workflows
            && !self.view.remote_threads.contains_key(&state.chat_id)
            && !state.bobbins.runs.contains_key(&state.chat_id)
            && self.view.reply_in(state.chat_id)
                .and_then(|id| state.queue.iter().find(|task| task.id == id))
                .is_none_or(|task| matches!(task.mode, Mode::Chat | Mode::Conversation | Mode::Plan(_)))
    }

    /// Only an unambiguous number answers a question from the composer.
    /// Free-text replies belong on the question card, on either device.
    pub(super) fn composer_choice(&self) -> Result<Option<(u64, usize)>, &'static str> {
        let state = &self.view.state;
        if self.helper_quotes.contains_key(&state.chat_id) {
            return Ok(None);
        }
        let questions = match self.view.remote_threads.get(&state.chat_id) {
            Some(remote) if remote.same_branch && !remote.ambiguous && !remote.reconnecting => &remote.work.questions,
            Some(_) => return Ok(None),
            None if state.chat_host(state.chat_id).is_some() => return Ok(None),
            None => &state.thread.questions,
        };
        match questions.as_slice() {
            [question] => Ok(question.choice_index(&self.draft).map(|index| (question.id, index))),
            _ if questions.iter().any(|q| q.choice_index(&self.draft).is_some()) =>
                Err("Several questions are open. Choose a number on the question you want to answer."),
            _ => Ok(None),
        }
    }

    pub(super) fn composer_destination(&self) -> &str {
        let state = &self.view.state;
        if let Some(remote) = self.view.remote_threads.get(&state.chat_id) {
            &remote.name
        } else if let Some(host) = state.chat_host(state.chat_id) {
            self.view.sync_devices.iter().find(|device| device.0 == host)
                .map_or("Paired device", |device| device.1.as_str())
        } else {
            crate::sync::placement::LOCAL_DEVICE
        }
    }

    pub(super) fn submit_chat(&mut self, intent: Intent) {
        if self.awaiting_submission() {
            return;
        }
        let thread = self.view.state.chat_id;
        let watching = self.view.remote_threads.get(&thread);
        let host = watching.map(|remote| remote.host.as_str()).or(self.view.state.chat_host(thread));
        let is_command = !self.helper_quotes.contains_key(&thread) && self.draft.trim_start().starts_with('/');
        let steer = intent == Intent::Steer && !is_command && !self.followup_needs_attachments();
        let has_files = self.paste_drafts.files.contains_key(&thread);
        let note_files = if !steer && !is_command {
            self.note_evidence()
        } else { Vec::new() };
        if has_files || !note_files.is_empty() {
            let stored = self.paste_drafts.files.get(&thread).into_iter().flatten();
            let all = stored.chain(&note_files);
            if all.clone().count() > crate::pastes::MAX_FILES
                || all.map(|file| file.body.len()).sum::<usize>() > crate::pastes::MAX_BYTES
            {
                self.notice = "The note and attachments exceed this message's attachment limit.".into();
                return;
            }
        }
        if is_command && has_files && !self.image_drafts.is_empty()
            && self.draft.split_whitespace().next().is_some_and(|cmd| cmd.eq_ignore_ascii_case("/image"))
        {
            self.notice = "Image editing takes one image. Remove the other files or send a normal message to review everything together.".into();
            return;
        }
        if steer && (has_files || !self.image_drafts.is_empty()) {
            self.notice = "Send attachments as a new message.".into();
            return;
        }
        // Bind a bare choice to the question visible when the user pressed Send.
        // The engine rejects stale question IDs if it has since been answered.
        let mut choice = None;
        if intent != Intent::Queue && !has_files && note_files.is_empty() && self.image_drafts.is_empty()
            && self.view.state.attachment.is_none() {
            choice = match self.composer_choice() {
                Ok(value) => value,
                Err(message) => {
                    self.notice = message.into();
                    return;
                }
            };
        }
        // From here the quote travels as normal message text, including host
        // routing, queueing, sync and failure recovery.
        let mut text = std::mem::take(&mut self.draft);
        if let Some(quote) = self.helper_quotes.remove(&thread) {
            text = quote.with_reply(&text);
        }
        let images = std::mem::take(&mut self.image_drafts);
        let files = self.paste_drafts.files.remove(&thread).unwrap_or_default();
        let encoded: Vec<_> = images.iter()
            .map(|(_, bytes, _)| base64::engine::general_purpose::STANDARD.encode(bytes))
            .collect();
        let command = if let Some(host) = host.filter(|_| !matches!(text.trim(), "/run-on" | "/settings" | "/new" | "/model" | "/copy")) {
            use crate::sync::thread_live::Action;
            let run = watching.map_or("", |remote| remote.work.run.as_str());
            let action = if !images.is_empty() || !files.is_empty() || !note_files.is_empty() {
                Action::Attach {
                    prompt: text.clone(),
                    files: files.iter().chain(&note_files).map(|f| (f.name.clone(), f.body.clone())).collect(),
                    images: encoded,
                }
            } else if text.trim() == "/cancel" {
                Action::Stop
            } else if let Some(message) = text.strip_prefix("/queue add ") {
                Action::Queue(message.to_owned())
            } else if let Some(message) = text.strip_prefix("/steer ") {
                Action::Steer(message.to_owned())
            } else if let Some((id, index)) = choice {
                Action::Answer(id, serde_json::json!(index))
            } else if steer && watching.is_some() {
                Action::Steer(text.clone())
            } else {
                Action::Queue(text.clone())
            };
            format!("/on-host {}", serde_json::to_string(&(thread, host, run, action)).expect("Serializable remote draft"))
        } else if !files.is_empty() || !note_files.is_empty() {
            let submission = Submission {
                thread,
                model: self.view.state.model.clone(),
                prompt: text.clone(),
                names: files.iter().chain(&note_files).map(|file| file.name.clone()).collect(),
                pastes: files.iter().chain(&note_files).map(|file| file.body.clone()).collect(),
                images: encoded,
            };
            format!(
                "/send-pastes {}",
                serde_json::to_string(&submission).expect("Serializable draft")
            )
        } else if !images.is_empty() {
            format!(
                "/send-images {}",
                serde_json::json!({"thread":thread, "model":self.view.state.model, "prompt":text, "images":encoded})
            )
        } else if let Some((id, index)) = choice {
            format!("/answer-question {thread} {id} {index}")
        } else if steer && self.automatic_followups() {
            format!("/follow-up {text}")
        } else if steer {
            format!("/steer {text}")
        } else if self.view.can_steer && !is_command {
            format!("/queue add {text}")
        } else {
            text.clone()
        };
        self.start_submission(
            command,
            Draft {
                destination: Destination::Chat(thread),
                text,
                files,
                images,
            },
        );
        self.focus = true;
    }

    pub(super) fn submit_project_prompt(&mut self, path: PathBuf, text: String, model: String) {
        let command = format!("/project-prompt {}", serde_json::json!([path, text, model]));
        self.start_submission(
            command,
            Draft {
                destination: Destination::Project(path),
                text,
                files: vec![],
                images: vec![],
            },
        );
    }

    pub(super) fn submit_image_edit(&mut self, command: String) {
        self.start_submission(command, Draft {
            destination: Destination::ImageEditor(self.view.state.chat_id),
            text: String::new(),
            files: vec![],
            images: vec![],
        });
    }

    fn start_submission(&mut self, command: String, draft: Draft) {
        if let Destination::Chat(chat) = &draft.destination {
            self.submissions.remote_notice.remove(chat);
            if command.starts_with("/on-host ") {
                let message = format!("Waiting for {} to receive your message.", self.composer_destination());
                self.submissions.remote_notice.insert(*chat, message);
            }
        }
        self.submissions.next += 1;
        let id = self.submissions.next;
        self.submissions.pending.insert(id, (draft, crate::diagnostics::Timing::start("Composer submission acknowledgment")));
        match self.dispatch(command, Some(id)) {
            Dispatch::Handled => {
                self.submissions.pending.remove(&id);
            }
            Dispatch::Rejected => {
                if let Some((draft, _)) = self.submissions.pending.remove(&id) {
                    self.submissions.remote_notice.remove(&self.view.state.chat_id);
                    self.restore_draft(draft);
                }
            }
            Dispatch::Sent => {}
        }
    }

    pub(super) fn reject_all_submissions(&mut self) {
        self.submissions.remote_notice.clear();
        for (draft, _) in std::mem::take(&mut self.submissions.pending).into_values() {
            self.restore_draft(draft);
        }
    }

    fn restore_draft(&mut self, mut draft: Draft) {
        match draft.destination {
            Destination::Chat(thread) => {
                if thread == self.view.state.chat_id {
                    restore_text(&mut self.draft, draft.text);
                    draft.images.append(&mut self.image_drafts);
                    self.image_drafts = draft.images;
                } else {
                    restore_text(self.drafts_by_thread.entry(thread).or_default(), draft.text);
                    let images = self.images_by_thread.entry(thread).or_default();
                    draft.images.append(images);
                    *images = draft.images;
                }
                if !draft.files.is_empty() {
                    let files = self.paste_drafts.files.entry(thread).or_default();
                    draft.files.append(files);
                    *files = draft.files;
                }
            }
            Destination::Project(path) => {
                restore_text(self.projects.composers.entry(path).or_default(), draft.text);
            }
            Destination::ImageEditor(_) => {}
        }
    }

    pub(super) fn observe_submission(&mut self, view: &View) {
        for (id, accepted, message) in &view.composer_receipts {
            let Some((draft, _)) = self.submissions.pending.remove(id) else {
                continue;
            };
            if let Destination::Chat(chat) = &draft.destination {
                if *accepted {
                    self.submissions.remote_notice.remove(chat);
                } else if let Some(notice) = self.submissions.remote_notice.get_mut(chat) {
                    notice.clone_from(message);
                }
            }
            if !*accepted {
                if let Destination::ImageEditor(chat) = &draft.destination
                    && let Some(dialog) = &mut self.image_task
                    && dialog.chat == *chat
                {
                    dialog.error.clone_from(message);
                }
                self.restore_draft(draft);
                continue;
            }
            match draft.destination {
                Destination::Project(path) if self.page == Page::Project
                    && self.projects.home.as_ref().is_some_and(|p| p.path == path) => {
                    self.page = Page::Chat;
                    self.focus = true;
                }
                Destination::ImageEditor(chat) if self.image_task.as_ref().is_some_and(|dialog| dialog.chat == chat) => {
                    self.image_task = None;
                    self.page = Page::Chat;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::desktop) fn watched_chat() -> crate::sync::thread_live::Watching {
        use crate::sync::thread_live::{Watching, Work};
        Watching {
            host: "workstation".into(), name: "Office PC".into(),
            same_branch: true, ambiguous: false, reconnecting: false,
            work: Work {
                chat: "chat".into(), run: "run".into(), anchor: String::new(),
                model: "lead".into(), status: "Responding".into(),
                prompt: "Read the host file".into(), preview: "Working remotely".into(),
                steered: vec![], queued: vec![], questions: vec![],
                permission: None, can_decide: false,
            },
        }
    }

    #[test]
    fn screenshot_and_log_share_one_message_and_retry_together() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let root = tempfile::tempdir().unwrap();
        let mut app = Desktop::new(&cc, root.path().into(), tx, rx, preview, Accent::Blue);
        app.draft = "Compare these".into();
        app.attach_text("trace.log".into(), "event".into());
        app.image_drafts.push(("screen.png".into(), vec![1, 2, 3], None));
        for (id, ok) in [(1, false), (2, true)] {
            app.submit_chat(Intent::Send);
            let command = commands.try_recv().unwrap();
            let payload: Submission = serde_json::from_str(command.split_once("/send-pastes ").unwrap().1).unwrap();
            assert_eq!(payload.prompt, "Compare these");
            assert_eq!(payload.names, ["trace.log"]);
            assert_eq!(payload.pastes, ["event"]);
            assert_eq!(payload.images, ["AQID"]);
            app.observe_submission(&View { composer_receipts: vec![(id, ok, String::new())], ..View::default() });
        }
        assert!(app.paste_drafts.files.is_empty() && app.image_drafts.is_empty());
        app.draft = "Next".into();
        app.submit_chat(Intent::Send);
        assert_eq!(commands.try_recv().unwrap(), "/ui-submit 3 0 Next");
    }

    #[test]
    fn remote_questions_respect_queue_and_steer_intent() {
        use crate::sync::thread_live::Action;
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let root = tempfile::tempdir().unwrap();
        let mut app = Desktop::new(&cc, root.path().into(), tx, rx, preview, Accent::Blue);
        let mut remote = watched_chat();
        remote.work.questions.push(crate::state::ChatQuestion {
            id: 19, row: 0, model: "lead".into(), prompt: "Which model?".into(),
            choices: vec!["Sol".into(), "Luna".into()],
        });
        app.view.remote_threads.insert(0, remote);
        app.view.can_steer = true;
        let mut send = |text: &str, intent| {
            app.draft = text.into();
            app.submit_chat(intent);
            let command = commands.try_recv().unwrap();
            let (_, _, _, action): (u64, String, String, Action) =
                serde_json::from_str(command.split_once("/on-host ").unwrap().1).unwrap();
            let id = app.submissions.next;
            app.observe_submission(&View { composer_receipts: vec![(id, true, String::new())], ..View::default() });
            action
        };
        assert!(matches!(send("Review the logs", Intent::Queue), Action::Queue(text) if text == "Review the logs"));
        assert!(matches!(send("Use Celsius", Intent::Steer), Action::Steer(text) if text == "Use Celsius"));
        assert!(matches!(send("2", Intent::Queue), Action::Queue(text) if text == "2"));
        assert!(matches!(send("2", Intent::Steer), Action::Answer(19, value) if value == 1));
    }

    #[test]
    fn remote_send_does_not_block_another_chat_and_batched_receipts_reach_both() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let root = tempfile::tempdir().unwrap();
        let mut app = Desktop::new(&cc, root.path().into(), tx, rx, preview, Accent::Blue);
        app.view.remote_threads.insert(0, watched_chat());
        app.draft = "Remote draft".into();
        app.submit_chat(Intent::Send);
        assert!(commands.try_recv().unwrap().contains("/on-host"));
        assert!(app.awaiting_submission());
        assert!(app.submissions.remote_notice[&0].contains("Office PC"));
        app.view.state.chat_id = 1;
        assert!(!app.awaiting_submission());
        assert!(app.any_submission_pending());
        app.draft = "Local draft".into();
        app.submit_chat(Intent::Send);
        assert_eq!(commands.try_recv().unwrap(), "/ui-submit 2 1 Local draft");
        app.draft = "New local draft".into();
        app.observe_submission(&View {
            composer_receipts: vec![(2, true, String::new()), (1, false, "Remote offline".into())],
            ..View::default()
        });
        assert!(!app.any_submission_pending());
        assert_eq!(app.draft, "New local draft");
        assert_eq!(app.drafts_by_thread[&0], "Remote draft");
        assert_eq!(app.submissions.remote_notice[&0], "Remote offline");
    }

    #[test]
    fn enter_and_control_enter_swap_steering_and_queueing() {
        let prefs = crate::state::Preferences::default();
        let swapped = crate::state::Preferences { enter_steers: false, ..prefs.clone() };
        let ctx = egui::Context::default();
        for (prefs, active, plain, modifiers, expected) in [
            (&prefs, true, true, egui::Modifiers::NONE, Some(true)),
            (&prefs, true, true, egui::Modifiers::COMMAND, Some(false)),
            (&swapped, true, true, egui::Modifiers::NONE, Some(false)),
            (&swapped, true, true, egui::Modifiers::COMMAND, Some(true)),
            (&prefs, false, true, egui::Modifiers::NONE, Some(false)),
            (&prefs, true, false, egui::Modifiers::NONE, Some(false)),
            (&prefs, true, true, egui::Modifiers::SHIFT, None),
        ] {
            let _ = ctx.run(egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers,
                }],
                ..Default::default()
            }, |ctx| {
                assert_eq!(ctx.input_mut(|input| composer_enter(input, active, plain, prefs)), expected);
            });
        }
    }

    #[test]
    fn numbered_composer_reply_targets_only_the_visible_question() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let root = tempfile::tempdir().unwrap();
        let mut app = Desktop::new(&cc, root.path().into(), tx, rx, preview, Accent::Blue);
        let chat = app.view.state.chat_id;
        let question = crate::state::ChatQuestion { id: 19, row: 0, model: "lead".into(), prompt: "Which model?".into(),
            choices: vec!["Sol".into(), "Luna".into()] };
        app.view.state.thread.questions.push(question.clone());
        app.view.can_steer = true;
        app.view.state.preferences.enhancement_workflows = true;
        app.draft = "2".into();
        app.submit_chat(Intent::Steer);
        let id = app.submissions.next;
        assert_eq!(commands.try_recv().unwrap(), format!("/ui-submit {id} {chat} /answer-question {chat} 19 1"));
        app.observe_submission(&View { composer_receipts: vec![(id, true, String::new())], ..View::default() });
        app.view.state.thread.questions.push(crate::state::ChatQuestion { id: 20, ..question });
        app.draft = "1".into();
        app.submit_chat(Intent::Send);
        assert!(commands.try_recv().is_err());
        assert_eq!(app.draft, "1");
    }

    #[test]
    fn busy_chat_routes_plain_followups_and_respects_explicit_commands() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let root = tempfile::tempdir().unwrap();
        let mut app = Desktop::new(&cc, root.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Chat;
        for (busy, enhanced, follow, draft, expected) in [
            (true, true, true, "Check the units", "/follow-up Check the units"),
            (true, true, false, "Check the units", "/queue add Check the units"),
            (true, true, true, "/steer Use Celsius", "/steer Use Celsius"),
            (true, true, true, "/queue add Tomorrow", "/queue add Tomorrow"),
            (true, false, true, "Use Celsius", "/steer Use Celsius"),
            (false, true, false, "Estimate distance", "Estimate distance"),
        ] {
            app.view.can_steer = busy;
            app.view.state.preferences.enhancement_workflows = enhanced;
            app.draft = draft.into();
            app.submit_chat(if follow { Intent::Steer } else { Intent::Send });
            let id = app.submissions.next;
            assert_eq!(commands.try_recv().unwrap(), format!("/ui-submit {id} 0 {expected}"));
            app.observe_submission(&View { composer_receipts: vec![(id, true, String::new())], ..View::default() });
        }
        app.view.can_steer = true;
        app.view.state.preferences.enhancement_workflows = true;
        let project = root.path().to_owned();
        app.view.state.thread.project = Some(project.clone());
        app.view.state.project_notes.insert(project, vec![crate::state::Attachment {
            path: "Requirements.md".into(), text: "Use Celsius".into(),
        }]);
        app.draft = "Apply the project requirements".into();
        app.submit_chat(Intent::Steer);
        let id = app.submissions.next;
        assert_eq!(commands.try_recv().unwrap(), format!("/ui-submit {id} 0 /queue add Apply the project requirements"));
        app.observe_submission(&View { composer_receipts: vec![(id, true, String::new())], ..View::default() });

        app.attach_text("Units.md".into(), "Use Celsius".into());
        app.draft = "Check this note".into();
        app.submit_chat(Intent::Send);
        let command = commands.try_recv().unwrap();
        let (_, payload) = command.split_once("/send-pastes ").unwrap();
        let submission: Submission = serde_json::from_str(payload).unwrap();
        assert_eq!(submission.prompt, "Check this note");
        assert_eq!(submission.names, ["Units.md"]);
        assert_eq!(submission.pastes, ["Use Celsius"]);
    }

    #[test]
    fn rejection_restores_the_exact_draft_and_attachments_to_their_chat() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let root = tempfile::tempdir().unwrap();
        let mut app = Desktop::new(&cc, root.path().into(), tx, rx, preview, Accent::Blue);
        app.draft = "  First line\nsecond line  ".into();
        app.image_drafts
            .push(("sample.png".into(), vec![10, 20], None));
        app.submit_chat(Intent::Send);
        assert!(
            commands
                .try_recv()
                .unwrap()
                .starts_with("/ui-submit 1 0 /send-images ")
        );
        app.observe_submission(&View {
            composer_receipts: vec![(44, false, String::new())],
            ..View::default()
        });
        assert!(app.awaiting_submission());
        app.drafts_by_thread.insert(0, "Typed meanwhile".into());
        app.view.state.chat_id = 1;
        app.draft = "Unrelated draft".into();
        app.observe_submission(&View {
            composer_receipts: vec![(1, false, String::new())],
            ..View::default()
        });
        assert_eq!(
            app.drafts_by_thread[&0],
            "  First line\nsecond line  \nTyped meanwhile"
        );
        assert_eq!(app.images_by_thread[&0][0].1, [10, 20]);
        assert_eq!(app.draft, "Unrelated draft");
        app.submit_chat(Intent::Send);
        assert_eq!(
            commands.try_recv().unwrap(),
            "/ui-submit 2 1 Unrelated draft"
        );
        app.draft = "Next draft".into();
        app.observe_submission(&View {
            composer_receipts: vec![(2, true, String::new())],
            ..View::default()
        });
        assert_eq!(app.draft, "Next draft");
        assert!(!app.awaiting_submission());
    }

    #[test]
    fn local_and_channel_errors_keep_the_draft() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx);
        let (tx, commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let root = tempfile::tempdir().unwrap();
        let mut app = Desktop::new(&cc, root.path().into(), tx, rx, preview, Accent::Blue);
        for draft in ["/preview missing.html", "Please keep this draft"] {
            app.draft = draft.into();
            if draft.starts_with('/') {
                app.submit_chat(Intent::Send);
                assert_eq!(app.draft, draft);
                assert!(!app.awaiting_submission());
                continue;
            }
            drop(commands);
            app.submit_chat(Intent::Send);
            assert_eq!(app.draft, draft);
            assert!(!app.awaiting_submission());
            break;
        }
    }
}
