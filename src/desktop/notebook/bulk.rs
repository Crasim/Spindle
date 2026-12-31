use super::{ComposerIme, Library, NoteCard, Notebook, Path, PathBuf, egui, mpsc, notebook};
use crate::desktop::paste::Draft;
use crate::{
    notebook::trash::{self, Stamp},
    pastes,
    state::State,
};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Selection {
    pub active: bool,
    pub trash: bool,
    pub paths: BTreeSet<PathBuf>,
    anchor: Option<PathBuf>,
    confirm: bool,
    picker: Option<String>,
    pub attach_to: Option<u64>,
    pending: Option<mpsc::Receiver<String>>,
}

impl Selection {
    pub fn reset(&mut self) {
        self.active = false;
        self.paths.clear();
        self.anchor = None;
        self.confirm = false;
        self.picker = None;
        self.attach_to = None;
    }

    pub fn moving(&self) -> bool {
        self.pending.is_some()
    }

    pub fn toggle(&mut self, path: &Path, range: bool, cards: &[&NoteCard]) {
        self.active = true;
        if range
            && let Some(from) = self.anchor.as_deref()
            && let Some(a) = cards.iter().position(|c| c.path == from)
            && let Some(b) = cards.iter().position(|c| c.path == path)
        {
            self.paths
                .extend(cards[a.min(b)..=a.max(b)].iter().map(|c| c.path.clone()));
        } else if !self.paths.remove(path) {
            self.paths.insert(path.to_owned());
        }
        self.anchor = Some(path.to_owned());
    }
}

impl Notebook {
    pub(super) fn poll_moves(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(rx) = self.bulk.pending.as_ref() else {
            return false;
        };
        self.status = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => {
                "The move stopped. Check Notes and Trash.".into()
            }
            Err(mpsc::TryRecvError::Empty) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Moving notes…");
                });
                return true;
            }
        };
        self.bulk.pending = None;
        self.activity.invalidate();
        self.refresh(ui.ctx());
        false
    }

    fn move_notes(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        selected: BTreeMap<PathBuf, Option<Stamp>>,
    ) {
        let (tx, rx) = mpsc::channel();
        self.bulk.pending = Some(rx);
        let root = root.to_owned();
        let library = self.library;
        let restore = self.bulk.trash;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let batch = chrono::Utc::now()
                .format("removed-%Y%m%dT%H%M%S%.9fZ")
                .to_string();
            let mut done = 0;
            let mut error = None;
            let total = selected.len();
            if library.root().is_ok_and(|r| r == root) {
                for (path, stamp) in selected {
                    let result = stamp
                        .context("Refresh this note")
                        .and_then(|stamp| trash::move_one(&root, &path, stamp, restore, &batch));
                    match result {
                        Ok(()) => done += 1,
                        Err(e) if error.is_none() => {
                            error = Some(format!("{} · {e:#}", path.display()))
                        }
                        Err(_) => {}
                    }
                }
            } else {
                error = Some("The library changed. Refresh notes first.".into());
            }
            let action = if restore {
                "Restored"
            } else {
                "Moved to Trash"
            };
            let mut result = format!("{action} · {done} of {total}");
            if let Some(error) = error {
                result.push_str(&format!(". {error}"));
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// True when a subview owns the rest of the notes pane.
    pub(super) fn bulk_controls(
        &mut self,
        ui: &mut egui::Ui,
        root: &Path,
        ime: &mut ComposerIme,
        state: &State,
    ) -> bool {
        let b = &mut self.bulk;
        let n = b.paths.len();
        if b.confirm {
            ui.strong(format!("Move {n} selected notes to Trash?"));
            ui.label(if self.library == Library::Obsidian {
                "This moves the original Markdown files inside your Obsidian vault. Vault sync may propagate the move."
            } else {
                "You can restore these notes from Trash. Existing copies attached to chats or projects will stay there."
            });
            egui::ScrollArea::vertical()
                .max_height(150.)
                .show(ui, |ui| {
                    for path in b.paths.iter().take(20) {
                        ui.label(path.to_string_lossy());
                    }
                    if n > 20 {
                        ui.weak(format!("… and {} more", n - 20));
                    }
                });
            let confirm = ui
                .horizontal_wrapped(|ui| {
                    if ui.button("Cancel").clicked() {
                        b.confirm = false;
                    }
                    ui.button("Move to Trash").clicked()
                })
                .inner;
            if confirm {
                let selected = self
                    .files
                    .iter()
                    .filter(|c| b.paths.contains(&c.path))
                    .map(|c| (c.path.clone(), c.stamp))
                    .collect();
                self.move_notes(ui.ctx(), root, selected);
            }
            return true;
        }
        if let Some(filter) = &mut b.picker {
            ui.strong(format!("Attach {n} notes to a conversation"));
            ui.weak("Adds saved copies to the draft. If slots run out, the notes go into one Markdown file. Nothing is sent until you send the message.");
            if ui.button("Back to selection").clicked() {
                b.picker = None;
                return true;
            }
            if ui
                .button(format!(
                    "Current chat · {}",
                    state.thread.label(&state.history)
                ))
                .clicked()
            {
                b.attach_to = Some(state.chat_id);
            }
            ime.field(ui, "note-target", filter, Default::default(), |field| {
                field
                    .hint_text("Find another conversation")
                    .desired_width(f32::INFINITY)
            });
            let query = filter.to_lowercase();
            egui::ScrollArea::vertical()
                .id_salt("note-chat-targets")
                .show(ui, |ui| {
                    for (&id, chat) in state.chats.iter().rev() {
                        if chat.thread.archived || id == state.chat_id {
                            continue;
                        }
                        let title = chat.thread.label(&chat.history);
                        if title.to_lowercase().contains(&query)
                            && ui
                                .push_id(id, |ui| ui.button(format!("{title} · #{id}")).clicked())
                                .inner
                        {
                            b.attach_to = Some(id);
                        }
                    }
                });
            return true;
        }
        let mut mark = None;
        let mut restore = false;
        let mut switch = false;
        ui.horizontal_wrapped(|ui| {
            if !b.active {
                if ui
                    .button(if b.trash { "Back to notes" } else { "Trash" })
                    .clicked()
                {
                    switch = true;
                }
                if ui
                    .add_enabled(!self.files.is_empty(), egui::Button::new("Select"))
                    .clicked()
                {
                    b.active = true;
                }
                return;
            }
            ui.strong(format!("{n} selected"));
            if ui
                .button("Select all")
                .on_hover_text("All notes matching this filter")
                .clicked()
            {
                let query = self.filter.to_lowercase();
                b.paths = self
                    .files
                    .iter()
                    .filter(|c| c.path.to_string_lossy().to_lowercase().contains(&query))
                    .map(|c| c.path.clone())
                    .collect();
            }
            if ui.button("Clear").clicked() {
                b.paths.clear();
                b.anchor = None;
            }
            if ui.button("Done").clicked() {
                b.reset();
            }
        });
        if switch {
            b.trash = !b.trash;
            self.filter.clear();
            self.status.clear();
            self.refresh(ui.ctx());
            return true;
        }
        if !b.paths.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if b.trash {
                    restore = ui.button("Restore").clicked();
                } else {
                    if ui.button("Attach to…").clicked() {
                        b.picker = Some(String::new());
                    }
                    ui.menu_button("Manage", |ui| {
                        for (label, pin, value) in [
                            ("Pin", true, true),
                            ("Unpin", true, false),
                            ("Mark as read", false, false),
                            ("Mark as unread", false, true),
                        ] {
                            if ui.button(label).clicked() {
                                mark = Some((pin, value));
                                ui.close_menu();
                            }
                        }
                    });
                    if ui.button("Remove…").clicked() {
                        b.confirm = true;
                    }
                }
            });
        }
        if mark.is_some() || restore {
            let selected = self
                .files
                .iter()
                .filter(|c| b.paths.contains(&c.path))
                .map(|c| (c.path.clone(), c.stamp))
                .collect();
            if let Some((pin, value)) = mark {
                self.activity
                    .mark_many(self.library, root, &selected, pin, value);
                self.status = format!("Updated {} notes", selected.len());
                b.reset();
            } else {
                self.move_notes(ui.ctx(), root, selected);
            }
            return true;
        }
        false
    }
}

