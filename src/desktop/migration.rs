#[cfg(not(target_os = "android"))]
use crate::migration::SOURCES;
use crate::{
    migration::{self, Files, Inventory, Plan},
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
    #[cfg(target_os = "android")]
    pub(super) picking_project: bool,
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
    pub(super) fn preview_webui(&mut self, path: PathBuf) {
        if self.pending.is_some() {
            self.error = "Finish the current import first.".into();
            return;
        }
        self.clear_selection();
        self.filter.clear();
        self.book = None;
        self.start(move || {
            let result = migration::inspect(&[("open-webui".into(), path.clone())], false);
            #[cfg(target_os = "android")]
            let _ = std::fs::remove_file(&path);
            result.map(Event::Preview)
        });
    }

    #[cfg(target_os = "android")]
    pub(super) fn android_project(&mut self, value: &str) {
        self.picking_project = false;
        if let Ok((name, _)) = crate::conversation_import::android_file(value)
            && let Some(dir) = crate::android::APP
                .get()
                .and_then(|app| app.internal_data_path())
        {
            self.preview_webui(dir.join(name));
        } else {
            self.error = "Could not open the selected document.".into();
        }
    }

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

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        state: &State,
        busy: bool,
        ime: &mut super::android_ime::ComposerIme,
    ) -> Option<String> {
        ui.heading("Bring projects into Spindle");
        #[cfg(not(target_os="android"))]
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
        if book
            .groups
            .iter()
            .any(|g| g.chats.len() > 1 && g.chats[0].origin.starts_with("open-webui:"))
            && ui
                .small_button("Split Open WebUI folders to select individual chats")
                .clicked()
        {
            drop(book);
            if let Some(inventory) = self.book.as_mut().and_then(Arc::get_mut) {
                for group in std::mem::take(&mut inventory.groups) {
                    if group.chats[0].origin.starts_with("open-webui:") {
                        for row in group.chats {
                            inventory.groups.push(migration::Group {
                                name: row.title.clone(),
                                folder: String::new(),
                                chats: vec![row],
                            });
                        }
                    } else {
                        inventory.groups.push(group);
                    }
                }
                self.clear_selection();
            }
            return None;
        }
        ime.field(
            ui,
            "project-import-filter",
            &mut self.filter,
            Default::default(),
            |field| field.hint_text("Find a project, harness or chat title"),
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
        let index=crate::conversation_import::membership::Membership::new(state);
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
                        let status=index.status(g.chats.iter().map(|c|c.origin.as_str()));
                        let label=format!("{}   ·   {}",g.name,status.label());
                        for dest in &status.destinations {
                            ui.weak(format!("Imported into {}",crate::projects::display_path(dest)));
                        }
                        if status.loose>0 {ui.weak(format!("{} imported without a project",status.loose));}
                        if ui.checkbox(&mut picked, label).changed() {
                            if picked {
                                self.groups.insert(i);
                                if self.groups.len() == 1 {
                                    self.title = g.name.clone();
                                    self.merge=status.destinations.len()==1;
                                    self.folder=if self.merge {
                                        crate::projects::display_path(status.destinations.first().unwrap())
                                    }else{suggestion(state,&self.title)};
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
                                                "{source} · {} · {} messages{}",
                                                c.title,
                                                c.messages.len(), if index.known(&c.origin) {" · Imported"}else{""}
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
            if ime
                .field(
                    ui,
                    "project-import-title",
                    &mut self.title,
                    super::android_ime::Field {
                        limit: 100,
                        ..Default::default()
                    },
                    |field| field,
                )
                .changed()
                && self.folder == suggested
            {
                self.folder = suggestion(state, &self.title);
            }
        }
        ui.horizontal_wrapped(|ui| {
            ime.field(
                ui,
                "project-import-folder",
                &mut self.folder,
                Default::default(),
                |field| field,
            );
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
        #[cfg(not(target_os = "android"))]
        {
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
        let selected=|| self.groups.iter().flat_map(|i| book.groups[*i].chats.iter());
        let n=selected().filter(|c|!index.known(&c.origin)).count();
        let can_apply=can_apply && (n>0 || !self.roots.is_empty() || !self.notes.is_empty());
        if n==0 {ui.weak("All chats are already imported. Only selected files or notes can be added.");}
        let label = if self.roots.is_empty() && self.notes.is_empty() {
            format!("Import {n} new chats")
        } else {
            format!("Import {n} new chats and selected files")
        };
        if ui
            .add_enabled(can_apply, egui::Button::new(label))
            .clicked()
        {
            let skip=selected().filter(|c|index.known(&c.origin)).map(|c|c.origin.clone()).collect();
            let plan = Plan {
                book,
                groups: self.groups.iter().copied().collect(),
                notes: self.notes.iter().copied().collect(),
                name: self.title.trim().into(),
                folder: self.folder.trim().into(),
                existing: self.merge,
                files: self.files.take().unwrap_or_default(),
            };
            self.start(move || plan.prepare_new(&skip).map(Event::Ready));
        }
        None
    }

    #[cfg(target_os = "android")]
    fn pick_sources(&mut self, ui: &mut egui::Ui, _: bool) -> Option<String> {
        ui.weak(WEBUI_HELP);
        if ui.button("Preview Open WebUI project…").clicked() {
            match crate::android::choose_conversation_file() {
                Ok(()) => self.picking_project = true,
                Err(error) => self.error = format!("Could not open the file picker: {error}"),
            }
        }
        None
    }

    #[cfg(not(target_os = "android"))]
    fn pick_sources(&mut self, ui: &mut egui::Ui, busy: bool) -> Option<String> {
        ui.horizontal_wrapped(|ui| {
            for (i, (_, kind)) in SOURCES.iter().enumerate() {
                ui.selectable_value(&mut self.kind, i, *kind);
            }
        });
        ui.weak(match SOURCES[self.kind].0 {
            "codex" => "Select a .codex folder or session JSONL.",
            "claude-code" => "Select .claude, its projects folder, a session directory or a JSONL file.",
            "openclaw" => "Select an OpenClaw home with agents/*/sessions or a session JSONL.",
            "opencode" => "Select an OpenCode session export or an offline opencode.db.",
            "open-webui" => WEBUI_HELP,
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
        let needs_python = |kind: &str| !matches!(kind, "transfer" | "open-webui");
        if self.sources.iter().any(|(kind, _)| needs_python(kind))
            || (self.sources.is_empty() && needs_python(SOURCES[self.kind].0))
        {
            if self
                .python
                .is_none_or(|(time, _)| time.elapsed().as_secs() >= 2)
            {
                self.python = Some((
                    std::time::Instant::now(),
                    migration::interpreter().is_some(),
                ));
            }
            if matches!(self.python, Some((_, false))) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(2));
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
const WEBUI_HELP: &str = "In Open WebUI use a folder’s ⋯ → Export or Settings → Data Controls → Export Chats. Spindle groups chats by folder ID. Review the titles and name each project here. Folder settings, knowledge files and prompts aren't part of the chat export.";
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
