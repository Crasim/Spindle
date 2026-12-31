use crate::{
    migration::{self, Files, Inventory, Plan, SOURCES},
    state::State,
};
use anyhow::Result;
use eframe::egui;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Arc, mpsc},
};

enum Event {
    Preview(Inventory),
    Files(Files),
    Ready(migration::Ready),
}

#[derive(Default)]
pub(super) struct Import {
    kind: usize,
    path: String,
    sources: Vec<(String, PathBuf)>,
    python: Option<(std::time::Instant, bool)>,
    include_notes: bool,
    book: Option<Arc<Inventory>>,
    groups: BTreeSet<usize>,
    notes: BTreeSet<usize>,
    title: String,
    filter: String,
    folder: String,
    merge: bool,
    files: Option<Files>,
    roots: Vec<PathBuf>,
    path_to_add: String,
    pending: Option<mpsc::Receiver<Result<Event>>>,
    error: String,
}

impl Import {
    fn start(&mut self, run: impl FnOnce() -> Result<Event> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.error.clear();
        std::thread::spawn(move || {
            let _ = tx.send(run());
        });
    }

    fn clear_selection(&mut self) {
        self.groups.clear();
        self.notes.clear();
        self.title.clear();
        self.folder.clear();
        self.roots.clear();
        self.merge = false;
        self.files = None;
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, state: &State, busy: bool) -> Option<String> {
        ui.heading("Bring projects into Spindle");
        ui.weak("Preview offline harnesses or exports. Group chats first, then decide which work folders to copy. Your originals stay in place.");
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Preparing project…");
                    });
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                    return None;
                }
                Err(_) => self.error = "Import worker stopped".into(),
                Ok(Err(e)) => self.error = format!("{e:#}"),
                Ok(Ok(Event::Preview(book))) => self.book = Some(Arc::new(book)),
                Ok(Ok(Event::Files(files))) => self.files = Some(files),
                Ok(Ok(Event::Ready(ready))) => {
                    self.pending = None;
                    match migration::issue(ready) {
                        Ok(command) => {
                            self.clear_selection();
                            return Some(command);
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
            }
            self.pending = None;
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        let Some(book) = self.book.clone() else {
            return self.pick_sources(ui, busy);
        };
        if ui.small_button("Back to sources").clicked() {
            self.book = None;
            self.filter.clear();
            self.clear_selection();
            self.error.clear();
            return None;
        }
        ui.strong("1   Select groups for one project");
        ui.weak("Combine groups from different devices here. For separate projects, import one group at a time.");
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Find a project, harness or chat title"),
        );
        let filter = self.filter.trim().to_lowercase();
        if !self.groups.is_empty() {
            ui.label(format!(
                "Selected groups · {}",
                self.groups
                    .iter()
                    .map(|i| book.groups[*i].name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        for (reason, n) in &book.skipped {
            ui.weak(format!("Skipped {n} · {reason}"));
        }
        let known: BTreeSet<_> = std::iter::once(&state.thread)
            .chain(state.chats.values().map(|c| &c.thread))
            .filter_map(|t| t.imported_from.as_deref())
            .collect();
        egui::ScrollArea::vertical()
            .max_height(260.)
            .id_salt("harness-preview")
            .show(ui, |ui| {
                for (i, g) in book.groups.iter().enumerate() {
                    if !filter.is_empty()
                        && !self.groups.contains(&i)
                        && !g.name.to_lowercase().contains(&filter)
                        && !g.folder.to_lowercase().contains(&filter)
                        && !g.chats.iter().any(|c| {
                            c.title.to_lowercase().contains(&filter)
                                || c.origin.to_lowercase().contains(&filter)
                        })
                    {
                        continue;
                    }
                    ui.push_id(i, |ui| {
                        let mut picked = self.groups.contains(&i);
                        let old = g
                            .chats
                            .iter()
                            .filter(|c| known.contains(c.origin.as_str()))
                            .count();
                        let label = format!(
                            "{}   ·   {} chats   ·   {old} already imported",
                            g.name,
                            g.chats.len()
                        );
                        if ui.checkbox(&mut picked, label).changed() {
                            if picked {
                                self.groups.insert(i);
                                if self.groups.len() == 1 {
                                    self.title = g.name.clone();
                                    self.folder = suggestion(state, &self.title);
                                }
                            } else {
                                self.groups.remove(&i);
                                if self.groups.is_empty() {
                                    self.clear_selection();
                                }
                            }
                        }
                        ui.collapsing(
                            if g.folder.is_empty() {
                                "Review chats"
                            } else {
                                &g.folder
                            },
                            |ui| {
                                for (j, c) in g.chats.iter().enumerate() {
                                    ui.push_id(j, |ui| {
                                        let source = c.origin.split(':').next().unwrap_or_default();
                                        ui.collapsing(
                                            format!(
                                                "{source} · {} · {} messages",
                                                c.title,
                                                c.messages.len()
                                            ),
                                            |ui| {
                                                if !c.model.is_empty() {
                                                    ui.weak(format!(
                                                        "Original model · {}",
                                                        c.model
                                                    ));
                                                }
                                                for m in &c.messages {
                                                    ui.strong(&m.role);
                                                    ui.label(&m.content);
                                                }
                                            },
                                        );
                                    });
                                }
                            },
                        );
                    });
                }
            });
        if self.groups.is_empty() {
            return None;
        }
        ui.strong("2   Choose the project folder");
        if ui
            .checkbox(&mut self.merge, "Add to an existing Spindle project")
            .changed()
        {
            self.folder = if self.merge {
                String::new()
            } else {
                suggestion(state, &self.title)
            };
        }
        if !self.merge {
            ui.label("Project name");
            let suggested = suggestion(state, &self.title);
            if ui.text_edit_singleline(&mut self.title).changed() && self.folder == suggested {
                self.folder = suggestion(state, &self.title);
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.text_edit_singleline(&mut self.folder);
            #[cfg(windows)]
            if ui
                .button(if self.merge {
                    "Choose project…"
                } else {
                    "Choose parent…"
                })
                .clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                self.folder = if self.merge {
                    crate::projects::display_path(&path)
                } else {
                    crate::projects::display_path(&super::project_view::default_folder(
                        &path.to_string_lossy(),
                        &self.title,
                    ))
                };
            }
        });
        ui.strong("3   Collect files (optional)");
        ui.weak("Leave this empty for chats only. Add project folders from this computer or a mounted share. Subfolders are preserved. Different versions get numbered copies.");
        let mut remove = None;
        for (i, path) in self.roots.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::projects::display_path(path));
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.roots.remove(i);
            self.files = None;
        }
        if pick(ui, &mut self.path_to_add, true) {
            self.roots.push(PathBuf::from(self.path_to_add.trim()));
            self.path_to_add.clear();
            self.files = None;
        }
        if !self.roots.is_empty() {
            if let Some(files) = &self.files {
                ui.collapsing(
                    format!(
                        "{} files · {:.1} MiB · {} excluded",
                        files.entries.len(),
                        files.total as f64 / 1048576.,
                        files.skipped
                    ),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("import-files")
                            .max_height(170.)
                            .show_rows(ui, 18., files.entries.len(), |ui, range| {
                                for i in range {
                                    ui.label(files.entries[i].relative.display().to_string());
                                }
                            });
                    },
                );
            } else if ui.button("Preview project files").clicked() {
                let roots = self.roots.clone();
                self.start(move || Files::inspect(&roots).map(Event::Files));
                return None;
            }
        }
        if !book.notes.is_empty() {
            ui.collapsing(format!("{} optional references from all sources",book.notes.len()),|ui|{
                ui.weak("Selected references are saved as plain text. No skills, commands or memories are activated.");
                for (i,n) in book.notes.iter().enumerate(){
                    let mut on=self.notes.contains(&i);
                    if ui.checkbox(&mut on,&n.name).changed(){
                        if on {self.notes.insert(i);}else{self.notes.remove(&i);}
                    }
                    ui.push_id(i,|ui|{ui.collapsing("Review text",|ui|{ui.label(&n.text);});});
                }
            });
        }
        ui.weak("Review for private information before import. Normal workspace sync rules will apply. Existing conversations keep their edits and project.");
        let can_apply = (!self.title.trim().is_empty() || self.merge)
            && !self.folder.trim().is_empty()
            && (self.roots.is_empty() || self.files.is_some());
        let n = self
            .groups
            .iter()
            .map(|i| book.groups[*i].chats.len())
            .sum::<usize>();
        let label = if self.roots.is_empty() && self.notes.is_empty() {
            format!("Import project · {n} chats only")
        } else {
            format!("Import project · {n} chats and selected files")
        };
        if ui
            .add_enabled(can_apply, egui::Button::new(label))
            .clicked()
        {
            let plan = Plan {
                book,
                groups: self.groups.iter().copied().collect(),
                notes: self.notes.iter().copied().collect(),
                name: self.title.trim().into(),
                folder: self.folder.trim().into(),
                existing: self.merge,
                files: self.files.take().unwrap_or_default(),
            };
            self.start(move || plan.prepare().map(Event::Ready));
        }
        None
    }

    fn pick_sources(&mut self, ui: &mut egui::Ui, busy: bool) -> Option<String> {
        ui.horizontal_wrapped(|ui| {
            for (i, (_, kind)) in SOURCES.iter().enumerate() {
                ui.selectable_value(&mut self.kind, i, *kind);
            }
        });
        ui.weak(match SOURCES[self.kind].0 {
            "codex" => "Select a .codex folder or session JSONL.",
            "claude-code" => "Select a .claude folder or session JSONL.",
            "openclaw" => "Select an OpenClaw home with agents/*/sessions or a session JSONL.",
            "opencode" => "Select an OpenCode session export or an offline opencode.db.",
            "open-webui" => "Choose the Open WebUI chat export JSON. Select individual chats to group into a project. For notes or a direct import use Import a file below.",
            "hermes" => "Select a Hermes profile snapshot, offline state.db or session export.",
            "transfer" => {
                "Select a JSON transfer created with spindle_migrate.py. Open it on its own."
            }
            _ => "Select the account export ZIP or conversations JSON.",
        });
        if pick(ui, &mut self.path, false) {
            self.sources
                .push((SOURCES[self.kind].0.into(), PathBuf::from(self.path.trim())));
            self.path.clear();
        }
        let mut remove = None;
        for (i, (k, p)) in self.sources.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{k} · {}", p.display()));
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.sources.remove(i);
        }
        ui.checkbox(
            &mut self.include_notes,
            "Also preview Markdown skills, instructions and memory notes",
        );
        let needs_python=|kind:&str|!matches!(kind,"transfer"|"open-webui");
        if self.sources.iter().any(|(kind, _)| needs_python(kind))
            || (self.sources.is_empty() && needs_python(SOURCES[self.kind].0))
        {
            if self.python.is_none_or(|(time, _)| time.elapsed().as_secs() >= 2) {
                self.python = Some((std::time::Instant::now(), migration::interpreter().is_some()));
            }
            if matches!(self.python, Some((_, false))) {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
                return super::optional_tools::python_setup(ui, busy);
            }
        }
        if ui
            .add_enabled(
                !self.sources.is_empty(),
                egui::Button::new("Preview projects"),
            )
            .clicked()
        {
            let sources = self.sources.clone();
            let notes = self.include_notes;
            self.start(move || migration::inspect(&sources, notes).map(Event::Preview));
        }
        None
    }
}
fn suggestion(state: &State, name: &str) -> String {
    crate::projects::display_path(&super::project_view::default_folder(
        &state.preferences.projects_dir,
        name,
    ))
}
fn pick(ui: &mut egui::Ui, value: &mut String, files: bool) -> bool {
    let mut add = false;
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(value).hint_text("Absolute path"));
        #[cfg(windows)]
        {
            if ui.button("Folder…").clicked()
                && let Some(p) = rfd::FileDialog::new().pick_folder()
            {
                *value = crate::projects::display_path(&p);
            }
            if !files
                && ui.button("Export…").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .add_filter("Harness snapshot", &["json", "zip", "jsonl", "db"])
                    .pick_file()
            {
                *value = crate::projects::display_path(&p);
            }
        }
        add = ui
            .add_enabled(
                !value.trim().is_empty(),
                egui::Button::new(if files {
                    "Add work folder"
                } else {
                    "Add source"
                }),
            )
            .clicked();
    });
    add
}
