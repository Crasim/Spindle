use super::*;
use crate::recovery::{Mode, Preview};
use std::sync::mpsc;

pub(super) struct Recovery {
    chat: u64,
    row: usize,
    mode: Mode,
    pending: Option<mpsc::Receiver<anyhow::Result<Preview>>>,
    result: Option<anyhow::Result<Preview>>,
}
fn prompt(state: &crate::state::State, i: usize) -> bool {
    i % 2 == 0 && !state.thread.tool_results.contains(&i) && state.history[i].is_user()
}
impl Desktop {
    pub(super) fn begin_recovery(&mut self, at: Option<usize>) {
        let s = &self.view.state;
        let Some(row) = (0..at.map_or(s.history.len(), |r| (r + 1).min(s.history.len())))
            .rev()
            .find(|i| prompt(s, *i))
        else {
            self.notice = "Choose a conversation with a user message.".into();
            return;
        };
        self.recovery = Some(Recovery {
            chat: s.chat_id,
            row,
            mode: if at.is_some() {
                Mode::Files
            } else {
                Mode::Conversation
            },
            pending: None,
            result: None,
        });
    }
    pub(super) fn recovery_panel(&mut self, ui: &mut egui::Ui) {
        let Some(mut r) = self.recovery.take() else {
            return;
        };
        let s = &self.view.state;
        if s.chat_id != r.chat || r.row >= s.history.len() || !prompt(s, r.row) {
            self.notice = "Conversation changed. Reopen recovery.".into();
            return;
        }
        let mut close = false;
        let mut command = None;
        if panel_header(ui, "Recover from a message", "Cancel") {
            return;
        }
        ui.weak("Choose a point just before a request. Conversation recovery opens a new branch. File recovery changes the shared project and its sandbox copy.");
        ui.weak("Only checkpointed project edits are covered. Shell changes, untracked files and external actions like sent email stay as they are.");
        let prev = (r.row, r.mode);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(r.row > 0, egui::Button::new("← Earlier"))
                .clicked()
                && let Some(i) = (0..r.row).rev().find(|i| prompt(s, *i))
            {
                r.row = i;
            }
            ui.strong(format!("Message {}", r.row + 1));
            if ui
                .add_enabled(r.row + 2 < s.history.len(), egui::Button::new("Later →"))
                .clicked()
                && let Some(i) = (r.row + 1..s.history.len()).find(|i| prompt(s, *i))
            {
                r.row = i;
            }
        });
        ui.label(
            s.history[r.row]
                .content
                .chars()
                .take(280)
                .collect::<String>(),
        );
        ui.horizontal_wrapped(|ui| {
            for (mode, name) in [
                (Mode::Conversation, "Conversation only"),
                (Mode::Files, "Tracked files only"),
                (Mode::Both, "Both"),
            ] {
                ui.selectable_value(&mut r.mode, mode, name);
            }
        });
        if prev != (r.row, r.mode) {
            r.result = None;
            r.pending = None;
        }
        if ui
            .add_enabled(r.pending.is_none(), egui::Button::new("Preview recovery"))
            .clicked()
        {
            let (tx, rx) = mpsc::channel();
            let (state, row, mode) = (s.clone(), r.row, r.mode);
            r.result = None;
            r.pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(crate::recovery::preview(&state, row, mode));
            });
        }
        if let Some(rx) = &r.pending {
            match rx.try_recv() {
                Ok(result) => {
                    r.pending = None;
                    r.result = Some(result);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(80));
                }
                Err(_) => {
                    r.pending = None;
                    ui.label("Preview interrupted. Try again.");
                }
            }
        }
        match &r.result {
            Some(Err(e)) => {
                ui.label(format!("{e:#}"));
            }
            Some(Ok(plan)) => {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let action = match r.mode {
                        Mode::Conversation => "Open recovered branch",
                        Mode::Files => "Restore tracked files",
                        Mode::Both => "Restore files and open branch",
                    };
                    if ui
                        .add_enabled(!self.view.working_in(r.chat), egui::Button::new(action))
                        .clicked()
                    {
                        command = Some(format!(
                            "/recover {}",
                            serde_json::to_string(&plan.ticket).unwrap()
                        ));
                        close = true;
                    }
                    ui.weak(format!("{} file changes", plan.diffs.len()));
                });
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.strong("Branch summary");
                    ui.label(&plan.summary);
                    for d in &plan.diffs {
                        ui.separator();
                        ui.monospace(d);
                    }
                });
            }
            None => {}
        }
        if !close {
            self.recovery = Some(r);
        }
        if let Some(cmd) = command {
            self.send(cmd);
        }
    }
}
