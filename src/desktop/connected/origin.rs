//! Navigate from a saved copy to its exact live source. The native session ID
//! stays in memory, separate from the command channel and sync metadata.
use super::{Action, Library, Panel, Tx, egui, issue, label, libraries};
use crate::state::State;

pub(super) struct Lookup {
    kind: &'static str,
    sid: String,
    before: std::sync::Weak<libraries::Index>,
}

enum Origin<'a> {
    Import(&'static str, &'a str),
    Branch(&'a str),
}

fn local_key(lib: &Library, kind: &str, sid: &str) -> Option<String> {
    if !lib.enabled.contains(kind) {
        return None;
    }
    lib.index
        .entries
        .values()
        .find(|s| s.host.is_empty() && s.kind == kind && s.sid == sid)
        .map(|s| s.key.clone())
}

fn origin(state: &State) -> Option<Origin<'_>> {
    let (kind, sid) = state.thread.imported_from.as_deref()?.split_once(':')?;
    if kind.starts_with("branch-") {
        let lib = &state.libraries;
        let (key, _) = lib
            .branches
            .iter()
            .find(|(_, (id, _))| *id == state.chat_id)?;
        return lib.session(key).map(|_| Origin::Branch(key));
    }
    if cfg!(target_os = "android") || sid.is_empty() {
        return None;
    }
    let (kind, _) = libraries::SOURCES.into_iter().find(|(k, _)| *k == kind)?;
    Some(Origin::Import(kind, sid))
}

impl Panel {
    pub(in crate::desktop) fn source_button(
        &mut self,
        ui: &mut egui::Ui,
        state: &State,
        tx: &Tx,
        compact: bool,
    ) -> bool {
        let Some(source) = origin(state) else {
            return false;
        };
        let lib = &state.libraries;
        let (what, action, help) = match source {
            Origin::Import(kind, _) if !lib.enabled.contains(kind) => (
                "Saved copy",
                format!("Connect {}", label(kind)),
                "View the original in Connected chats. This enables the local library. Connected send stays off.",
            ),
            Origin::Import(..) => (
                "Saved copy",
                "Open source".into(),
                "Open the latest local conversation. This imported copy stays separate.",
            ),
            Origin::Branch(_) => (
                "Branch",
                "Open source".into(),
                "Open the latest connected conversation. Your branch stays separate.",
            ),
        };
        let enabled = !lib.branching && lib.sending.is_none();
        if let Origin::Import(kind, sid) = source {
            let id = state.chat_id;
            let following = lib.followed.get(&id).is_some_and(|s| s.split_once(':') == Some((kind,sid)));
            let name = label(kind);
            let status = lib.follow_status.get(&id);
            let title = if !following {
                format!("{name} · Saved copy")
            } else if status.is_some_and(|s| s.warning.is_some()) {
                format!("{name} · Check source")
            } else if let Some(s) = status {
                format!("{name} · Checked {}", super::when(s.checked))
            } else { format!("{name} · Checking…") };
            let mut open = false;
            ui.menu_button(if compact { if following { name } else { "Saved copy" } } else { &title }, |ui| {
                ui.set_max_width(305.);
                ui.strong(&title);
                if let Some(warn) = status.and_then(|s|s.warning.as_ref()) {
                    ui.colored_label(ui.visuals().warn_fg_color, warn);
                }
                ui.label("Device sync shares this saved chat. To include new messages from the original, follow it on this computer.");
                ui.weak("Only matching history is extended. Edits and branches stay separate. Normal device sync applies.");
                if following {
                    if ui.button("Check now").clicked() {
                        issue(tx, Action::Follow(id, true));
                        ui.close_menu();
                    }
                }
                if ui.button(if following { "Stop following".into() } else { format!("Follow {name} in this chat") }).clicked() {
                    issue(tx, Action::Follow(id, !following));
                    ui.close_menu();
                }
                ui.separator();
                if ui.add_enabled(enabled, egui::Button::new(action)).on_hover_text(help).clicked() {
                    open = true;
                    ui.close_menu();
                }
            });
            if open { self.open_origin(source, lib, id, tx); }
            return open;
        }
        let clicked = if compact {
            ui.menu_button(what, |ui| {
                ui.set_max_width(235.);
                ui.label(help);
                let clicked = ui.add_enabled(enabled, egui::Button::new(action)).clicked();
                if clicked {
                    ui.close_menu();
                }
                clicked
            })
            .inner
            .unwrap_or(false)
        } else {
            ui.add_enabled(enabled, egui::Button::new(format!("{what} · {action}")))
                .on_hover_text(help)
                .clicked()
        };
        if clicked {
            self.open_origin(source, lib, state.chat_id, tx);
        }
        clicked
    }

