use super::*;
use crate::threads::Action;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct MessageEditors(BTreeMap<u64, Edit>);

pub(super) enum MessageAction {
    Copied,
    Read,
}

// Results are stored as user rows. Retry only the actual preceding prompt,
// never a tool result, a slash command or an earlier unrelated prompt.
fn retry_prompt(state: &crate::state::State, reply: usize) -> Option<usize> {
    let index = (0..reply)
        .rev()
        .find(|i| state.history[*i].is_user() && !state.thread.tool_results.contains(i))?;
    let prompt = state.history[index].content.trim();
    (!prompt.is_empty() && !prompt.starts_with('/')).then_some(index)
}

struct Edit {
    index: usize,
    original: String,
    draft: String,
    focus: bool,
    pending: bool,
    error: String,
}

impl MessageEditors {
    pub(super) fn has_unsaved_work(&self) -> bool {
        self.0.values().any(|edit| edit.pending || edit.draft != edit.original)
    }

    pub(super) fn editing_row(&self, thread: u64) -> Option<usize> {
        self.0.get(&thread).map(|edit| edit.index)
    }

    pub fn observe(&mut self, view: &View) {
        self.0.retain(|&thread, e| {
            let Some(_) = view
                .state
                .thread_data(thread)
                .and_then(|(_, h)| h.get(e.index))
            else {
                return false;
            };
            if e.pending {
                if thread != view.state.chat_id
                    && view.notice
                        == format!("Thread #{thread} · Edited prompt sent as a new version")
                {
                    return false;
                }
                if view
                    .notice
                    .starts_with(&format!("Error: Thread #{thread}:"))
                {
                    e.error.clone_from(&view.notice);
                    e.pending = false;
                }
            }
            true
        });
    }

    pub(super) fn actions(
        &mut self,
        ui: &mut egui::Ui,
        state: &crate::state::State,
        index: usize,
        tx: &UnboundedSender<String>,
        can_retry: bool,
        can_read: bool,
    ) -> Option<MessageAction> {
        use composer_tools::tool_row;
        let thread = state.chat_id;
        let id = ui.make_persistent_id("message-actions");
        let open = ui.memory(|mem| mem.is_popup_open(id));
        let button = small_control(ui, Icon::More, "Message actions", open);
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::new(("message-menu", thread, index)), button.rect)
        });
        if button.clicked() {
            ui.memory_mut(|mem| mem.toggle_popup(id));
        } else if !open {
            return None;
        }

        let msg = &state.history[index];
        let user = msg.is_user();
        let reply = !user && !msg.content.trim().is_empty();
        let turn = state.thread.turns.get(&index);
        conversation_ui::popup(ui, id, &button, 208., |ui| {
            if tool_row(ui, Icon::Copy, "Copy message") {
                ui.ctx().copy_text(msg.content.clone());
                return Some(MessageAction::Copied);
            }
            if user && !self.0.contains_key(&thread) && tool_row(ui, Icon::Rename, "Edit message") {
                self.0.insert(
                    thread,
                    Edit {
                        index,
                        original: msg.content.clone(),
                        draft: msg.content.clone(),
                        focus: true,
                        pending: false,
                        error: String::new(),
                    },
                );
            }
            if reply && can_read && tool_row(ui, Icon::Speaker, "Read aloud") {
                return Some(MessageAction::Read);
            }
            let send = |action| {
                let json = serde_json::to_string(&action).expect("Thread action serializes");
                let _ = tx.send(format!("/thread {thread} {json}"));
            };
            if !user
                && can_retry
                && !self.0.contains_key(&thread)
                && !turn.is_some_and(tool_activity::is_step)
                && let Some(prompt) = retry_prompt(state, index)
                && tool_row(ui, Icon::Reload, "Retry in new version")
            {
                let original = state.history[prompt].content.clone();
                send(Action::Resend {
                    index: prompt,
                    replacement: original.clone(),
                    original,
                });
            }
            if reply
                && turn.is_some_and(|t| t.call.is_none())
                && tool_row(ui, Icon::Check, "Verify and repair")
            {
                let _ = tx.send(format!("/verify-response {}", index + 1));
            }
            if tool_row(ui, Icon::Branch, "Branch full chat") {
                send(Action::Branch);
            }
            None
        })
        .flatten()
    }

    pub fn field(
        &mut self,
        ui: &mut egui::Ui,
        thread: u64,
        index: usize,
        current: &str,
        tx: &UnboundedSender<String>,
        ime: &mut android_ime::ComposerIme,
    ) -> bool {
        let Some(e) = self.0.get_mut(&thread).filter(|e| e.index == index) else {
            return false;
        };
        let id = ui.make_persistent_id(("edit-message", thread, index));
        egui::ScrollArea::vertical()
            .id_salt(id.with("scroll"))
            .max_height(260.)
            .show(ui, |ui| {
                let response = ime.multiline(ui, id, &mut e.draft, |field| {
                    field
                        .interactive(!e.pending)
                        .desired_width(f32::INFINITY)
                        .desired_rows(3)
                });
                if std::mem::take(&mut e.focus) {
                    response.request_focus();
                }
            });
        ui.weak("Send keeps both versions in this conversation.");
        let conflict = current != e.original;
        if conflict {
            ui.label(
                "This message changed elsewhere. Cancel and reopen the editor to use the new text.",
            );
        }
        let cancel = ui
            .horizontal(|ui| {
                if ui
                    .add_enabled(
                        !e.draft.trim().is_empty() && !conflict && !e.pending,
                        egui::Button::new(Text::new("Send").strong()),
                    )
                    .on_hover_text("Send the edited prompt with only the conversation before it")
                    .clicked()
                {
                    let action = Action::Resend {
                        index,
                        original: e.original.clone(),
                        replacement: e.draft.clone(),
                    };
                    e.pending = tx
                        .send(format!(
                            "/thread {thread} {}",
                            serde_json::to_string(&action).expect("Message edit serializes")
                        ))
                        .is_ok();
                    if !e.pending {
                        e.error =
                            "Session engine is unavailable. Copy your draft before closing.".into();
                    }
                }
                ui.add_enabled(!e.pending, egui::Button::new("Cancel"))
                    .clicked()
            })
            .inner;
        if !e.error.is_empty() {
            ui.colored_label(accent(), &e.error);
        }
        if cancel {
            self.0.remove(&thread);
        }
        true
    }
}

