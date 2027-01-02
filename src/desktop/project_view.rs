use super::*;
use crate::projects::{self, Project, Snapshot, display_path};
use anyhow::Result;
#[cfg(windows)]
use anyhow::Context;
use std::{path::Path, sync::mpsc};

#[derive(Default)]
pub(super) struct ProjectScreen {
    current: Option<Project>,
    pub(super) recent: Vec<Project>,
    loaded: bool,
    /// The project whose page is open.
    pub(super) home: Option<Project>,
    pub(super) claude: Option<super::connected::saved::Preview>,
    pub(super) outline: Option<super::connected::saved::Preview>,
    pub(super) composers: std::collections::BTreeMap<PathBuf, String>,
    composer_models: std::collections::BTreeMap<PathBuf, String>,
    details: Option<(String, String)>,
    instructions: Option<String>,
    creating: Option<NewProject>,
    create_draft: Option<NewProject>,
    deleting: Option<DeleteProject>,
    shares: Vec<String>,
    pending: Option<mpsc::Receiver<Result<Event>>>,
    notice: String,
    preview: Option<Snapshot>,
    passphrase: String,
    exporting: Option<ExportProject>,
    importing: Option<ImportProject>,
    #[cfg(not(any(windows, target_os = "android")))]
    import_path: String,
}

/// Export a project, its chats and optionally its files, for another Spindle install.
struct ExportProject {
    project: Project,
    files: bool,
    webui: bool,
}

/// An export picked for import, waiting for a folder.
struct ImportProject {
    archive: PathBuf,
    manifest: crate::project_bundle::Manifest,
    folder: PathBuf,
}

#[derive(Default)]
struct NewProject {
    dynamic: bool,
    name: String,
    goal: String,
    instructions: Option<String>,
    folder: Option<PathBuf>,
}

struct DeleteProject {
    project: Project,
    typed: String,
    everywhere: bool,
    files: bool,
}

impl DeleteProject {
    fn new(project: Project) -> Self {
        Self { project, typed: String::new(), everywhere: false, files: false }
    }
}

/// Default home for new projects: the projects folder chosen in Settings › Sync, else
/// Documents\Spindle Projects (on a phone, its Documents\Spindle), then \<name>.
pub(super) fn default_folder(base: &str, name: &str) -> PathBuf {
    let base = if base.trim().is_empty() {
        PathBuf::from(crate::sync::live::suggested_projects_folder())
    } else {
        PathBuf::from(base.trim())
    };
    let clean: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    base.join(clean.trim_end_matches(['.', ' ']))
}

impl ProjectScreen {
    pub(super) fn reset_preview_forms(&mut self) {
        self.details = None;
        self.instructions = None;
    }
    pub(super) fn has_dialog(&self) -> bool {
        self.creating.is_some() || self.deleting.is_some() || self.exporting.is_some() || self.importing.is_some()
    }

    pub(super) fn dismiss_dialogs(&mut self) {
        if self.creating.is_some() {
            self.create_draft = self.creating.take();
        }
        self.deleting = None;
        self.exporting = None;
        self.importing = None;
    }

    pub(super) fn home_title(&self) -> &str {
        self.home.as_ref().map_or("Project", |p| p.name.as_str())
    }
    pub(super) fn start_create(&mut self) {
        self.creating = Some(self.create_draft.take().unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_pages_keeps_the_new_project_draft_until_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut app) = crate::desktop::transcript_tests::fixture(dir.path(), 0);
        app.projects.start_create();
        app.projects.creating.as_mut().unwrap().name = "Sketchbook".into();
        app.open_settings();
        app.navigate_to(Page::Notes);
        assert!(!app.has_detail_panel());
        app.projects.start_create();
        assert_eq!(app.projects.creating.as_ref().unwrap().name, "Sketchbook");
        app.projects.creating = None;
        app.projects.start_create();
        assert!(app.projects.creating.as_ref().unwrap().name.is_empty());
    }
}

enum Event {
    Loaded(Option<Project>, Vec<Project>, Vec<String>),
    #[cfg(windows)]
    Open(Project),
    Preview(Snapshot),
    Exported(String),
    /// An export unpacked into a new project; its chats still need adding.
    Unpacked(Project, PathBuf, usize, usize),
}

fn load(root: &Path) -> Result<Event> {
    let current = projects::existing(root)?;
    let recent = projects::library(current.as_ref())?;
    let shares = if current.is_some() {
        projects::list_snapshots(root)?
    } else {
        vec![]
    };
    Ok(Event::Loaded(current, recent, shares))
}

impl ProjectScreen {
    fn start(&mut self, work: impl FnOnce() -> Result<Event> + Send + 'static) {
        if self.pending.is_some() {
            return;
        }
        self.notice.clear();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }
    pub(super) fn refresh(&mut self, root: PathBuf) {
        self.start(move || load(&root));
    }
    #[cfg(windows)]
    fn open(&mut self, path: PathBuf) {
        self.start(move || {
            let p = projects::existing(&path)?.context(
                "This folder has no Spindle project. Use Create project to initialize it.",
            )?;
            projects::library(Some(&p))?;
            Ok(Event::Open(p))
        });
    }
}