    fn open_origin(&mut self, source: Origin<'_>, lib: &Library, chat: u64, tx: &Tx) {
        match source {
            Origin::Branch(key) => self.select(key.to_owned(), tx),
            Origin::Import(kind, sid) => {
                if let Some(key) = local_key(lib, kind, sid) {
                    self.select(key, tx);
                } else {
                    self.select(String::new(), tx);
                    if !lib.enabled.contains(kind) {
                        issue(tx, Action::Source(kind.into(), true));
                    }
                    issue(tx, Action::Locate(kind.into(), sid.to_owned()));
                    self.origin = Some(Lookup {
                        kind,
                        sid: sid.to_owned(),
                        before: std::sync::Arc::downgrade(&lib.index),
                    });
                }
            }
        }
        self.copy = Some(chat);
    }

    pub(super) fn resolve_origin(&mut self, lib: &Library, tx: &Tx) {
        let Some(lookup) = &self.origin else { return };
        if let Some(key) = local_key(lib, lookup.kind, &lookup.sid) {
            let copy = self.copy;
            self.select(key, tx);
            self.copy = copy;
        }
    }

    pub(super) fn origin_status(&self, ui: &mut egui::Ui, lib: &Library) {
        let Some(lookup) = &self.origin else { return };
        let name = label(lookup.kind);
        if lib.error.is_some() || lib.index.errors.contains_key(lookup.kind) {
            return;
        }
        if lookup.before.as_ptr() == std::sync::Arc::as_ptr(&lib.index) {
            ui.weak(format!("Looking for the original {name} conversation…"));
        } else {
            ui.weak(format!("No matching {name} session on this device. Check the computer that created the conversation. Your copy is intact."));
        }
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use crate::libraries::{Controller, Session};
    use std::sync::Arc;

    #[test]
    fn follow_import_waits_for_exact_local_session_and_preserves_the_copy() {
        for kind in ["codex", "claude-code", "opencode", "hermes"] {
            let mut state = State::default();
            let mut controller = Controller::default();
            let mut panel = Panel::default();
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            state.thread.imported_from = Some(format!("{kind}:test-session"));
            state
                .history
                .push(crate::ollama::Message::new("user", "Earlier work"));
            let original = state.chat_id;
            panel.open_origin(origin(&state).unwrap(), &state.libraries, original, &tx);
            while let Ok(command) = rx.try_recv() {
                assert!(!command.contains("test-session"));
                controller
                    .command(&mut state, command.strip_prefix("/library ").unwrap(), &[])
                    .unwrap();
            }
            assert_eq!(
                state.libraries.enabled.iter().cloned().collect::<Vec<_>>(),
                [kind]
            );
            assert!(
                state.libraries.connected_send.is_empty() && state.libraries.sync_all.is_empty()
            );
            let mut index = libraries::Index::default();
            let row = |key: &str, kind: &str, sid: &str| Session {
                key: key.into(),
                kind: kind.into(),
                sid: sid.into(),
                title: "Same title".into(),
                ..Default::default()
            };
            index
                .entries
                .insert("a".into(), row("a", kind, "different"));
            index
                .entries
                .insert("b".into(), row("b", "other", "test-session"));
            state.libraries.index = Arc::new(index);
            panel.resolve_origin(&state.libraries, &tx);
            assert!(panel.selected.is_empty());
            let mut index = libraries::Index::default();
            index
                .entries
                .insert("exact".into(), row("exact", kind, "test-session"));
            state.libraries.index = Arc::new(index);
            panel.resolve_origin(&state.libraries, &tx);
            assert_eq!(panel.selected, "exact");
            assert_eq!(panel.copy, Some(original));
            assert_eq!(state.chat_id, original);
            assert_eq!(state.history[0].content, "Earlier work");
            panel.select("unrelated".into(), &tx);
            assert!(panel.copy.is_none() && panel.origin.is_none());
        }
    }
}