pub(super) fn prepare(
    root: &Path,
    paths: &BTreeSet<PathBuf>,
    existing: &[Draft],
) -> Result<Vec<Draft>> {
    ensure!(!paths.is_empty(), "Select notes first");
    let slots = pastes::MAX_FILES.saturating_sub(existing.len());
    ensure!(
        slots > 0,
        "Remove an attachment first. The draft has no free slots."
    );
    let mut remaining =
        pastes::MAX_BYTES.saturating_sub(existing.iter().map(|d| d.body.len()).sum());
    let mut names: BTreeSet<_> = existing.iter().map(|d| d.name.to_lowercase()).collect();
    let mut unique = |name: String| {
        let mut candidate = name.clone();
        let mut i = 2;
        while !names.insert(candidate.to_lowercase()) {
            candidate = format!("{i}-{name}");
            i += 1;
        }
        candidate
    };
    let mut drafts = Vec::new();
    let mut combined = String::new();
    for path in paths {
        let body = notebook::read(root, path)
            .with_context(|| format!("Couldn't attach {}", path.display()))?;
        if paths.len() > slots {
            let header = format!("\n\n# {}\n\n", path.display());
            remaining = remaining
                .checked_sub(header.len() + body.len())
                .context("Notes exceed the 16 MiB draft limit. Select fewer notes.")?;
            combined.push_str(&header);
            combined.push_str(&body);
        } else {
            remaining = remaining
                .checked_sub(body.len())
                .context("Notes exceed the 16 MiB draft limit. Select fewer notes.")?;
            drafts.push(Draft {
                name: unique(path.file_name().unwrap().to_string_lossy().into_owned()),
                body,
            });
        }
    }
    if !combined.is_empty() {
        drafts.push(Draft {
            name: unique("Selected notes.md".into()),
            body: combined,
        });
    }
    Ok(drafts)
}

impl crate::desktop::Desktop {
    pub(super) fn attach_notes(
        &mut self,
        chat: u64,
        root: &Path,
        paths: &BTreeSet<PathBuf>,
    ) -> Result<()> {
        ensure!(
            self.view.state.thread_data(chat).is_some(),
            "Conversation no longer available"
        );
        let additions = prepare(
            root,
            paths,
            self.paste_drafts
                .files
                .get(&chat)
                .map_or(&[], Vec::as_slice),
        )?;
        let count = additions.len();
        self.paste_drafts
            .files
            .entry(chat)
            .or_default()
            .extend(additions);
        self.notice = if count < paths.len() {
            format!("Combined {} notes in one Markdown attachment.", paths.len())
        } else if count == 1 {
            "Attached one note to the draft.".into()
        } else {
            format!("Attached {count} notes to the draft.")
        };
        self.focus = true;
        Ok(())
    }
}