impl Desktop {
    /// Apply finished project work. Runs every frame so the sidebar sees the library.
    pub(super) fn poll_projects(&mut self, ctx: &egui::Context) {
        let screen = &mut self.projects;
        if !screen.loaded && screen.pending.is_none() {
            screen.loaded = true;
            screen.refresh(self.root.clone());
        }
        let Some(result) = screen.pending.as_ref().map(|r| r.try_recv()) else {
            return;
        };
        let result = match result {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("Project operation stopped")),
        };
        screen.pending = None;
        #[cfg(windows)]
        let mut start_in = None;
        match result {
            Err(e) => {
                screen.notice = format!("{e:#}");
                self.notice = screen.notice.clone();
            }
            Ok(Event::Loaded(p, recent, shares)) => {
                screen.current = p;
                screen.recent = recent;
                screen.shares = shares;
            }
            Ok(Event::Preview(s)) => {
                screen.preview = Some(s);
            }
            Ok(Event::Exported(note)) => {
                screen.notice = note.clone();
                self.notice = note;
            }
            Ok(Event::Unpacked(p, archive, written, kept)) => {
                let _ = self.tx.send(format!("/project-bundle-chats {}", serde_json::json!([archive, p.path])));
                screen.notice = match (written, kept) {
                    (0, 0) => format!("{} is ready.", p.name),
                    (_, 0) => format!("{} is ready with {written} file{}.", p.name, if written == 1 { "" } else { "s" }),
                    _ => format!("{} is ready. {kept} file{} already in the folder kept as they were.", p.name, if kept == 1 { "" } else { "s" }),
                };
                screen.refresh(self.root.clone());
                screen.home = Some(p);
                screen.details = None;
                screen.instructions = None;
                self.page = Page::Project;
            }
            #[cfg(windows)]
            Ok(Event::Open(p)) => {
                screen.refresh(self.root.clone());
                if p.path == self.root {
                    screen.notice = format!("{} is this workspace's project", p.name);
                } else {
                    screen.notice = format!(
                        "{} is ready. Chats in it save files to its artifacts folder.",
                        p.name
                    );
                    start_in = Some(p.path);
                }
            }
        }
        #[cfg(windows)]
        if let Some(path) = start_in {
            self.new_chat_in(&path);
        }
    }

    pub(super) fn new_chat_in(&mut self, path: &Path) {
        self.navigate_to(Page::Chat);
        self.send(format!(
            "/new-in {}",
            serde_json::to_string(path).expect("Serializable project path")
        ));
    }

    pub(super) fn projects_page(&mut self, ui: &mut egui::Ui) {
        self.poll_projects(ui.ctx());
        if self.projects.preview.is_some() {
            let screen = &mut self.projects;
            if let Some(s) = screen.preview.as_mut() {
                let mut apply = false;
                let mut open = true;
                super::detail_panel(ui, "Earlier shared conversation", "Back", &mut open, |ui| {
                    ui.heading(&s.title);
                    egui::ScrollArea::vertical()
                        .max_height(290.)
                        .show(ui, |ui| {
                            for m in &s.messages {
                                ui.label(
                                    Text::new(if m.role == "user" { "You" } else { "Assistant" })
                                        .strong(),
                                );
                                ui.label(&m.content);
                                ui.separator();
                            }
                        });
                    apply = ui.button("Import into a thread").clicked();
                });
                if apply {
                    let _ = self.tx.send(format!(
                        "/project-import {}",
                        serde_json::to_string(s).unwrap()
                    ));
                    self.page = Page::Chat;
                    open = false;
                }
                if !open {
                    screen.preview = None;
                }
            }
            return;
        }
        let groups = super::connected::saved::collect(ui, self, self.view.state.chats.keys().copied()
            .chain(std::iter::once(self.view.state.chat_id)));
        let screen = &mut self.projects;
        #[cfg_attr(target_os = "android", allow(unused_mut))]
        let mut import_pick: Option<PathBuf> = None;
        ui.set_max_width(ui.available_width().min(810.));
        ui.label(Text::new("Projects").size(31.));
        ui.horizontal(|ui| {
            if ui.button("Create project")
                .on_hover_text(super::Hotkey::CreateProject.hint(&self.view.state.preferences, "Create project")).clicked() {
                screen.start_create();
            }
            #[cfg(windows)]
            if ui.button("Open shared folder…").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .set_directory(&self.root)
                    .set_title("Open a local or network project")
                    .pick_folder()
                {
                    screen.open(path);
                }
            }
            #[cfg(windows)]
            if ui.button("Import project…").on_hover_text("Open a Spindle project or an Open WebUI folder export").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Import a project")
                    .add_filter("Spindle or Open WebUI", &["zip","json"])
                    .add_filter("Spindle project export", &["zip"])
                    .pick_file()
            {
                import_pick = Some(path);
            }
            if ui.button("Refresh").clicked() {
                screen.refresh(self.root.clone());
            }
        });
        #[cfg(not(any(windows, target_os = "android")))]
        ui.horizontal(|ui| {
            ui.label("Spindle ZIP or Open WebUI JSON");
            ui.text_edit_singleline(&mut screen.import_path);
            let path = screen.import_path.trim();
            if ui.add_enabled(!path.is_empty(), egui::Button::new("Open")).clicked() {
                import_pick = Some(PathBuf::from(path));
            }
        });
        if let Some(archive) = import_pick {
            #[cfg(not(target_os="android"))]
            if archive.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("json")) {
                self.open_import_settings();
                self.threads.migration.preview_webui(archive);
                return;
            }
            match crate::project_bundle::manifest(&archive) {
                Ok(manifest) => {
                    let folder = default_folder(&self.view.state.preferences.projects_dir, &manifest.name);
                    screen.importing = Some(ImportProject { archive, manifest, folder });
                }
                Err(e) => screen.notice = format!("{e:#}"),
            }
        }
        if screen.pending.is_some() {
            ui.spinner();
        }
        if !screen.notice.is_empty() {
            ui.label(Text::new(&screen.notice).color(accent()));
        }
        ui.add_space(10.);
        let dynamic: std::collections::HashSet<_> = self.view.state.project_leads().map(|(p, _)| p).collect();
        let project_icon = |ui: &mut egui::Ui, path: &std::path::Path| {
            if dynamic.contains(path) || groups.contains_key(path) {
                symbol(ui, Icon::DynamicProject, accent());
                ui.weak("Dynamic").on_hover_text("Main conversation with delegated task threads");
            } else {
                symbol(ui, Icon::Folder, accent());
            }
        };
        ui.heading("Current workspace");
        egui::Frame::new().fill(panel()).inner_margin(16).corner_radius(10).show(ui,|ui|{
            ui.set_width(ui.available_width());
            if let Some(p)=screen.current.clone(){
                ui.horizontal_wrapped(|ui|{project_icon(ui, &p.path);ui.label(Text::new(&p.name).size(19.).strong());});
                ui.label(Text::new(display_path(&p.path)).color(muted()));
                ui.label("Project files use this folder’s Windows access permissions.");
                if ui.button("Copy folder path").clicked(){ui.ctx().copy_text(display_path(&p.path));}
                ui.separator();
                ui.heading("Encrypted thread sync");
                #[cfg(windows)]
                if ui.button("Export phone companion…").on_hover_text("Save the standalone mobile thread reader and draft editor").clicked() {
                    if let Some(path)=rfd::FileDialog::new().set_directory(&p.path).set_file_name("spindle-threads.html").save_file() {
                        screen.notice=match super::export_skill(&path,include_str!("../../assets/spindle-threads.html")) {
                            Ok(())=>format!("Phone companion saved to {}",display_path(&path)),
                            Err(e)=>format!("Could not export companion: {e}"),
                        };
                    }
                }
                if let Some(pair)=&self.view.state.sync {
                    ui.label(&self.view.state.sync_status);
                    if ui.button(if pair.enabled {"Pause sync on this device"} else {"Resume sync on this device"}).clicked(){
                        let _=self.tx.send("/sync-toggle".into());
                    }
                } else {
                    ui.label("Sync all threads in this project through its shared folder. Enter the same passphrase on each device. Keep a copy for recovery.");
                    ui.add(egui::TextEdit::singleline(&mut screen.passphrase).password(true).hint_text("Project passphrase · at least 12 characters"));
                    if ui.add_enabled(screen.passphrase.chars().count()>=12,egui::Button::new("Enable encrypted sync")).clicked(){
                        let pass=std::mem::take(&mut screen.passphrase);
                        let _=self.tx.send(format!("/sync-unlock {}",serde_json::to_string(&pass).unwrap()));
                    }
                    if self.view.notice.starts_with("Error:"){ui.label(Text::new(&self.view.notice).color(accent()));}
                }
            }else{
                ui.label(display_path(&self.root));
                if ui.button("Create project here").clicked() {
                    screen.creating = Some(NewProject {
                        name: self.root.file_name().unwrap_or_default().to_string_lossy().into(),
                        folder: Some(self.root.clone()),
                        ..Default::default()
                    });
                }
            }
        });
        if screen.current.is_some() && !screen.shares.is_empty() {
            ui.add_space(12.);
            ui.heading("Earlier plaintext shares");
            if screen.shares.is_empty() {
                ui.label(
                    Text::new("No conversations have been shared in this project.").color(muted()),
                );
            }
            for id in screen.shares.clone() {
                let title = id
                    .trim_start_matches("chat-")
                    .split_once('-')
                    .map(|(_, rest)| {
                        rest.split("-share-")
                            .next()
                            .unwrap_or(rest)
                            .replace('_', " ")
                    })
                    .unwrap_or(id.clone());
                if ui.button(title).clicked() {
                    let root = self.root.clone();
                    screen.start(move || Ok(Event::Preview(projects::snapshot(&root, &id)?)));
                }
            }
        }
        ui.add_space(12.);
        ui.heading("Project library");
        let mut new_chat = None;
        let mut project_home = None;
        let mut archive = None;
        let manage_archive = ui.link("View archive").clicked();
        let mut shown = 0;
        for p in screen.recent.clone() {
            if self.view.state.archived_projects.contains(&p.path) { continue; }
            shown += 1;
            egui::Frame::new().fill(panel()).inner_margin(14).corner_radius(10).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    project_icon(ui, &p.path);
                    super::remote_work::indicator(ui,&self.view,crate::sync::placement::Scope::Project(p.path.clone()));
                    ui.label(Text::new(&p.name).strong());
                });
                ui.weak(display_path(&p.path));
                self.analytics.project(ui, &self.view.state, &p.path);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Open project").clicked() { project_home = Some(p.path.clone()); }
                    if ui.button(if dynamic.contains(p.path.as_path()) { "Open main thread" } else { "New chat" }).clicked() {
                        new_chat = Some(p.path.clone());
                    }
                    if ui.button("Archive").on_hover_text("Hide this project and its chats on this device. Keep all files.").clicked() {
                        archive = Some(p.path.clone());
                    }
                });
            });
            ui.add_space(8.);
        }
        if shown == 0 {
            ui.label(
                Text::new("Create or open a project to add it to your library.").color(muted()),
            );
        }
        if let Some(path) = archive {
            self.set_project_archive(&path, true);
        } else if manage_archive {
            self.navigate_to(Page::Archive);
        } else if let Some(path) = new_chat {
            self.new_chat_in(&path);
        } else if let Some(path) = project_home {
            self.open_project(&path);
        }
    }
}