pub(super) fn versions(
    ui: &mut egui::Ui,
    state: &crate::state::State,
    index: usize,
    tx: &UnboundedSender<String>,
) {
    let chat = state.chat_id;
    let alternatives = crate::sync::adapter::prompt_choices(state, chat, index);
    let marker = state.thread.prompt_versions.get(&index).or_else(|| {
        alternatives
            .iter()
            .flatten()
            .find_map(|branch| branch.prompt_versions.get(&index))
    });
    let mut versions = Vec::new();
    if let Some(version) = marker {
        let mut ids = state.prompt_versions(&version.group);
        if !ids.contains(&chat) {
            ids.insert(0, chat);
        }
        for id in ids {
            let branches = crate::sync::adapter::prompt_choices(state, id, index);
            if branches.is_empty() {
                versions.push((id, None));
            } else {
                versions.extend(branches.into_iter().map(|branch| (id, branch)));
            }
        }
    } else {
        versions.extend(alternatives.into_iter().map(|branch| (chat, branch)));
    }
    let Some(current) = versions
        .iter()
        .position(|(id, branch)| *id == chat && branch.is_none())
    else {
        return;
    };
    if versions.len() < 2 {
        return;
    }
    ui.horizontal(|ui| {
        let previous = current.checked_sub(1).and_then(|i| versions.get(i));
        let next = versions.get(current + 1);
        for (label, hint, target) in [
            ("‹", "Previous version", previous),
            ("›", "Next version", next),
        ] {
            if label == "›" {
                ui.weak(format!("{}/{}", current + 1, versions.len()));
            }
            if ui
                .add_enabled(target.is_some(), egui::Button::new(label).small())
                .on_hover_text(hint)
                .clicked()
                && let Some((id, branch)) = target
            {
                let command = if let Some(branch) = branch {
                    if *id != chat {
                        let _ = tx.send(format!("/open {id}"));
                    }
                    format!("/branch version {id} {}", branch.id)
                } else {
                    format!("/open {id}")
                };
                let _ = tx.send(command);
            }
        }
    });
}