impl Desktop {
    pub(super) fn open_project(&mut self, path: &Path) {
        match projects::existing(path) {
            Ok(Some(p)) => {
                if self.view.state.project_lead(&p.path).is_some() {
                    self.projects.composer_models.remove(&p.path);
                }
                self.projects.home = Some(p);
                self.projects.reset_preview_forms();
                self.navigate_to(Page::Project);
            }
            Ok(None) => self.notice = "This folder is no longer a Spindle project".into(),
            Err(e) => self.notice = format!("{e:#}"),
        }
    }

    fn project_chats(&self, path: &Path, archived: bool) -> Vec<(u64, String)> {
        let state = &self.view.state;
        let mut chats: Vec<_> = std::iter::once(state.chat_id)
            .chain(state.chats.keys().copied())
            .filter_map(|id| {
                let (t, h) = state.thread_data(id)?;
                (t.project.as_deref() == Some(path) && t.archived == archived)
                    .then(|| (id, t.label(h).to_owned()))
            })
            .collect();
        chats.sort_by(|a, b| b.0.cmp(&a.0));
        chats
    }

    pub(super) fn project_home(&mut self, ui: &mut egui::Ui) {
        self.poll_claude_outline(ui.ctx());
        let Some(project) = self.projects.home.clone() else {
            self.page = Page::Projects;
            return;
        };
        let chats = self.project_chats(&project.path, false);
        let lead = self.view.state.project_lead(&project.path);
        let hint = if lead.is_some() { "Message the main thread".into() } else { format!("New chat in {}", project.name) };
        let archived = self.project_chats(&project.path, true);
        let project_archived = self.view.state.archived_projects.contains(&project.path);
        self.project_note_section(ui, &project.path);
        let wide = ui.available_width() > 900.;
        let main_width = if wide {
            (ui.available_width() - 300.).min(720.)
        } else {
            ui.available_width().min(720.)
        };
        let mut send = None;
        let mut open = None;
        let mut helper = None;
        let mut destination = None;
        let mut bobbin_prompt = None;
        let mut connected_chat = None;
        let mut saved_project = None;
        let groups = super::connected::saved::collect(ui, self, chats.iter().map(|r| r.0));
        let mut folded = std::collections::BTreeSet::new();
        let sending = self.awaiting_submission();
        #[cfg(target_os = "android")]
        let ime = &mut self.android_ime;
        let mut body = |ui: &mut egui::Ui, screen: &mut ProjectScreen| {
            ui.set_width(main_width);
            ui.add_space(8.);
            if let Some((name, goal)) = &mut screen.details {
                ui.add(
                    egui::TextEdit::singleline(name)
                        .font(egui::FontId::proportional(24.))
                        .desired_width(f32::INFINITY),
                );
                ui.add(
                    egui::TextEdit::multiline(goal)
                        .hint_text("What are you trying to achieve?")
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
            } else {
                ui.label(Text::new(&project.name).size(30.));
                if !project.description.is_empty() {
                    ui.label(Text::new(&project.description).color(muted()));
                }
            }
            if lead.is_some() || groups.contains_key(&project.path) {
                ui.horizontal_wrapped(|ui| {
                    symbol(ui, Icon::DynamicProject, accent());
                    let hint = ui.weak("Dynamic project · The main conversation coordinates work. Open any task to read its thread.");
                    if lead.is_some() {hint.on_hover_text("Archive the main thread to pause coordination. Restore it to resume.");}
                });
            }
            super::connected::saved::controls(ui, &self.view, &project.path, &groups, &mut saved_project, &mut folded);
            destination=super::remote_work::project_picker(ui,&self.view,&project.path,lead);
            ui.add_space(14.);
            egui::Frame::new()
                .fill(raised())
                .stroke(egui::Stroke::new(1_f32, line()))
                .corner_radius(12)
                .inner_margin(12)
                .show(ui, |ui| {
                    let draft = screen.composers.entry(project.path.clone()).or_default();
                    #[cfg(not(target_os = "android"))]
                    let r = ui.add(
                        egui::TextEdit::multiline(draft)
                            .hint_text(&hint)
                            .desired_rows(2)
                            .frame(false)
                            .desired_width(f32::INFINITY),
                    );
                    #[cfg(target_os = "android")]
                    let r = {
                        let id = ui.make_persistent_id(("project-composer", &project.path));
                        ime.edit(ui, id, id, draft, &hint, 2)
                    };
                    let enter = r.has_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                    let state = &self.view.state;
                    let model = screen.composer_models.entry(project.path.clone())
                        .or_insert_with(|| lead.map_or(&state.model[..], |id| state.thread_model(id)).to_owned());
                    if model.is_empty() { model.clone_from(&state.model); }
                    let label = if model.is_empty() { "Choose model".into() } else { state.model_label(model) };
                    ui.horizontal(|ui| {
                        ui.label("Model");
                        crate::widgets::InlineChoice::from_id_salt(("project-chat-model", &project.path))
                            .selected_text(label)
                            .width(ui.available_width().min(380.))
                            .show_ui(ui, |ui| {
                                for id in &self.view.models {
                                    if !state.hidden_models.contains(id) || id == model {
                                        ui.selectable_value(model, id.clone(), state.model_label(id));
                                    }
                                }
                            });
                    });
                    if let Some(id) = lead {
                        let level = crate::trust::effective(state, model, id, Some(&project.path)).0;
                        if level.get(crate::trust::Capability::CallModel) == crate::trust::Permit::Deny {
                            ui.label("This model’s current permissions block delegation. It can still reply in the main thread.");
                        }
                    }
                    ui.add(egui::Label::new(Text::new(
                        "Files from this project's chats go to its artifacts folder",
                    ).weak()).wrap());
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Use a Bobbin").clicked() {
                            bobbin_prompt = Some(draft.clone());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let ready = !sending && !draft.trim().is_empty();
                            let action = if lead.is_some() { "Send to main" } else { "Start chat" };
                            if (ui.add_enabled(ready, egui::Button::new(action)).clicked() || enter)
                                && ready
                            {
                                send = Some((std::mem::take(draft), model.clone()));
                            }
                        });
                    });
                });
            ui.add_space(18.);
            self.analytics.project(ui, &self.view.state, &project.path);
            connected_chat = super::connected::project_links(ui, &self.view.state.libraries, &project, &self.tx);
            ui.separator();
            if let Some((thread, _)) = lead.and_then(|id| self.view.state.thread_data(id)) {
                let count = thread.helper_runs.iter().map(|run| run.conversation_id())
                    .collect::<std::collections::HashSet<_>>().len();
                super::connected::timeline::heading(ui, "Spindle", count, "task");
                ui.strong("Main conversation");
            } else if folded.len() < chats.len() || chats.is_empty() {
                ui.label(Text::new("Chats").strong().color(muted()));
            }
            if chats.is_empty() {
                ui.weak("No conversations yet. Start one above.");
            }
            for (i, (id, title)) in chats.iter().filter(|(id, _)| Some(*id) == lead)
                .chain(chats.iter().filter(|(id, _)| Some(*id) != lead && !folded.contains(id))).enumerate() {
                if i == 1 && lead.is_some() {
                    ui.separator();
                    ui.strong("Other chats");
                }
                let runs = self.view.state.thread_data(*id).map_or(&[][..], |(t, _)| t.helper_runs.as_slice());
                let mut expanded = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.;
                    let unread = self.view.state.unread.contains(id);
                    let working = self.view.working_in(*id);
                    let waiting = self.view.state.requests.iter().any(|p| p.chat == *id && !p.approved);
                    let status = super::thread_view::row_status(&self.view, *id, working, waiting, unread);
                    super::thread_view::status_slot(ui, status);
                    let source = super::source_badge::Badge::for_chat(&self.view.state, *id);
                    let extra = source.map_or(0., |badge| badge.width() + ui.spacing().item_spacing.x)
                        + super::remote_work::chat_width(ui, &self.view, *id)
                        + if runs.is_empty() { 0. } else { 23. };
                    let width = (ui.available_width() - if working { 0. } else { 42. } - extra).max(16.);
                    let display = super::connected::saved::display_title(&groups,&project.path,*id).unwrap_or(title);
                    let label = Text::new(display).size(15.);
                    if super::thread_view::thread_button(
                        ui, if unread { label.strong().color(accent()) } else { label }, egui::vec2(width, 32.), false,
                    ).clicked() {
                        open = Some(*id);
                    }
                    if let Some(badge) = source { badge.show(ui); }
                    super::remote_work::indicator(ui,&self.view,crate::sync::placement::Scope::Chat(*id));
                    expanded = super::helper_activity::toggle(ui, *id, runs, Some(*id) == lead);
                    let archive = if Some(*id) == lead { "Archive main thread and pause coordination" } else { "Archive conversation" };
                    if !working && small(ui, Icon::Archive, archive) {
                        super::thread_view::action(&self.tx, *id, crate::threads::Action::Archive(true));
                    }
                });
                if Some(*id) == lead && runs.is_empty() {
                    ui.weak("Delegated tasks will appear here.");
                }
                if expanded && let Some(key) = super::helper_activity::children(ui, *id, runs, None, Some(*id) == lead) {
                    helper = Some((*id, key));
                }
                self.analytics.chat(ui, &self.view.state, *id);
            }
            if !archived.is_empty() {
                ui.separator();
                ui.strong("Archived conversations");
                for (id, title) in &archived {
                    ui.horizontal_wrapped(|ui| {
                        if ui.link(format!("#{id}   {title}")).clicked() { open = Some(*id); }
                            if let Some(badge) = super::source_badge::Badge::for_chat(&self.view.state, *id) {
                                badge.show(ui);
                            }
                        if ui.small_button("Restore").clicked() {
                            super::thread_view::action(&self.tx, *id, crate::threads::Action::Archive(false));
                        }
                    });
                    self.analytics.chat(ui, &self.view.state, *id);
                }
            }
        };
        let mut action = None;
        let mut revoke = None;
        #[cfg(not(target_os = "android"))]
        let mut requirements=project.requirements.clone();
        #[cfg(not(target_os = "android"))]
        let mut setup=None;
        let mut trust_rule: Option<crate::trust::ProjectRule> = None;
        let mut side = |ui: &mut egui::Ui, screen: &mut ProjectScreen| {
            ui.set_width(if wide { 260. } else { main_width });
            ui.add_space(10.);
            let row = |ui: &mut egui::Ui, icon: Icon, label: &str, button: &str| {
                ui.horizontal_wrapped(|ui| {
                    symbol(ui, icon, muted());
                    ui.label(label);
                    ui.small_button(button).clicked()
                })
                .inner
            };
            let has = !project.instructions.is_empty();
            if row(ui, Icon::Chip, "Where work runs", "Configure") {
                action = Some("execution");
            }
            // Model trust in this project. Kept on this device, not in the project folder, so a
            // model that can change project files can't raise its own trust.
            {
                let custom = &self.view.state.preferences.trust_levels;
                let mut rule = self.view.state.preferences.project_trust.get(&project.path).cloned().unwrap_or_default();
                let before = rule.clone();
                ui.horizontal(|ui| {
                    symbol(ui, Icon::Shield, muted());
                    ui.label("Model trust");
                })
                .response
                .on_hover_text("Cap trust here or set a minimum for trusted models. A minimum cannot override Observer or Untrusted on a model or chat.");
                let levels = crate::trust::all(custom);
                for (label, slot) in [("At most", &mut rule.at_most), ("At least", &mut rule.at_least)] {
                    ui.horizontal(|ui| {
                        ui.add_space(24.);
                        ui.weak(label);
                        crate::widgets::InlineChoice::from_id_salt(("project-trust", label, &project.path))
                            .selected_text(slot.as_deref().map_or("No limit".to_owned(), |id| crate::trust::find(custom, id).name))
                            .show_ui(ui, |ui| {
                                if ui.selectable_label(slot.is_none(), "No limit").clicked() {
                                    *slot = None;
                                }
                                for level in &levels {
                                    if ui.selectable_label(slot.as_deref() == Some(&level.id), &level.name).on_hover_text(level.describe()).clicked() {
                                        *slot = Some(level.id.clone());
                                    }
                                }
                            });
                    });
                }
                if rule != before {
                    trust_rule = Some(rule);
                }
            }
            if row(
                ui,
                Icon::Reader,
                "Instructions",
                if has { "Edit" } else { "Add" },
            ) {
                screen.instructions = Some(project.instructions.clone());
            }
            if let Some(text) = &mut screen.instructions {
                ui.add(
                    egui::TextEdit::multiline(text)
                        .hint_text("How should Spindle respond in this project?")
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        action = Some("instructions");
                    }
                    if ui.button("Cancel").clicked() {
                        action = Some("cancel-instructions");
                    }
                });
            } else if has {
                ui.label(
                    Text::new(project.instructions.chars().take(160).collect::<String>())
                        .color(muted())
                        .size(12.),
                );
            }
            ui.separator();
            if screen.details.is_some() {
                ui.horizontal(|ui| {
                    if ui.button("Save details").clicked() {
                        action = Some("details");
                    }
                    if ui.button("Cancel").clicked() {
                        screen.details = None;
                    }
                });
            } else if row(ui, Icon::Rename, "Name and goal", "Edit") {
                screen.details = Some((project.name.clone(), project.description.clone()));
            }
            if row(ui, Icon::Memory, "Memory", "View") {
                action = Some("memories");
            }
            if row(ui, Icon::Folder, "Files", "Open folder") {
                action = Some("files");
            }
            if row(ui, Icon::Archive, "Export project", "Export…") {
                screen.exporting = Some(ExportProject { project: project.clone(), files: false, webui: cfg!(target_os="android") });
            }
            if row(ui, Icon::Copy, "Folder path", "Copy") {
                ui.ctx().copy_text(projects::display_path(&project.path));
            }
            if row(ui, Icon::Archive, "On this device", if project_archived { "Restore project" } else { "Archive project" }) {
                action = Some("archive");
            }
            if row(ui, Icon::Settings, "Sync and sharing", "Manage") {
                action = Some("manage");
            }
            if let Some(sync) = &self.view.state.space {
                let paused = sync.projects.get(&project.path).is_some_and(|p| p.paused);
                if row(ui, Icon::Cycle, "Sync across devices", if paused { "Resume sync" } else { "Stop sync" }) {
                    action = Some(if paused { "resume-project-sync" } else { "pause-project-sync" });
                }
            }
            ui.separator();
            if let Some(cmd) = notes::permissions_section(ui, &self.view.state, &project.path) {
                revoke = Some(cmd);
            }
            #[cfg(not(target_os = "android"))]
            {
                ui.separator();
                setup=self.optional_tools.checklist(ui,&mut requirements,self.view.job.is_some());
            }
            ui.separator();
            if self.git.show(ui, &project.path) {
                action = Some("review");
            }
            ui.add_space(24.);
            if ui
                .button(Text::new("Delete project…").color(Color::LIGHT_RED))
                .clicked()
            {
                screen.deleting = Some(DeleteProject::new(project.clone()));
            }
        };
        if wide {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| body(ui, &mut self.projects));
                ui.add_space(24.);
                ui.vertical(|ui| side(ui, &mut self.projects));
            });
        } else {
            body(ui, &mut self.projects);
            ui.separator();
            side(ui, &mut self.projects);
        }
        #[cfg(not(target_os = "android"))]
        {
            if let Some(command)=setup {self.send(command);}
            if requirements!=project.requirements {action=Some("requirements");}
        }
        if let Some(request) = saved_project {
            self.open_claude_project(request);
        } else if let Some(key) = connected_chat {
            self.navigate_to(Page::Connected);
            self.connected.select(key, &self.tx);
        }
        if let Some(prompt) = bobbin_prompt {
            self.bobbins.for_project(project.path.clone(), prompt);
            self.page = Page::Bobbins;
        }
        if let Some(rule) = trust_rule {
            self.send(format!(
                "/trust project {}",
                serde_json::json!({ "path": project.path, "at_most": rule.at_most, "at_least": rule.at_least })
            ));
        }
        if let Some(cmd) = revoke {
            self.send(cmd);
        }
        let saved = match action {
            Some("archive") => {
                self.set_project_archive(&project.path, !project_archived);
                None
            }
            #[cfg(not(target_os = "android"))]
            Some("requirements") => Some((|| -> anyhow::Result<_> {
                let current=projects::existing(&project.path)?.ok_or_else(||anyhow::anyhow!("Project unavailable"))?;
                anyhow::ensure!(current.requirements==project.requirements,"Setup changed. Reopen this project before editing.");
                projects::update_with_tools(&current.path,&current.name,&current.description,&current.instructions,&requirements)
            })()),
            Some("execution") => {
                self.project_execution = Some(project.path.clone());
                None
            }
            Some("instructions") => {
                let text = self.projects.instructions.take().unwrap_or_default();
                Some(projects::update(
                    &project.path,
                    &project.name,
                    &project.description,
                    &text,
                ))
            }
            Some("cancel-instructions") => {
                self.projects.instructions = None;
                None
            }
            Some("details") => {
                let (name, goal) = self.projects.details.take().unwrap_or_default();
                Some(projects::update(
                    &project.path,
                    &name,
                    &goal,
                    &project.instructions,
                ))
            }
            Some("files") => {
                let dir = project.path.join("artifacts");
                let target = if dir.is_dir() {
                    dir
                } else {
                    project.path.clone()
                };
                if let Err(e) = super::reveal_folder(&target) {
                    self.notice = format!("Could not open the folder: {e}");
                }
                None
            }
            Some("manage") => {
                self.projects.refresh(self.root.clone());
                self.page = Page::Projects;
                None
            }
            Some("pause-project-sync" | "resume-project-sync") => {
                let paused = action == Some("pause-project-sync");
                self.send(format!("/sync project-pause {}", serde_json::json!([project.path, paused])));
                None
            }
            Some("memories") => {
                self.show_memories(Some(project.path.clone()));
                None
            }
            Some("review") => {
                // Review in a chat of this project, so the diff and files stay with it.
                if self.view.state.thread.project.as_deref() != Some(project.path.as_path()) {
                    self.new_chat_in(&project.path);
                }
                self.page = Page::Chat;
                self.send("/review");
                None
            }
            _ => None,
        };
        match saved {
            Some(Ok(p)) => {
                let _ = projects::library(Some(&p));
                self.projects.home = Some(p);
                self.projects.refresh(self.root.clone());
                self.notice = "Project saved".into();
            }
            Some(Err(e)) => self.notice = format!("{e:#}"),
            None => {}
        }
        if let Some(id) = open {
            self.open_conversation(id);
        }
        if let Some(selection)=destination {self.save_execution_selection(selection);}
        if let Some((id, key)) = helper { self.open_subagent(id, key); }
        if let Some((text, model)) = send {
            self.submit_project_prompt(project.path, text, model);
        }
    }

    /// The create-project and delete-project dialogs.
    pub(super) fn project_dialogs(&mut self, ui: &mut egui::Ui) {
        if self.projects.exporting.is_some() || self.projects.importing.is_some() {
            self.bundle_dialogs(ui);
            return;
        }
        let base = self.view.state.preferences.projects_dir.clone();
        let mut created = None;
        if let Some(new) = &mut self.projects.creating {
            let ime = &mut self.android_ime;
            let (mut create, mut cancel) = (false, false);
            let mut field = |text: &mut String,
                             hint: &'static str,
                             rows: usize,
                             ui: &mut egui::Ui| {
                fn style<'a>(edit: egui::TextEdit<'a>, hint: &'static str) -> egui::TextEdit<'a> {
                    edit.hint_text(hint)
                        .background_color(raised())
                        .margin(egui::Margin::symmetric(10, 8))
                        .desired_width(f32::INFINITY)
                }
                if rows == 1 {
                    ime.field(ui, hint, text, Default::default(), |edit| style(edit, hint))
                } else {
                    ime.multiline(ui, hint, text, |edit| style(edit, hint).desired_rows(rows))
                }
            };
            let mut open = true;
            super::detail_panel(ui, "Create a project", "Back", &mut open, |ui| {
                let mut enter = false;
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 64.).max(90.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add_space(12.);
                        ui.label(Text::new("What are you working on?").strong().size(14.));
                        let name = field(&mut new.name, "Name your project", 1, ui);
                        enter = name.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(10.);
                        ui.label(Text::new("Project style").strong().size(14.));
                        ui.horizontal_wrapped(|ui| {
                            symbol(ui, Icon::Folder, muted());
                            ui.selectable_value(&mut new.dynamic, false, "Classic");
                            symbol(ui, Icon::DynamicProject, accent());
                            ui.selectable_value(&mut new.dynamic, true, "Dynamic");
                        });
                        ui.weak(if new.dynamic {
                            "One main thread orchestrates work and delegates tasks to visible threads when permitted. Each helper uses model budget."
                        } else {
                            "Start independent chats that share project files and instructions."
                        });
                        ui.add_space(10.);
                        ui.label(
                            Text::new("What are you trying to achieve?")
                                .strong()
                                .size(14.),
                        );
                        field(
                            &mut new.goal,
                            "Describe your project, goals, subject, etc…",
                            4,
                            ui,
                        );
                        ui.add_space(10.);
                        match &mut new.instructions {
                            Some(text) => {
                                ui.horizontal(|ui| {
                                    ui.label(Text::new("Instructions").strong().size(14.));
                                    ui.weak("optional");
                                });
                                field(text, "How should Spindle respond in this project?", 3, ui);
                            }
                            None => {
                                ui.horizontal(|ui| {
                                    ui.label(Text::new("Instructions").strong().size(14.));
                                    ui.weak("optional");
                                });
                                if ui.button("+ Add instructions").clicked() {
                                    new.instructions = Some(String::new());
                                }
                            }
                        }
                        ui.add_space(12.);
                        let folder = new
                            .folder
                            .clone()
                            .unwrap_or_else(|| default_folder(&base, &new.name));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(Text::new("Saved in").size(12.).color(muted()));
                            let shown = folder
                                .parent()
                                .and_then(|p| p.file_name())
                                .map(|p| {
                                    format!(
                                        "{}\\{}",
                                        p.to_string_lossy(),
                                        folder.file_name().unwrap_or_default().to_string_lossy()
                                    )
                                })
                                .unwrap_or_else(|| projects::display_path(&folder));
                            ui.label(Text::new(shown).size(12.))
                                .on_hover_text(projects::display_path(&folder));
                            #[cfg(windows)]
                            if ui
                                .link(Text::new("Change").size(12.).color(accent()))
                                .clicked()
                            {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title("Choose the project folder")
                                    .pick_folder()
                                {
                                    new.folder = Some(path);
                                }
                            }
                        });
                    });
                ui.add_space(16.);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ready = !new.name.trim().is_empty();
                        let primary = egui::Button::new(
                            Text::new("Create project").strong().color(if ready {
                                Color::from_gray(20)
                            } else {
                                muted()
                            }),
                        )
                        .fill(if ready { accent() } else { raised() })
                        .corner_radius(8)
                        .min_size(egui::vec2(120., 34.));
                        create = (ui.add_enabled(ready, primary).clicked() || enter) && ready;
                        cancel |= ui
                            .add(
                                egui::Button::new("Cancel")
                                    .corner_radius(8)
                                    .min_size(egui::vec2(80., 34.)),
                            )
                            .clicked();
                    });
                });
            });
            cancel |= !open;
            if create {
                let folder = new
                    .folder
                    .clone()
                    .unwrap_or_else(|| default_folder(&base, &new.name));
                created = Some(
                    projects::create_described(&folder, &new.name, &new.goal).and_then(
                        |p| match new.instructions.as_deref().map(str::trim) {
                            Some(text) if !text.is_empty() => {
                                projects::update(&p.path, &p.name, &p.description, text)
                            }
                            _ => Ok(p),
                        },
                    ).map(|p| (p, new.dynamic)),
                );
            }
            if cancel || create {
                self.projects.creating = None;
            }
        }
        match created {
            Some(Ok((p, dynamic))) => {
                if dynamic {
                    self.sidebar_tab = super::sidebar::Tab::Projects;
                    self.threads.show_project(&p.path);
                    self.send(format!("/project-lead {}", serde_json::json!(p.path)));
                }
                let _ = projects::library(Some(&p));
                self.projects.refresh(self.root.clone());
                self.open_project(&p.path);
            }
            Some(Err(e)) => self.notice = format!("Could not create the project: {e:#}"),
            None => {}
        }
        let mut confirmed = None;
        let count = self
            .projects
            .deleting
            .as_ref()
            .map_or(0, |d| self.project_chats(&d.project.path, false).len()
                + self.project_chats(&d.project.path, true).len());
        let paired = self.view.state.space.is_some();
        if let Some(DeleteProject { project, typed, everywhere, files }) = &mut self.projects.deleting {
            let ime = &mut self.android_ime;
            let mut open = true;
            let mut cancel = false;
            super::detail_panel(ui, "Delete project?", "Back", &mut open, |ui| {
                egui::Frame::new()
                        .fill(Color::from_rgb(70, 28, 28))
                        .corner_radius(8)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.label(
                                Text::new(format!(
                                    "This permanently deletes “{}” and its {count} conversation{} from Spindle.",
                                    project.name,
                                    if count == 1 { "" } else { "s" }
                                ))
                                .strong()
                                .size(17.)
                                .color(Color::WHITE),
                            );
                            ui.label("Queued work and schedules in those conversations are removed too. This cannot be undone.");
                        });
                ui.add_space(6.);
                if paired {
                    ui.checkbox(everywhere, "Delete project on all synced devices");
                    if *everywhere {
                        ui.label("Other devices apply the deletion when they next sync.");
                        ui.checkbox(files, "Also delete project files on all devices");
                    } else {
                        *files = false;
                        ui.weak("Synced conversations deleted here can also be removed from other devices.");
                    }
                }
                ui.label(if *files {
                    format!("Project files and generated artifacts will be permanently deleted from {}", projects::display_path(&project.path))
                } else {
                    format!("Project files stay in {}", projects::display_path(&project.path))
                });
                ui.add_space(6.);
                ui.label(format!("Type {} to confirm", project.name));
                ime.field(
                    ui,
                    "project-delete-confirmation",
                    typed,
                    Default::default(),
                    |field| field.desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                typed.trim() == project.name,
                                egui::Button::new(
                                    Text::new("Delete project").color(Color::LIGHT_RED),
                                ),
                            )
                            .clicked()
                        {
                            confirmed = Some((project.path.clone(), *everywhere, *files));
                        }
                        cancel = ui.button("Keep project").clicked();
                    });
                });
            });
            if !open || cancel || confirmed.is_some() {
                self.projects.deleting = None;
            }
        }
        if let Some((path, everywhere, files)) = confirmed {
            let command = if everywhere {
                format!("/sync project-delete {}", serde_json::json!([path, files]))
            } else {
                format!("/project-delete {}", serde_json::json!(path))
            };
            let _ = self.tx.send(command);
            self.projects.home = None;
            self.projects.loaded = false;
            self.page = Page::Chat;
        }
    }
}

impl Desktop {
    /// The export and import dialogs for moving a project to another Spindle install.
    fn bundle_dialogs(&mut self, ui: &mut egui::Ui) {
        let state = &self.view.state;
        let screen = &mut self.projects;
        if let Some(export) = &mut screen.exporting {
            let count = std::iter::once(&state.thread)
                .chain(state.chats.values().map(|c| &c.thread))
                .filter(|t| t.project.as_deref() == Some(&export.project.path))
                .count();
            let mut open = true;
            let mut go = false;
            super::detail_panel(ui, "Export project", "Back", &mut open, |ui| {
                ui.label(Text::new(&export.project.name).size(22.));
                #[cfg(not(target_os = "android"))]
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut export.webui, false, "Spindle ZIP");
                    ui.selectable_value(&mut export.webui, true, "Open WebUI JSON");
                });
                if export.webui {
                    ui.label(format!(
                        "{count} project chats · text only · 64 MiB maximum"
                    ));
                    ui.weak("Includes visible messages, model names and titles. Leaves out project instructions, tools, files and empty chats. Review the text before sharing.");
                    ui.weak("Use Settings → Data Controls → Import Chats in Open WebUI, then move the chats into a folder. Open WebUI does not create the folder.");
                    go = ui
                        .add_enabled(count > 0, egui::Button::new("Export Open WebUI JSON…"))
                        .clicked();
                    return;
                }
                ui.label(format!(
                    "Saves the project's name, goal, instructions and its {} chat{} to one .zip file. Open it in another Spindle with Projects › Import project.",
                    count,
                    if count == 1 { "" } else { "s" }
                ));
                ui.add_space(6.);
                ui.checkbox(&mut export.files, "Include the project's files");
                ui.weak(if export.files {
                    "Leaves out .git, target, node_modules and other build or private folders. Up to 4 GB."
                } else {
                    "The files stay here; the other Spindle gets an empty project folder."
                });
                ui.add_space(8.);
                go = ui.button("Export…").clicked();
            });
            if go {
                let webui = export.webui;
                let mut name = crate::project_bundle::file_name(&export.project.name);
                if webui {
                    name = format!(
                        "{} - Open WebUI.json",
                        name.trim_end_matches(" - Spindle project.zip")
                    );
                }
                #[cfg(windows)]
                let path = rfd::FileDialog::new()
                    .set_title("Export project")
                    .set_file_name(name)
                    .add_filter(
                        if webui {
                            "Open WebUI"
                        } else {
                            "Spindle project export"
                        },
                        &[if webui { "json" } else { "zip" }],
                    )
                    .save_file();
                #[cfg(target_os = "android")]
                let path = Some(PathBuf::from(name));
                #[cfg(not(any(windows, target_os = "android")))]
                let path = std::env::var_os("HOME").map(|home| {
                    let folder = PathBuf::from(home).join("Downloads");
                    let _ = std::fs::create_dir_all(&folder);
                    folder.join(name)
                });
                if let Some(path) = path {
                    let (project, files) = (export.project.clone(), export.files);
                    let chats = crate::project_bundle::chats(state, &project.path);
                    screen.start(move || {
                        if webui {
                            let (bytes, count) =
                                crate::project_bundle::open_webui::encode(&project.name, &chats)?;
                            #[cfg(target_os = "android")]
                            let location =
                                crate::android::download_file(&path.to_string_lossy(), &bytes)?;
                            #[cfg(not(target_os = "android"))]
                            let location = {
                                crate::tools::write_generated(&path, &bytes, false)?;
                                display_path(&path)
                            };
                            return Ok(Event::Exported(format!(
                                "Exported {count} Open WebUI chats to {location}"
                            )));
                        }
                        // Report failures the same way, so they show wherever the export started.
                        let (chats, files) = match crate::project_bundle::export_to(
                            &project, &chats, files, &path,
                        ) {
                            Ok(counts) => counts,
                            Err(e) => {
                                return Ok(Event::Exported(format!(
                                    "Could not export {}: {e:#}",
                                    project.name
                                )));
                            }
                        };
                        Ok(Event::Exported(format!(
                            "Exported {} ({chats} chat{}{}) to {}",
                            project.name,
                            if chats == 1 { "" } else { "s" },
                            if files > 0 {
                                format!(", {files} file{}", if files == 1 { "" } else { "s" })
                            } else {
                                String::new()
                            },
                            display_path(&path)
                        )))
                    });
                    open = false;
                }
            }
            if !open {
                screen.exporting = None;
            }
            return;
        }
        if let Some(import) = &mut screen.importing {
            let mut open = true;
            let mut go = false;
            super::detail_panel(ui, "Import project", "Back", &mut open, |ui| {
                let m = &import.manifest;
                ui.label(Text::new(&m.name).size(22.));
                if !m.description.is_empty() {
                    ui.label(Text::new(&m.description).color(muted()));
                }
                ui.label(format!(
                    "{} chat{}, {} file{}{}",
                    m.chats,
                    if m.chats == 1 { "" } else { "s" },
                    m.files,
                    if m.files == 1 { "" } else { "s" },
                    if m.app_version.is_empty() { String::new() } else { format!(" · exported from Spindle {}", m.app_version) }
                ));
                ui.add_space(8.);
                ui.label(Text::new("Project folder").size(12.).color(muted()));
                ui.horizontal_wrapped(|ui| {
                    ui.label(display_path(&import.folder));
                    #[cfg(windows)]
                    if ui.button("Change…").clicked()
                        && let Some(folder) = rfd::FileDialog::new()
                            .set_title("Choose the folder for the imported project")
                            .pick_folder()
                    {
                        import.folder = folder;
                    }
                });
                ui.weak("Files already in the folder are kept; the export's copies of them are skipped.");
                ui.add_space(8.);
                go = ui.button("Import project").clicked();
            });
            if go {
                let (archive, folder) = (import.archive.clone(), import.folder.clone());
                screen.start(move || {
                    let (project, written, kept) = crate::project_bundle::unpack(&archive, &folder)?;
                    Ok(Event::Unpacked(project, archive, written, kept))
                });
                open = false;
            }
            if !open {
                screen.importing = None;
            }
        }
    }
}

/// Actions from a project's sidebar menu.
#[derive(Clone, Copy)]
pub(super) enum ProjectMenu {
    Archive,
    NewChat,
    Open,
    Rename,
    Instructions,
    Memories,
    Folder,
    #[cfg_attr(target_os = "android", allow(dead_code))]
    Export,
    Delete,
}

impl Desktop {
    pub(super) fn project_menu(&mut self, path: &Path, choice: ProjectMenu) {
        match choice {
            ProjectMenu::Archive => self.set_project_archive(path, true),
            ProjectMenu::NewChat => self.new_chat_in(path),
            ProjectMenu::Open => self.open_project(path),
            ProjectMenu::Rename => {
                self.open_project(path);
                if let Some(p) = &self.projects.home {
                    self.projects.details = Some((p.name.clone(), p.description.clone()));
                }
            }
            ProjectMenu::Instructions => {
                self.open_project(path);
                if let Some(p) = &self.projects.home {
                    self.projects.instructions = Some(p.instructions.clone());
                }
            }
            ProjectMenu::Memories => self.show_memories(Some(path.to_owned())),
            ProjectMenu::Folder => {
                let artifacts = path.join("artifacts");
                let target = if artifacts.is_dir() {
                    artifacts
                } else {
                    path.to_path_buf()
                };
                if let Err(e) = super::reveal_folder(&target) {
                    self.notice = format!("Could not open the folder: {e}");
                }
            }
            ProjectMenu::Export => match projects::existing(path) {
                Ok(Some(project)) => {
                    self.dismiss_details();
                    self.projects.exporting = Some(ExportProject { project, files: false, webui: cfg!(target_os="android") });
                }
                Ok(None) => self.notice = "This folder is no longer a Spindle project".into(),
                Err(e) => self.notice = format!("{e:#}"),
            },
            ProjectMenu::Delete => match projects::existing(path) {
                Ok(Some(p)) => {
                    self.dismiss_details();
                    self.projects.deleting = Some(DeleteProject::new(p));
                }
                Ok(None) => self.notice = "This folder is no longer a Spindle project".into(),
                Err(e) => self.notice = format!("{e:#}"),
            },
        }
    }
}
