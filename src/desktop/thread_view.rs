use super::*;
use crate::{
    projects::{self, Project},
    threads::{Action, transcript},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Threads {
    // Only the selected editor is visible. Keep unfinished edits keyed to their chat.
    editing: Option<u64>,
    editors: BTreeMap<u64, Editor>,
    reader: Option<u64>,
    pub(super) archived: bool,
    collapsed: BTreeSet<std::path::PathBuf>,
    projects_hidden: bool,
    asked_to_import: bool,
    #[cfg(not(any(windows, target_os = "android")))]
    import_path: String,
    import_feedback: String,
    title_review: Option<Vec<(bool,crate::conversation_import::titles::Repair)>>,
    #[cfg(not(target_os = "android"))]
    local_import: LocalImport,
    pub(super) migration: super::migration::Import,
}

#[cfg(not(target_os = "android"))]
#[derive(Default)]
struct LocalImport {
    pending: Option<std::sync::mpsc::Receiver<Vec<crate::conversation_import::LocalSession>>>,
    sessions: Vec<crate::conversation_import::LocalSession>,
    source: usize,
    scanned: bool,
    filter: String,
    selected: BTreeSet<String>,
    projects: bool,
}

#[cfg(not(target_os = "android"))]
impl LocalImport {
    fn start(&mut self) {
        self.selected.clear();
        self.sessions.clear();
        self.scanned = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        let source = if self.source == 0 {
            crate::conversation_import::Source::Codex
        } else {
            crate::conversation_import::Source::ClaudeCode
        };
        std::thread::spawn(move || { let _ = tx.send(source.discover()); });
    }

    fn show(&mut self, ui: &mut egui::Ui, state: &crate::state::State) -> Option<String> {
        let mut refresh = !self.scanned;
        ui.horizontal_wrapped(|ui| {
            refresh |= ui.selectable_value(&mut self.source, 0, "Codex").changed();
            refresh |= ui.selectable_value(&mut self.source, 1, "Claude Code").changed();
            refresh |= ui.button("Rescan").clicked();
        });
        if refresh {
            self.start();
        }
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(sessions) => {
                    self.sessions = sessions;
                    self.pending = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    return None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pending = None,
            }
        }
        if self.sessions.is_empty() {
            ui.weak("No local sessions found. For a Claude account export, use Choose file.");
            return None;
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.projects, false, "Conversations");
            ui.selectable_value(&mut self.projects, true, "Projects");
        });
        if self.projects {
            return self.show_projects(ui,state);
        }
        let imported: BTreeSet<&str> = std::iter::once(&state.thread)
            .chain(state.chats.values().map(|chat| &chat.thread))
            .filter_map(|thread| thread.imported_from.as_deref()).collect();
        self.selected.retain(|origin| !imported.contains(origin.as_str()));
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Find a local conversation"));
        let filter = self.filter.to_lowercase();
        let matches = self.sessions.iter().filter(|s| s.title.to_lowercase().contains(filter.trim()));
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Select matches").clicked() {
                self.selected.extend(matches.clone().filter(|s| !imported.contains(s.origin.as_str()))
                    .map(|s| s.origin.clone()));
            }
            if ui.small_button("Clear selection").clicked() {
                self.selected.clear();
            }
        });
        egui::ScrollArea::vertical().id_salt("local-import-results").max_height(290.).show(ui, |ui| {
            for session in matches {
                ui.push_id(&session.origin, |ui| {
                    let already = imported.contains(session.origin.as_str());
                    let mut checked = already || self.selected.contains(&session.origin);
                    let day: chrono::DateTime<chrono::Local> = session.modified.into();
                    let text = format!("{} · {}{}", session.title, day.format("%b %d, %Y"),
                        if already { " · Imported" } else if session.archived { " · Archived" } else { "" });
                    if ui.add_enabled(!already, egui::Checkbox::new(&mut checked, text)).changed() {
                        if checked { self.selected.insert(session.origin.clone()); }
                        else { self.selected.remove(&session.origin); }
                    }
                });
            }
        });
        let count = self.selected.len();
        if ui.add_enabled(count > 0, egui::Button::new(format!("Import selected ({count})"))).clicked() {
            let selected = self.sessions.iter().filter(|s| self.selected.contains(&s.origin))
                .map(crate::conversation_import::Selection::from).collect::<Vec<_>>();
            return Some(format!("/import-chat-local {}", serde_json::json!(selected)));
        }
        None
    }

    fn show_projects(&mut self, ui: &mut egui::Ui, state:&crate::state::State) -> Option<String> {
        let index=crate::conversation_import::membership::Membership::new(state);
        let mut groups = BTreeMap::<&Path, Vec<&crate::conversation_import::LocalSession>>::new();
        for session in &self.sessions {
            if let Some(folder) = &session.workspace {
                groups.entry(folder).or_default().push(session);
            }
        }
        ui.weak("Import a workspace’s conversations together. Spindle adds project metadata to the original folder so the project can use its existing files.");
        if groups.is_empty() {
            ui.weak("No workspace folders were recorded in these sessions.");
        }
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Find a workspace or conversation"));
        let filter=self.filter.trim().to_lowercase();
        let mut selected = None;
        egui::ScrollArea::vertical().id_salt("local-import-projects").max_height(350.).show(ui, |ui| {
            for (folder, sessions) in groups {
                if !filter.is_empty() && !folder.to_string_lossy().to_lowercase().contains(&filter)
                    && !sessions.iter().any(|s|s.title.to_lowercase().contains(&filter)) {continue;}
                ui.push_id(folder, |ui| {
                    ui.group(|ui| {
                        let status=index.status(sessions.iter().map(|s|s.origin.as_str()));
                        let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy();
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(name);
                            ui.weak(status.label());
                            let action=if status.imported==0 {"Import project"}
                                else if status.loose>0 {"Add remaining chats"}
                                else {"Import new chats"};
                            if status.new+status.loose>0 && ui.button(action).clicked() {
                                selected = Some(crate::conversation_import::ProjectSelection {
                                    workspace: folder.to_owned(),
                                    sessions: sessions.iter().filter(|s|!index.assigned(&s.origin)).map(|session| (*session).into()).collect(),
                                });
                            }
                        });
                        if status.loose>0 {ui.weak(format!("{} already imported without a project. Unedited chats can join this folder.",status.loose));}
                        for dest in status.destinations {
                            ui.weak(format!("Imported into {}",projects::display_path(dest)));
                        }
                        let path = projects::display_path(folder);
                        ui.add(egui::Label::new(Text::new(&path).color(muted())).truncate()).on_hover_text(path);
                    });
                });
            }
        });
        selected.map(|project| format!("/import-local-project {}", serde_json::json!(project)))
    }
}

enum Entry<R> {
    ProjectsHeader(usize, bool),
    /// "Chats" with a + for a new chat outside any project.
    ChatsHeader,
    Heading(String, bool),
    Project(std::path::PathBuf, String, usize, bool),
    Row(R),
}

type ThreadRow = (u64, bool, bool, String, String, bool, Option<PathBuf>);

fn thread_entries(
    mut rows: Vec<ThreadRow>,
    library: Option<&[(PathBuf, String)]>,
    archived: bool,
    hidden: bool,
    collapsed: &BTreeSet<PathBuf>,
    leads: &BTreeMap<&std::path::Path, u64>,
) -> Vec<Entry<ThreadRow>> {
    rows.retain(|row| row.2 == archived && row.6.is_some() == library.is_some());
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.3.cmp(&b.3)).then_with(|| b.0.cmp(&a.0)));

    let Some(library) = library else {
        let mut entries = vec![Entry::ChatsHeader];
        let mut group: Option<String> = None;
        for row in rows {
            let heading = if row.1 { "Pinned" } else if row.3.is_empty() { "Recent" } else { &row.3 };
            if group.as_deref() != Some(heading) {
                group = Some(heading.to_owned());
                entries.push(Entry::Heading(heading.to_owned(), false));
            }
            entries.push(Entry::Row(row));
        }
        return entries;
    };
    let known: BTreeSet<_> = library.iter().map(|(path, _)| path.as_path()).collect();
    let mut projects = library.to_vec();
    let mut grouped = BTreeMap::<PathBuf, Vec<ThreadRow>>::new();
    for row in rows {
        if let Some(path) = &row.6 {
            if let Some(mine) = grouped.get_mut(path) {
                mine.push(row);
            } else {
                if !known.contains(path.as_path()) {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    projects.push((path.clone(), name));
                }
                grouped.insert(path.clone(), vec![row]);
            }
        }
    }

    let mut entries = Vec::new();
    if !archived || !projects.is_empty() {
        entries.push(Entry::ProjectsHeader(projects.len(), hidden));
    }
    if !hidden {
        for (path, name) in projects {
            let mut mine = grouped.remove(&path).unwrap_or_default();
            if archived && mine.is_empty() { continue; }
            if let Some(lead) = leads.get(path.as_path())
                && let Some(pos) = mine.iter().position(|row| row.0 == *lead)
            {
                mine[..=pos].rotate_right(1);
            }
            let closed = collapsed.contains(&path);
            entries.push(Entry::Project(path, name, mine.len(), closed));
            if !closed { entries.extend(mine.into_iter().map(Entry::Row)); }
        }
    }
    entries
}
struct Editor {
    title: String,
    saved_title: String,
    focus_name: bool,
    model: String,
    saved_model: String,
    section: String,
    saved_section: String,
    projects: Vec<Project>,
    project: Option<PathBuf>,
    saved_project: Option<PathBuf>,
    confirm_delete: bool,
    delete_everywhere: bool,
    feedback: String,
}
pub(super) fn action(tx: &UnboundedSender<String>, id: u64, a: Action) {
    let _ = tx.send(format!(
        "/thread {id} {}",
        serde_json::to_string(&a).expect("Serializable thread action")
    ));
}
/// A clickable, left-aligned sidebar label that leaves room for one trailing button.
fn left_label(ui: &mut egui::Ui, text: Text) -> egui::Response {
    left_label_with(ui, text, 1)
}

/// A left-aligned sidebar label that leaves room for `buttons` trailing icon buttons.
fn left_label_with(ui: &mut egui::Ui, text: Text, buttons: usize) -> egui::Response {
    let width =
        (ui.available_width() - buttons as f32 * (32. + ui.spacing().item_spacing.x)).max(30.);
    ui.allocate_ui_with_layout(
        egui::vec2(width, 27.),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(egui::vec2(width, 27.));
            ui.add(
                egui::Label::new(text)
                    .truncate()
                    .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
        },
    )
    .inner
}

pub(super) fn thread_button(
    ui: &mut egui::Ui,
    title: Text,
    size: egui::Vec2,
    selected: bool,
) -> egui::Response {
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Min),
        |ui| {
            ui.spacing_mut().button_padding = egui::vec2(4., 5.);
            let inactive = &mut ui.visuals_mut().widgets.inactive;
            inactive.weak_bg_fill = Color::TRANSPARENT;
            inactive.bg_stroke = egui::Stroke::NONE;
            ui.add(
                egui::Button::new(title)
                    .truncate()
                    .frame(true)
                    .corner_radius(8)
                    .selected(selected)
                    .min_size(size),
            )
        },
    )
    .inner
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowStatus {
    Approval,
    Responding,
    Working,
    Unread,
}

pub(super) fn row_status(view: &crate::engine::View, id: u64, working: bool, waiting: bool, unread: bool) -> Option<RowStatus> {
    let remote = view.remote_threads.get(&id);
    if waiting || remote.is_some_and(|r| r.work.permission.is_some()) {
        Some(RowStatus::Approval)
    } else if view.reply_in(id).is_some() || remote.is_some_and(|r| !r.reconnecting && r.work.status == "Responding") {
        Some(RowStatus::Responding)
    } else if working {
        Some(RowStatus::Working)
    } else {
        unread.then_some(RowStatus::Unread)
    }
}

impl RowStatus {
    pub(super) fn paint(self, ui: &egui::Ui, rect: egui::Rect) -> &'static str {
        let center = rect.center();
        let square = |side| egui::Rect::from_center_size(center, egui::Vec2::splat(side));
        let animate = matches!(self, Self::Responding | Self::Working)
            && ui.is_rect_visible(rect) && ui.style().animation_time > 0.;
        let time = if animate {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
            ui.input(|i| i.time) as f32
        } else { 0. };
        match self {
            Self::Approval => {
                draw(ui, Icon::Shield, square(17.), accent());
                "Waiting for your approval"
            }
            Self::Responding => {
                let wave = (time * 3.8).sin();
                draw(ui, Icon::Brain, square(17. + wave * 1.4), accent().gamma_multiply(0.84 + wave * 0.16));
                "Model responding"
            }
            Self::Working => {
                let points = (0..=16).map(|i| center + egui::Vec2::angled(time * 4.5 + i as f32 * 0.30) * 5.5).collect();
                ui.painter().add(egui::Shape::line(points, egui::Stroke::new(1.8_f32, accent())));
                "Working"
            }
            Self::Unread => {
                ui.painter().circle_filled(center, 3.5, accent());
                "Unread"
            }
        }
    }
}

pub(super) fn status_slot(ui: &mut egui::Ui, status: Option<RowStatus>) {
    if let Some(status) = status {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(16., 24.), egui::Sense::hover());
        response.on_hover_text(status.paint(ui, rect));
    }
}

pub(super) fn menu_item(ui: &mut egui::Ui, icon: Icon, label: &str) -> bool {
    control(ui, icon, label, egui::vec2(ui.available_width().min(188.), 30.), false).clicked()
}

fn row_options(ui: &mut egui::Ui, toggle: bool, title: &str, items: impl FnOnce(&mut egui::Ui)) {
    let id = ui.id();
    let slot = egui::Id::new("sidebar-row-options");
    let selected = ui.data(|data| data.get_temp::<egui::Id>(slot));
    if toggle {
        ui.data_mut(|data| {
            if selected == Some(id) {
                data.remove::<egui::Id>(slot);
            } else {
                data.insert_temp(slot, id);
            }
        });
    }
    if ui.data(|data| data.get_temp::<egui::Id>(slot)) == Some(id) {
        ui.group(|ui| {
            if super::panel_header(ui, title, "Close") {
                ui.data_mut(|data| data.remove::<egui::Id>(slot));
            } else {
                items(ui);
            }
        });
    }
}

fn close_row_options(ui: &egui::Ui) {
    ui.data_mut(|data| data.remove::<egui::Id>(egui::Id::new("sidebar-row-options")));
}

fn export_transcript(
    view: &crate::engine::View,
    id: u64,
    preview: &tokio::sync::watch::Receiver<crate::ollama::ReplyPreview>,
) -> anyhow::Result<Option<PathBuf>> {
    let partial = view.preview_for(id, &view.preview_stream(id, preview).borrow()).to_owned();
    let bytes = crate::conversation_export::archive(&view.state, id, (!partial.is_empty()).then_some((id, partial.as_str())))?;
    let name = format!("Spindle-chat-{id}-{}.json", chrono::Utc::now().format("%Y%m%d-%H%M%S%.3f"));
    #[cfg(target_os = "android")]
    return crate::android::download_file(&name, &bytes).map(|path| Some(path.into()));
    #[cfg(windows)]
    let Some(path) = rfd::FileDialog::new()
        .set_title("Export a plaintext conversation archive")
        .set_file_name(name)
        .add_filter("Spindle conversation archive", &["json"])
        .save_file()
    else {
        return Ok(None);
    };
    #[cfg(target_os = "linux")]
    let path = {
        let home = std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("Downloads folder is unavailable"))?;
        let folder = PathBuf::from(home).join("Downloads");
        std::fs::create_dir_all(&folder)?;
        folder.join(name)
    };
    #[cfg(any(windows, target_os = "linux"))]
    {
        crate::tools::write_generated(&path, &bytes, cfg!(windows))?;
        Ok(Some(path))
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
    anyhow::bail!("Conversation export is unavailable on this platform")
}

fn export_message(result: anyhow::Result<Option<PathBuf>>) -> String {
    match result {
        Ok(Some(path)) => format!("Exported to {}", projects::display_path(&path)),
        Ok(None) => String::new(),
        Err(err) => format!("Could not export the conversation: {err:#}"),
    }
}
pub(super) fn deletion_scope(ui: &mut egui::Ui, scope: crate::threads::DeleteScope, everywhere: &mut bool) {
    use crate::threads::DeleteScope;
    if scope != DeleteScope::Origin { *everywhere = false; }
    match scope {
        DeleteScope::Origin => {
            ui.strong("This is the original syncing device.");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(everywhere, false, "This device only");
                ui.radio_value(everywhere, true, "All devices");
            });
            if *everywhere {
                ui.colored_label(ui.visuals().warn_fg_color, "Other devices remove their copies when they next sync.");
            } else {
                ui.weak("Other copies stay available. Sync will keep this copy off this device.");
            }
        }
        DeleteScope::Replica => {
            ui.label("This device only. Deleting everywhere requires the original syncing device.");
        }
        DeleteScope::Local => { ui.weak("This device only."); }
    }
}

impl Editor {
    fn changed(&self) -> bool {
        self.title != self.saved_title
            || self.section != self.saved_section
            || self.model != self.saved_model
            || self.project != self.saved_project
    }

    fn refresh_project(&mut self, current: Option<&std::path::Path>) {
        if self.project == self.saved_project {
            self.project = current.map(Into::into);
        }
        self.saved_project = current.map(Into::into);
    }

    fn refresh_fields(&mut self, title: &str, section: &str, model: &str) {
        // Keep the user's edits when the first reply supplies a title or sync updates the thread.
        for (field, saved, current) in [
            (&mut self.title, &mut self.saved_title, title),
            (&mut self.section, &mut self.saved_section, section),
            (&mut self.model, &mut self.saved_model, model),
        ] {
            if field == saved {
                current.clone_into(field);
            }
            current.clone_into(saved);
        }
    }

    fn delete_confirmation(
        &mut self,
        ui: &mut egui::Ui,
        id: u64,
        label: &str,
        work: (usize, usize),
        scope: crate::threads::DeleteScope,
        tx: &UnboundedSender<String>,
    ) {
        let danger = |label| Text::new(label).color(Color::LIGHT_RED);
        let (tasks, schedules) = work;
        ui.strong(format!(
            "Delete “{}”?",
            label.chars().take(60).collect::<String>()
        ));
        ui.label(format!("Removes this chat, including {tasks} queued or running tasks and {schedules} schedules. Earlier encrypted revisions and saved files stay on disk."));
        deletion_scope(ui, scope, &mut self.delete_everywhere);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Keep conversation").clicked() {
                self.confirm_delete = false;
            }
            if ui.button(danger(if self.delete_everywhere { "Delete on all devices" } else { "Delete conversation" })).clicked() {
                action(tx, id, if self.delete_everywhere { Action::DeleteEverywhere } else { Action::Delete });
                self.confirm_delete = false;
            }
        });
    }
}
impl Threads {
    pub(super) fn show_project(&mut self, path: &std::path::Path) {
        self.projects_hidden = false;
        self.archived = false;
        self.collapsed.remove(path);
    }

    pub(super) fn open_import_request(&mut self, source: &str) {
        self.asked_to_import = true;
        #[cfg(not(target_os = "android"))]
        {
            self.local_import.source = usize::from(source == "claude");
            self.local_import.scanned = false;
            self.local_import.projects = false;
        }
        #[cfg(target_os = "android")]
        let _ = source;
    }

    pub(super) fn has_editor(&self) -> bool {
        self.reader.is_some() || self.editing.is_some()
    }

    pub(super) fn leave_panel(&mut self) {
        self.reader = None;
        if let Some(id) = self.editing.take()
            && let Some(editor) = self.editors.get_mut(&id)
        {
            editor.confirm_delete = false;
            if !editor.changed() {
                self.editors.remove(&id);
            }
        }
    }

    pub fn observe(&mut self, v: &View) {
        self.asked_to_import &= v.import_request_pending;
        if v.notice.starts_with("Imported ") && v.notice.contains("conversation") {
            self.import_feedback.clone_from(&v.notice);
        } else if (v.notice.starts_with("Updated ") && v.notice.contains("imported conversation title"))
            || (self.import_feedback.starts_with("Importing ") && v.notice.starts_with("Error:")) {
            self.import_feedback.clone_from(&v.notice);
        }
        self.editors.retain(|id, e| {
            if v.state.thread_data(*id).is_none() {
                return false;
            }
            if v.notice.starts_with(&format!("Thread #{id} · "))
                || v.notice.starts_with(&format!("Error: Thread #{id}:"))
            {
                e.feedback = v.notice.clone();
            }
            true
        });
        self.reader = self.reader.filter(|id| v.state.thread_data(*id).is_some());
        self.editing = self.editing.filter(|id| self.editors.contains_key(id));
    }
}
impl Desktop {
    pub(super) fn edit_thread(&mut self, id: u64) {
        self.dismiss_details();
        let Some((thread, history)) = self.view.state.thread_data(id) else {
            return;
        };
        self.threads.editing = Some(id);
        if let Some(editor) = self.threads.editors.get_mut(&id) {
            editor.focus_name = !cfg!(target_os = "android");
            return;
        }
        let title = thread.label(history).to_owned();
        let model = if id == self.view.state.chat_id {
            &self.view.state.model
        } else {
            &thread.model
        };
        let current = projects::existing(&self.root).ok().flatten();
        let library = projects::library(current.as_ref());
        let mut feedback = String::new();
        let projects = library
            .unwrap_or_else(|e| {
                feedback = e.to_string();
                vec![]
            })
            .into_iter()
        .filter(|p| p.path != self.root && !self.view.state.archived_projects.contains(&p.path))
            .collect();
        self.threads.editors.insert(
            id,
            Editor {
                saved_title: title.clone(),
                focus_name: !cfg!(target_os = "android"),
                title,
                saved_model: model.clone(),
                model: model.clone(),
                saved_section: thread.section.clone(),
                section: thread.section.clone(),
                projects,
                project: thread.project.clone(),
                saved_project: thread.project.clone(),
                confirm_delete: false,
                delete_everywhere: false,
                feedback,
            },
        );
    }

    pub(super) fn thread_list(&mut self, ui: &mut egui::Ui, projects: bool) {
        if projects { self.poll_claude_outline(ui.ctx()); }
        let mut open_chat = None;
        let mut branch = None;
        let mut read = None;
        let mut edit = None;
        let mut delete_dialog = None;
        let state = &self.view.state;
        let mut families = state.prompt_families();
        // An edited prompt opens a new version. Keep the orchestrator and its
        // tasks accessible even when a newer version is selected.
        if projects {
            families.retain(|id, _| !state.thread_data(*id).is_some_and(|(t, _)| t.project_lead));
        }
        let mut representatives = BTreeMap::new();
        let mut unread_families = BTreeSet::new();
        let mut working_families = BTreeSet::new();
        for (&id, &family) in &families {
            if !state.thread_data(id).is_some_and(|(t, _)| t.project.is_some() == projects
                && t.archived == self.threads.archived
                && !t.project.as_ref().is_some_and(|p| state.archived_projects.contains(p))) {
                continue;
            }
            let shown = representatives.entry(family).or_insert(id);
            if id == state.chat_id || (*shown != state.chat_id && id > *shown) {
                *shown = id;
            }
            if state.unread.contains(&id) {
                unread_families.insert(family);
            }
            if self.view.working_in(id) {
                working_families.insert(family);
            }
        }
        let rows: Vec<_> = std::iter::once(state.chat_id)
            .chain(state.chats.keys().copied())
            .filter_map(|id| {
                let family = families.get(&id);
                if family.and_then(|family| representatives.get(family)).is_some_and(|shown| *shown != id) {
                    return None;
                }
                let (t, h) = state.thread_data(id)?;
                if t.project.is_some() != projects || t.project.as_ref().is_some_and(|p| state.archived_projects.contains(p)) {
                    return None;
                }
                let visible = id != state.chat_id
                    || t.started
                    || !h.is_empty()
                    || !t.title.is_empty()
                    || t.pinned
                    || !t.section.is_empty()
                    || t.project.is_some()
                    || !state.goal.is_empty()
                    || state.thread_work(id) != (0, 0);
                visible.then(|| {
                    (
                        id,
                        t.pinned,
                        t.archived,
                        t.section.clone(),
                        t.label(h).to_owned(),
                        state.unread.contains(&id) || family.is_some_and(|family| unread_families.contains(family)),
                        t.project.clone(),
                    )
                })
            })
            .collect();
        let mut manage_archive = false;
        if self.threads.archived || rows.iter().any(|r| r.2) {
            ui.horizontal_wrapped(|ui| {
                ui.strong(if self.threads.archived { "Archive" } else { "Threads" });
                let label = if self.threads.archived {
                    "Show threads"
                } else {
                    "Archive"
                };
                if ui.small_button(label).clicked() {
                    self.threads.archived = !self.threads.archived;
                }
                if ui.small_button("Manage").on_hover_text(Hotkey::Archive.hint(&state.preferences, "Manage archived projects and chats")).clicked() {
                    manage_archive = true;
                }
            });
        } else if projects && !state.archived_projects.is_empty() {
            manage_archive = ui.link("View archive").clicked();
        }
        let archived = self.threads.archived;
        // Both tabs need the library for the Move to project menu.
        let library: Vec<_> = self
            .projects
            .recent
            .iter()
            .filter(|p| p.path != self.root && !state.archived_projects.contains(&p.path))
            .map(|p| (p.path.clone(), p.name.clone()))
            .collect();
        let dynamic: BTreeMap<_, _> = if projects {
            state.project_leads().collect()
        } else { Default::default() };
        let groups = if projects && !archived && !self.threads.projects_hidden {
            super::connected::saved::collect(ui, self, rows.iter().map(|r| r.0))
        } else { Default::default() };
        let mut saved_project = None;
        let mut folded = BTreeSet::new();
        let entries = thread_entries(
            rows, projects.then_some(library.as_slice()), archived,
            self.threads.projects_hidden, &self.threads.collapsed, &dynamic,
        );
        let mut toggle = None;
        let mut start_in = None;
        let mut toggle_projects = false;
        let mut manage = false;
        let mut new_chat = false;
        let mut open_home = None;
        let mut project_menu = None;
        // Chats with work in progress show a spinner instead of their options icon; chats
        // waiting for an approval show a dot.
        let waiting = crate::attention::waiting(&self.view);
        let mut helper = None;
        ui.scope(|ui| {
            for entry in entries {
                let (id, pinned, _, _, title, unread, in_project) = match entry {
                    Entry::ProjectsHeader(count, hidden) => {
                        ui.add_space(4.);
                        ui.horizontal(|ui| {
                            let label = Text::new(if hidden {
                                format!("Projects  ·  {count}")
                            } else {
                                "Projects".to_owned()
                            })
                            .size(14.)
                            .strong();
                            if left_label(ui, label)
                                .on_hover_text(if hidden {
                                    "Show projects"
                                } else {
                                    "Hide projects"
                                })
                                .clicked()
                            {
                                toggle_projects = true;
                            }
                        if small(ui, Icon::New, &Hotkey::CreateProject.hint(&state.preferences, "Create a project")) {
                                manage = true;
                            }
                        });
                        continue;
                    }
                    Entry::ChatsHeader => {
                        ui.add_space(4.);
                        ui.horizontal(|ui| {
                            left_label_with(ui, Text::new("Chats").size(14.).strong(), 1);
                            if small(ui, Icon::New, &Hotkey::NewChat.hint(&self.view.state.preferences,"New chat outside any project")) {
                                new_chat = true;
                            }
                        });
                        continue;
                    }
                    Entry::Heading(text, major) => {
                        let text = Text::new(text).color(muted());
                        ui.label(if major {
                            text.size(12.).strong()
                        } else {
                            text.size(11.)
                        });
                        continue;
                    }
                    Entry::Project(path, name, count, collapsed) => {
                        let count = super::connected::saved::entry_count(&groups, &path, count);
                        let has_lead = dynamic.contains_key(path.as_path());
                        let branching = has_lead || groups.contains_key(&path);
                        ui.push_id(("project", &path), |ui| {
                            let options = ui
                                .horizontal(|ui| {
                                    let (rect, icon) = ui.allocate_exact_size(
                                        egui::vec2(18., 18.),
                                        egui::Sense::click(),
                                    );
                                    draw(
                                        ui,
                                        if branching { Icon::DynamicProject } else { Icon::Folder },
                                        rect,
                                        if collapsed { muted() } else { accent() },
                                    );
                                    if icon
                                        .on_hover_text(if branching {
                                            "Dynamic project · Expand the main conversation to see delegated tasks"
                                        } else if collapsed {
                                            "Show chats"
                                        } else {
                                            "Hide chats"
                                        })
                                        .clicked()
                                    {
                                        toggle = Some(path.clone());
                                    }
                                    let label = if count == 0 {
                                        name.clone()
                                    } else {
                                        format!("{name}  ·  {count}")
                                    };
                                    super::remote_work::indicator(ui,&self.view,crate::sync::placement::Scope::Project(path.clone()));
                                    let row = left_label_with(
                                        ui,
                                        Text::new(label).size(14.).strong(),
                                        2,
                                    );
                                    let secondary = row.secondary_clicked();
                                    if row
                                        .on_hover_text(projects::display_path(&path))
                                        .clicked()
                                    {
                                        open_home = Some(path.clone());
                                    }
                                    if small(ui, if has_lead { Icon::Chevron } else { Icon::New },
                                        if has_lead { "Open main thread" } else { "New chat in this project" }) {
                                        start_in = Some(path.clone());
                                    }
                                    small(ui, Icon::More, "Project options") || secondary
                                })
                                .inner;
                            row_options(ui, options, "Project options", |ui| {
                                use super::project_view::ProjectMenu as M;
                                let mut pick = |m| project_menu = Some((path.clone(), m));
                                if menu_item(ui, Icon::New, if has_lead { "Open main thread" } else { "New chat in project" }) {
                                    pick(M::NewChat);
                                }
                                if menu_item(ui, Icon::Folder, "Open project page") {
                                    pick(M::Open);
                                }
                                if menu_item(
                                    ui,
                                    Icon::Chevron,
                                    if collapsed {
                                        "Show chats"
                                    } else {
                                        "Hide chats"
                                    },
                                ) {
                                    toggle = Some(path.clone());
                                }
                                ui.separator();
                                if menu_item(ui, Icon::Rename, "Rename or edit goal…") {
                                    pick(M::Rename);
                                }
                                if menu_item(ui, Icon::Reader, "Instructions…") {
                                    pick(M::Instructions);
                                }
                                if menu_item(ui, Icon::Memory, "Memories…") {
                                    pick(M::Memories);
                                }
                                if menu_item(ui, Icon::Folder, "Show in folder") {
                                    pick(M::Folder);
                                }
                                if menu_item(ui, Icon::Copy, "Copy folder path") {
                                    ui.ctx().copy_text(projects::display_path(&path));
                                }
                                #[cfg(not(target_os = "android"))]
                                if menu_item(ui, Icon::Archive, "Export project…") {
                                    pick(M::Export);
                                }
                                ui.separator();
                                if menu_item(ui, Icon::Archive, "Archive project") {
                                    pick(M::Archive);
                                }
                                if menu_item(ui, Icon::Trash, "Delete project…") {
                                    pick(M::Delete);
                                }
                            });
                            if project_menu.is_some() {
                                close_row_options(ui);
                            }
                            if !collapsed && groups.contains_key(&path) {
                                ui.indent("claude", |ui| {
                                    super::connected::saved::controls(ui, &self.view, &path, &groups, &mut saved_project, &mut folded);
                                });
                            }
                        });
                        continue;
                    }
                    Entry::Row(r) if folded.contains(&r.0) => continue,
                    Entry::Row(r) => r,
                };
                let title = in_project.as_deref()
                    .and_then(|path|super::connected::saved::display_title(&groups,path,id))
                    .map(str::to_owned).unwrap_or(title);
                let working = self.view.working_in(id)
                    || families.get(&id).is_some_and(|family| working_families.contains(family));
                ui.push_id(id, |ui| {
                    let Some((thread, _)) = state.thread_data(id) else { return };
                    let runs = thread.helper_runs.as_slice();
                    let mut expanded = false;
                    let options = ui
                        .horizontal(|ui| {
                            if in_project.is_some() {
                                ui.add_space(18.);
                            }
                            ui.spacing_mut().item_spacing.x = 3.;
                            let mobile = mobile_navigation(ui.ctx());
                            let height = if mobile { 38. } else { 32. };
                            let band = egui::Rect::from_min_size(ui.available_rect_before_wrap().min,
                                egui::vec2(ui.available_width(), height));
                            let show_menu = !cfg!(target_os = "android")
                                && ui.rect_contains_pointer(band)
                                && ui.input(|i| i.pointer.hover_pos().is_some() && !i.any_touches());
                            let status = row_status(&self.view, id, working, waiting.contains_key(&id), unread);
                            status_slot(ui, status);
                            let label = Text::new(&title).size(14.);
                            let label = if unread { label.strong().color(accent()) } else { label };
                            let badge = super::source_badge::Badge::for_chat(state, id);
                            let gap = ui.spacing().item_spacing.x;
                            let extra = badge.map_or(0., |b| b.width() + gap)
                                + super::remote_work::chat_width(ui, &self.view, id)
                                + if show_menu { 26. + gap } else { 0. }
                                + if runs.is_empty() { 0. } else { 20. + gap };
                            let width = (ui.available_width() - extra).max(16.);
                            let r = thread_button(ui, label, egui::vec2(width, height),
                                id == state.chat_id && self.page == Page::Chat).on_hover_text(&title);
                            let context = r.secondary_clicked() || r.long_touched();
                            if r.clicked() && !context {
                                open_chat = Some(id);
                            }
                            if let Some(badge) = badge { badge.show(ui); }
                            super::remote_work::indicator(ui, &self.view, crate::sync::placement::Scope::Chat(id));
                            let more = if show_menu {
                                let dots = ui.add_sized(egui::vec2(26., height),
                                    egui::Button::new("").frame(false)).on_hover_text("Conversation options");
                                draw(ui, Icon::More, egui::Rect::from_center_size(dots.rect.center(), egui::Vec2::splat(18.)), muted());
                                dots.clicked()
                            } else { false };
                            if !runs.is_empty() {
                                expanded = super::helper_activity::toggle(ui, id, runs, thread.project_lead);
                            }
                            more || context
                        })
                        .inner;
                    row_options(ui, options, "Conversation options", |ui| {
                        if menu_item(ui, Icon::Rename, "Rename…") {
                            edit = Some(id);
                        }
                        if menu_item(ui, Icon::Settings, "Conversation settings") {
                            edit = Some(id);
                        }
                        if menu_item(ui, Icon::Pin, if pinned { "Unpin" } else { "Pin" }) {
                            action(&self.tx, id, Action::Pin(!pinned));
                        }
                        if menu_item(
                            ui,
                            Icon::Chat,
                            if unread {
                                "Mark as read"
                            } else {
                                "Mark as unread"
                            },
                        ) {
                            action(&self.tx, id, Action::Unread(!unread));
                        }
                        egui::CollapsingHeader::new("Move to project").show(ui, |ui| {
                            for (path, name) in &library {
                                if in_project.as_ref() == Some(path) {
                                    continue;
                                }
                                if ui.button(name).clicked() {
                                    action(
                                        &self.tx,
                                        id,
                                        Action::SetProject(Some(path.clone())),
                                    );
                                }
                            }
                            if library.is_empty() {
                                ui.weak("No projects yet");
                            }
                            if in_project.is_some() {
                                ui.separator();
                                if ui.button("Remove from project").clicked() {
                                    action(&self.tx, id, Action::SetProject(None));
                                }
                            }
                        });
                        ui.separator();
                        if menu_item(ui, Icon::Swarm, "Branch conversation") {
                            branch = Some(id);
                        }
                        if menu_item(ui, Icon::Reader, "Read conversation") {
                            read = Some(id);
                        }
                        if menu_item(ui, Icon::Queue, "Copy conversation") {
                            if let Some((_, h)) = state.thread_data(id) {
                                ui.ctx().copy_text(transcript(&title, h));
                            }
                        }
                        if menu_item(ui, Icon::Reader, "Export conversation…") {
                            let result = export_transcript(&self.view, id, &self.preview);
                            let notice = export_message(result);
                            if !notice.is_empty() { self.notice = notice; }
                            close_row_options(ui);
                        }
                        if menu_item(
                            ui,
                            Icon::Archive,
                            if self.threads.archived { "Restore" } else { "Archive" },
                        ) {
                            action(&self.tx, id, Action::Archive(!self.threads.archived));
                        }
                        if menu_item(ui, Icon::Trash, "Delete…") {
                            edit = Some(id);
                            delete_dialog = Some(id);
                        }
                    });
                    if edit == Some(id) || read == Some(id) {
                        close_row_options(ui);
                    }
                    let selected = if self.page == Page::Subagent { self.main_helper.as_ref() } else { None };
                    if expanded && let Some(key) = super::helper_activity::children(ui, id, runs, selected, thread.project_lead) {
                        helper = Some((id, key));
                    }
                });
            }
        });
        if manage_archive {
            self.threads.archived = false;
            self.navigate_to(Page::Archive);
        }
        if let Some(request) = saved_project {
            self.open_claude_project(request);
        } else if let Some(id) = open_chat {
            self.open_conversation(id);
        }
        if let Some(id) = branch {
            self.navigate_to(Page::Chat);
            action(&self.tx, id, Action::Branch);
        }
        if let Some(id) = read {
            self.dismiss_details();
            self.threads.reader = Some(id);
            action(&self.tx, id, Action::Unread(false));
        }
        if let Some((id, key)) = helper { self.open_subagent(id, key); }
        if toggle_projects {
            self.threads.projects_hidden = !self.threads.projects_hidden;
        }
        if manage {
            self.dismiss_details();
            self.projects.start_create();
        }
        if new_chat {
            self.new_conversation();
        }
        if let Some((path, choice)) = project_menu {
            self.project_menu(&path, choice);
        }
        if let Some(path) = open_home {
            self.threads.collapsed.remove(&path);
            self.open_project(&path);
        }
        if let Some(path) = toggle {
            if !self.threads.collapsed.remove(&path) {
                self.threads.collapsed.insert(path);
            }
        }
        if let Some(path) = start_in {
            self.new_chat_in(&path);
        }
        if let Some(id) = edit {
            self.edit_thread(id);
        }
        if let Some(id) = delete_dialog {
            if let Some(e) = self.threads.editors.get_mut(&id) {
                e.confirm_delete = true;
                e.delete_everywhere = false;
            }
        }
    }

    pub(super) fn thread_windows(&mut self, ui: &mut egui::Ui) {
        let state = &self.view.state;
        let ime = &mut self.android_ime;
        let active = self.threads.editing;
        let mut handoff = None;
        self.threads.editors.retain(|&id, editor| {
            if Some(id) != active {
                return true;
            }
            let Some((info, history)) = state.thread_data(id) else {
                return false;
            };
            let label = info.label(history);
            let model = if id == state.chat_id {
                &state.model
            } else {
                &info.model
            };
            editor.refresh_fields(label, &info.section, model);
            editor.refresh_project(info.project.as_deref());
            if editor.confirm_delete {
                let mut open = true;
                super::detail_panel(ui, "Delete conversation?", "Back", &mut open, |ui| {
                    ui.push_id(("delete-conversation", id), |ui| {
                        editor.delete_confirmation(ui, id, label, state.thread_work(id), state.delete_scope(id), &self.tx);
                    });
                });
                if !open {
                    editor.confirm_delete = false;
                }
                return true;
            }
            let (mut save, mut cancel) = (false, false);
            let mut open = true;
            super::detail_panel(ui, "Conversation settings", "Back", &mut open, |ui| {
                    let place = info
                        .project
                        .as_deref()
                        .and_then(|p| editor.projects.iter().find(|q| q.path == p))
                        .map(|p| format!(" · in {}", p.name))
                        .unwrap_or_default();
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(format!("{} messages{place}", history.len()));
                        if let Some(badge) = super::source_badge::Badge::for_chat(state, id) {
                            badge.show(ui);
                            ui.label(badge.description());
                        }
                    });
                    ui.add_space(10.);
                    egui::ScrollArea::vertical()
                        .max_height((ui.available_height() - 78.).max(90.))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let heading = |ui: &mut egui::Ui, text: &str| {
                                ui.label(Text::new(text).strong().size(14.));
                            };
                            heading(ui, "Name");
                            let field = ime.field(
                                ui, "thread-name", &mut editor.title,
                                super::android_ime::Field { limit: 100, ..Default::default() },
                                |field| field
                                    .background_color(raised())
                                    .margin(egui::Margin::symmetric(10, 8))
                                    .desired_width(f32::INFINITY),
                            );
                            if std::mem::take(&mut editor.focus_name) {
                                field.request_focus();
                            }
                            ui.add_space(8.);
                            let field_width = (ui.available_width() - 86.).clamp(90., 280.);
                            egui::Grid::new(("thread-settings-grid", id))
                                .num_columns(2)
                                .spacing([14., 10.])
                                .show(ui, |ui| {
                                    heading(ui, "Model");
                                    let selected = if editor.model.is_empty() {
                                        "Select model".to_owned()
                                    } else {
                                        route(&editor.model).1.to_owned()
                                    };
                                    crate::widgets::InlineChoice::from_id_salt(("thread-model", id))
                                        .selected_text(selected)
                                        .width(field_width)
                                        .show_ui(ui, |ui| {
                                            for model in &self.view.models {
                                                if !state.hidden_models.contains(model)
                                                    || *model == editor.model
                                                {
                                                    ui.selectable_value(
                                                        &mut editor.model,
                                                        model.clone(),
                                                        model,
                                                    );
                                                }
                                            }
                                        })
                                        .response
                                        .on_hover_text("Model for the next message in this conversation");
                                    ui.end_row();
                                    heading(ui, "Project");
                                    let shown = editor
                                        .project
                                        .as_deref()
                                        .map(|p| {
                                            editor
                                                .projects
                                                .iter()
                                                .find(|q| q.path == p)
                                                .map(|q| q.name.clone())
                                                .unwrap_or_else(|| {
                                                    p.file_name()
                                                        .unwrap_or_default()
                                                        .to_string_lossy()
                                                        .into_owned()
                                                })
                                        })
                                        .unwrap_or_else(|| "No project".into());
                                    crate::widgets::InlineChoice::from_id_salt(("thread-project", id))
                                        .selected_text(shown)
                                        .width(field_width)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(&mut editor.project, None, "No project");
                                            for p in &editor.projects {
                                                ui.selectable_value(
                                                    &mut editor.project,
                                                    Some(p.path.clone()),
                                                    &p.name,
                                                )
                                                .on_hover_text(projects::display_path(&p.path));
                                            }
                                        })
                                        .response
                                        .on_hover_text("New files from this conversation go to the project's artifacts folder");
                                    ui.end_row();
                                    heading(ui, "Section");
                                    ime.field(
                                        ui, "thread-section", &mut editor.section,
                                        super::android_ime::Field { limit: 48, ..Default::default() },
                                        |field| field
                                            .hint_text("Groups this chat in the sidebar")
                                            .background_color(raised())
                                            .desired_width(field_width),
                                    );
                                    ui.end_row();
                                });
                            ui.add_space(12.);
                            heading(ui, "Conversation analytics");
                            self.analytics.chat(ui, state, id);
                            ui.add_space(12.);
                            heading(ui, "Context compaction");
                            let default = state.default_compaction(id);
                            let mut inherit = info.compaction.is_none();
                            if ui
                                .checkbox(&mut inherit, format!("Use the default ({})", default.label()))
                                .changed()
                            {
                                action(&self.tx, id, Action::Compaction((!inherit).then_some(default)));
                            }
                            if !inherit {
                                let mut policy = info.compaction.unwrap_or(default);
                                if settings::compaction_controls(ui, &mut policy) {
                                    action(&self.tx, id, Action::Compaction(Some(policy)));
                                }
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .small_button("Compact now")
                                    .on_hover_text("Summarize older messages before the next request")
                                    .clicked()
                                {
                                    action(&self.tx, id, Action::CompactNow);
                                }
                                if id == state.chat_id && ui.small_button("Rebuild with model")
                                    .on_hover_text(format!("Send the full conversation text in parts to {}. Uses model quota. Keeps the old summary until complete.",state.model))
                                    .clicked() {
                                    let _ = self.tx.send("/summary".into());
                                }
                                if !cfg!(target_os = "android") && id == state.chat_id
                                    && !history.is_empty() && !state.libraries.enabled.is_empty()
                                    && ui.add_enabled(
                                        state.libraries.sending.is_none() && !state.libraries.branching,
                                        egui::Button::new("Hand off…").small(),
                                    ).on_hover_text("Preview a transfer to a connected conversation").clicked()
                                {
                                    handoff = Some(id);
                                }
                                if let Some(summary) = &info.summary {
                                    ui.weak(format!("{} messages summarized", summary.covered));
                                }
                            });
                            ui.add_space(10.);
                            heading(ui, "Source file size");
                            ui.weak("Automatic keeps a smaller recommendation while you switch models. The size is guidance for new files.");
                            let window = (id == state.chat_id).then(|| self.view.prompt_context.as_ref()
                                .and_then(|p| p.guidance).map(|guidance| guidance.window)).flatten()
                                .or_else(|| info.turns.values().rev().find_map(|turn| turn.window));
                            if let Some(command) = super::prompt_context::source_size_picker(
                                ui, id, false, info.project.is_some(), info.source_size_policy, window,
                            ) {
                                let _ = self.tx.send(command);
                            }
                            if let Some(project) = info.project.as_ref()
                                && let Some(command) = super::prompt_context::source_size_picker(
                                    ui, id, true, true, state.project_source_sizes.get(project).copied(), window,
                                )
                            {
                                let _ = self.tx.send(command);
                            }
                            if let Some(summary) = &info.summary {
                                egui::CollapsingHeader::new(Text::new("View summary").size(13.).color(muted()))
                                    .id_salt(("thread-summary", id))
                                    .show(ui, |ui| {
                                        ui.label(Text::new(&summary.text).size(13.));
                                    });
                            }
                            if state.space.as_ref().is_some_and(|s| s.chats.contains_key(&id))
                                && ui.link("Resend full conversation")
                                    .on_hover_text("Repair the synced copy using this device's conversation history")
                                    .clicked()
                            {
                                action(&self.tx, id, Action::ResendForSync);
                            }
                            if !editor.feedback.is_empty() {
                                ui.add_space(6.);
                                ui.weak(&editor.feedback);
                            }
                        });
                    ui.add_space(16.);
                    ui.horizontal(|ui| {
                        if ui
                            .link(Text::new("Delete…").size(13.).color(Color::LIGHT_RED))
                            .clicked()
                        {
                            editor.confirm_delete = true;
                            editor.delete_everywhere = false;
                        }
                        if ui
                            .link(Text::new("Export conversation…").size(13.).color(muted()))
                            .on_hover_text("Save plaintext JSON with chat messages, branches, and tool activity")
                            .clicked()
                        {
                            editor.feedback = export_message(export_transcript(&self.view, id, &self.preview));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let ready = editor.changed() && !editor.title.trim().is_empty();
                            save = ui
                                .add_enabled(
                                    ready,
                                    egui::Button::new(Text::new("Save").strong().color(
                                        if ready { Color::from_gray(20) } else { muted() },
                                    ))
                                    .fill(if ready { accent() } else { raised() })
                                    .corner_radius(8)
                                    .min_size(egui::vec2(84., 32.)),
                                )
                                .clicked();
                            cancel |= ui
                                .add(
                                    egui::Button::new("Cancel")
                                        .corner_radius(8)
                                        .min_size(egui::vec2(74., 32.)),
                                )
                                .clicked();
                        });
                    });
                });
            if save {
                let (title, section, model) = (
                    editor.title != editor.saved_title,
                    editor.section != editor.saved_section,
                    editor.model != editor.saved_model,
                );
                if title || section || model {
                    action(
                        &self.tx,
                        id,
                        Action::Edit {
                            title: title.then(|| editor.title.clone()),
                            section: section.then(|| editor.section.clone()),
                            model: model.then(|| editor.model.clone()),
                        },
                    );
                }
                if editor.project != editor.saved_project {
                    action(&self.tx, id, Action::SetProject(editor.project.clone()));
                }
            }
            open && !save && !cancel
        });
        self.threads.editing = active.filter(|id| self.threads.editors.contains_key(id));
        if let Some(id) = handoff {
            self.navigate_to(Page::Connected);
            self.connected.begin_handoff(&self.tx, id);
            return;
        }
        if active.is_none()
            && let Some(id) = self.threads.reader
        {
            if let Some((thread, history)) = state.thread_data(id) {
                let mut open = true;
                super::detail_panel(ui, thread.label(history), "Close", &mut open, |ui| {
                    for (i, message) in history.iter().enumerate() {
                        message_row(ui, message.role == "user", |ui| {
                            ui.strong(if message.role == "user" {
                                "You"
                            } else {
                                thread
                                    .turns
                                    .get(&i)
                                    .map(|t| route(&t.model).1)
                                    .unwrap_or("Assistant")
                            });
                            ui.push_id(i, |ui| reader::markdown(ui, &message.content, false));
                            if small(ui, Icon::Copy, "Copy message text") {
                                ui.ctx().copy_text(message.content.clone());
                            }
                        });
                    }
                });
                if !open {
                    self.threads.reader = None;
                }
            } else {
                self.threads.reader = None;
            }
        }
    }

    pub(super) fn close_import_request(&mut self) {
        if std::mem::take(&mut self.threads.asked_to_import) {
            self.send("/cancel-import");
        }
    }

    #[cfg(target_os = "android")]
    pub(super) fn show_import_picker_error(&mut self, error: String) {
        self.threads.import_feedback = error;
    }

    pub(super) fn conversation_import_panel(&mut self, ui: &mut egui::Ui) {
        let mut read = !self.view.state.preferences.imports_unread;
        if ui.checkbox(&mut read, "Mark imported conversations as read").changed() {
            self.view.state.preferences.imports_unread = !read;
            self.send(format!("/preferences {}", serde_json::to_string(&self.view.state.preferences).expect("Serializable preferences")));
        }
        ui.weak("This default applies to new imports on this device. Marking previous imports as read also clears their unread dots on synced devices.");
        let imports = self.view.state.unread.iter().filter(|id| self.view.state.historical_import(**id)).count();
        if imports > 0 && ui.button(format!("Mark {imports} previous imports as read")).clicked() {
            self.send("/read-imports");
        }
        ui.separator();
        let command = {
            let project = self.threads.migration.show(ui, &self.view.state, self.view.job.is_some(), &mut self.android_ime);
            if !self.threads.import_feedback.is_empty() { ui.label(&self.threads.import_feedback); }
            ui.separator();
            #[cfg(not(target_os = "android"))]
            let local = ui.collapsing("Scan this computer for Codex and Claude Code chats", |ui| {
                self.threads.local_import.show(ui, &self.view.state)
            });
            #[cfg(not(target_os = "android"))]
            let project = project.or(local.body_returned.flatten());
            project
        };
        if let Some(command) = command {
            self.threads.import_feedback = "Importing selected conversations…".into();
            self.send(command);
        }
        ui.strong("Import a file");
        ui.weak("Open WebUI chats and notes (.json), Markdown notes (.md), Spindle exports (.json or notes .zip), Codex or Claude Code sessions (.jsonl), and Claude or ChatGPT account exports (.json, .zip).");
        ui.weak("For Open WebUI projects, use the project preview above. A direct file import brings in the selected branch of each chat without folders. Notes go to Spindle notes. Existing items are kept. Normal sync rules apply.");
        ui.weak("For Open WebUI notes, open a note and choose ⋯ → Download → Plain text (.md).");
        ui.add_space(8.);
        #[cfg(not(target_os = "android"))]
        let mut selected: Option<std::path::PathBuf> = None;
        #[cfg(windows)]
        if ui.button("Choose file…").clicked() {
            selected = rfd::FileDialog::new()
                .add_filter("Chats and notes", &["json", "jsonl", "zip", "md"])
                .pick_file();
        }
        #[cfg(target_os = "android")]
        if ui.button("Choose file…").clicked() {
            self.threads.migration.picking_project = false;
            if let Err(error) = crate::android::choose_conversation_file() {
                self.threads.import_feedback = format!("Could not open the file picker: {error}");
            } else {
                self.threads.import_feedback = "Importing a conversation file…".into();
            }
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            ui.label("File path");
            ui.text_edit_singleline(&mut self.threads.import_path);
            let path = self.threads.import_path.trim();
            if ui.add_enabled(!path.is_empty(), egui::Button::new("Import file")).clicked() {
                selected = Some(PathBuf::from(path));
            }
        }
        ui.separator();
        if ui.button("Review imported titles").clicked() {
            self.threads.title_review=Some(crate::conversation_import::titles::repairs(&self.view.state)
                .into_iter().map(|r|(false,r)).collect());
        }
        if let Some(rows)=&mut self.threads.title_review {
            if rows.is_empty() {
                ui.weak("No imported titles need repair.");
            } else {
                ui.weak("Choose title changes. Original messages are preserved.");
                if ui.small_button("Select all suggestions").clicked() {
                    for (checked,_) in rows.iter_mut(){*checked=true;}
                }
                egui::ScrollArea::vertical().id_salt("repair-titles").max_height(220.).show(ui,|ui|{
                    for (checked,r) in rows.iter_mut(){
                        ui.push_id(r.id,|ui|{
                            ui.checkbox(checked,&r.after);
                            ui.add(egui::Label::new(format!("Was · {}",r.before)).truncate()).on_hover_text(&r.before);
                        });
                    }
                });
            }
            let picks=rows.iter().filter(|(checked,_)|*checked).map(|(_,r)|r).collect::<Vec<_>>();
            let apply=ui.add_enabled(!picks.is_empty(),egui::Button::new(format!("Apply {} titles",picks.len()))).clicked();
            if apply || ui.button("Close review").clicked() {
                if apply { let cmd=format!("/import-improve-titles {}",serde_json::json!(picks)); self.send(cmd); }
                self.threads.title_review=None;
            }
        }
        #[cfg(not(target_os = "android"))]
        if let Some(path) = selected {
            self.threads.import_feedback = "Importing a conversation file…".into();
            self.send(format!("/import-chat {}", serde_json::json!(path)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_groups_threads_in_library_and_section_order() {
        let known = PathBuf::from("known");
        let empty = PathBuf::from("empty");
        let discovered = PathBuf::from("discovered");
        let library = vec![(known.clone(), "Known".into()), (empty, "Empty".into())];
        let row = |id, pinned, archived, section: &str, project| {
            (id, pinned, archived, section.into(), format!("chat {id}"), false, project)
        };
        let rows = vec![
            row(1, false, false, "", Some(known.clone())),
            row(2, true, false, "", Some(discovered.clone())),
            row(3, false, false, "", Some(known.clone())),
            row(4, true, false, "", None),
            row(5, false, false, "Ideas", None),
            row(6, false, true, "", Some(known.clone())),
            row(7, false, false, "", None),
            row(8, false, false, "", Some(discovered.clone())),
        ];
        let summarize = |entries: Vec<Entry<ThreadRow>>| entries.into_iter().map(|entry| match entry {
            Entry::ProjectsHeader(count, hidden) => format!("projects {count} {hidden}"),
            Entry::ChatsHeader => "chats".into(),
            Entry::Heading(name, _) => name,
            Entry::Project(_, name, count, closed) => format!("{name} {count} {closed}"),
            Entry::Row(row) => row.4,
        }).collect::<Vec<_>>();
        let collapsed = BTreeSet::from([discovered]);
        let classic = BTreeMap::new();
        let dynamic = BTreeMap::from([(known.as_path(), 1)]);
        assert_eq!(summarize(thread_entries(rows.clone(), Some(&library), false, false, &collapsed, &dynamic)), [
            "projects 3 false", "Known 2 false", "chat 1", "chat 3", "Empty 0 false", "discovered 2 true",
        ]);
        assert_eq!(summarize(thread_entries(rows.clone(), Some(&library), false, false, &collapsed, &classic)), [
            "projects 3 false", "Known 2 false", "chat 3", "chat 1", "Empty 0 false", "discovered 2 true",
        ]);
        assert_eq!(summarize(thread_entries(rows.clone(), None, false, false, &collapsed, &classic)), [
            "chats", "Pinned", "chat 4", "Recent", "chat 7", "Ideas", "chat 5",
        ]);
        assert_eq!(summarize(thread_entries(rows.clone(), Some(&library), true, false, &collapsed, &classic)), [
            "projects 2 false", "Known 1 false", "chat 6",
        ]);
        assert_eq!(summarize(thread_entries(rows, Some(&library), false, true, &collapsed, &classic)), [
            "projects 3 true",
        ]);
    }
    use egui::{Event, PointerButton, Pos2};

    #[test]
    fn completed_import_notice_does_not_close_the_settings_importer() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        #[cfg(not(target_os = "android"))]
        { app.threads.local_import.scanned = true; }
        let mut frame = eframe::Frame::_new_kittest();
        for _ in 0..2 {
            app.send("/import-chat");
            let mut view = app.view.clone();
            view.notice = "Imported 1 conversation".into();
            views.send(view).unwrap();
            let _ = ctx.run(egui::RawInput::default(), |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            assert!(app.page == Page::Settings);
            assert!(app.settings_nav.section == settings::Section::Imports);
            assert_eq!(app.threads.import_feedback, "Imported 1 conversation");
            app.leave_settings();
        }
    }

    // Drive the same sidebar and settings windows as the desktop, without creating a native window.
    fn frame(app: &mut Desktop, ctx: &egui::Context, events: Vec<Event>) -> BTreeMap<String, Pos2> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1280., 900.),
            )),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            app.sidebar(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                if app.projects.has_dialog() {
                    app.project_dialogs(ui);
                } else if app.page == Page::Project {
                    app.project_home(ui);
                } else if app.page == Page::Subagent {
                    app.subagent_page(ui);
                } else {
                    app.thread_windows(ui);
                }
            });
        });
        fn collect(
            shape: &egui::Shape,
            labels: &mut BTreeMap<String, Pos2>,
            textures: &egui::epaint::textures::TextureManager,
        ) {
            match shape {
                egui::Shape::Text(t) => {
                    labels.insert(t.galley.text().into(), t.pos + t.galley.size() * 0.5);
                }
                egui::Shape::Rect(r) if r.brush.is_some() => {
                    if let Some(texture) = textures.meta(shape.texture_id()) {
                        labels.insert(format!("image:{}", texture.name), r.rect.center());
                    }
                }
                egui::Shape::Vec(children) => {
                    for child in children {
                        collect(child, labels, textures);
                    }
                }
                _ => {}
            }
        }
        let mut labels = BTreeMap::new();
        let manager = ctx.tex_manager();
        let textures = manager.read();
        for shape in &output.shapes {
            collect(&shape.shape, &mut labels, &textures);
        }
        labels
    }

    fn click(
        app: &mut Desktop,
        ctx: &egui::Context,
        pos: Pos2,
        button: PointerButton,
    ) -> BTreeMap<String, Pos2> {
        for pressed in [true, false] {
            frame(
                app,
                ctx,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        frame(app, ctx, vec![])
    }

    #[test]
    fn one_sidebar_status_prioritizes_activity_over_unread() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let id = app.view.state.chat_id;
        assert_eq!(row_status(&app.view,id,false,false,false),None);
        assert_eq!(row_status(&app.view,id,false,false,true),Some(RowStatus::Unread));
        assert_eq!(row_status(&app.view,id,true,false,true),Some(RowStatus::Working));
        let (_sender, reply) = tokio::sync::watch::channel(Default::default());
        app.view.replies.insert(id,(1,reply));
        assert_eq!(row_status(&app.view,id,true,false,true),Some(RowStatus::Responding));
        assert_eq!(row_status(&app.view,id,true,true,true),Some(RowStatus::Approval));
    }

    #[test]
    fn source_badge_stays_visible_with_remote_host_and_hover_menu() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        ctx.style_mut(|style| style.animation_time = 0.);
        let state = &mut app.view.state;
        state.thread.started = true;
        state.thread.title = "Example".into();
        state.thread.imported_from = Some("open-webui:demo".into());
        frame(&mut app, &ctx, vec![]);
        let local = frame(&mut app, &ctx, vec![]);
        let id = app.view.state.chat_id.to_string();
        app.view.state.placement = serde_json::from_value(
            serde_json::json!({"hosts": {(id): "laptop"}})
        ).unwrap();
        let remote = frame(&mut app, &ctx, vec![]);
        let over = frame(&mut app, &ctx, vec![Event::PointerMoved(remote["Example"])]);
        let away = frame(&mut app, &ctx, vec![Event::PointerGone]);
        let icon = "image:openwebui";
        assert!(!local.contains_key("WebUI"));
        assert!(local[icon].x - remote[icon].x >= 18.);
        assert!(remote[icon].x - over[icon].x >= 26.);
        assert!(over[icon].x > over["Example"].x);
        assert_eq!(away[icon], remote[icon]);
        assert_eq!(over["Example"], remote["Example"]);

        app.view.state.thread.imported_from = Some("hermes:demo".into());
        let fallback = frame(&mut app, &ctx, vec![]);
        assert!(!fallback.contains_key("Hermes"));
        assert!(fallback["H"].distance(remote[icon]) <= 1.);
        assert_eq!(fallback["Example"], remote["Example"]);
    }

    #[test]
    fn nested_subagents_open_from_the_parent_row() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        ctx.style_mut(|style| style.animation_time = 0.);
        let state = &mut app.view.state;
        let chat = state.chat_id;
        state.thread.started = true;
        state.thread.title = "AB".into();
        let other = state.chats.entry(74).or_default();
        other.thread.started = true;
        other.thread.title = "BA".into();
        let key = state.start_helper(chat, 1, "fixture", "Verify the result").unwrap();
        state.thread.helper_runs[0].name = Some("Rowan".into());
        app.draft = "Parent draft".into();
        frame(&mut app, &ctx, vec![]);
        let folded = frame(&mut app, &ctx, vec![]);
        assert!((folded["AB"].x - folded["BA"].x).abs() <= 1.);
        assert!(!folded.keys().any(|s| s.contains("Rowan")));
        let expanded = click(&mut app, &ctx, folded["▸"], PointerButton::Primary);
        assert!((expanded["AB"].x - expanded["BA"].x).abs() <= 1.);
        let child = *expanded.iter().find(|(s,_)|s.contains("Rowan")).unwrap().1;
        let transcript = click(&mut app, &ctx, child, PointerButton::Primary);
        assert_eq!(app.page, Page::Subagent);
        assert_eq!(app.main_helper, Some((chat, key)));
        assert!(!app.reader.open);
        assert!(transcript.contains_key("Verify the result"));
        click(&mut app, &ctx, transcript["← Parent chat"], PointerButton::Primary);
        assert_eq!(app.page, Page::Chat);
        assert!(app.main_helper.is_none());
        assert_eq!(app.draft, "Parent draft");
    }

    #[test]
    fn pending_thread_opens_its_settings_and_confirms_deletion() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        ctx.style_mut(|style| style.animation_time = 0.);
        let id = app.view.state.chat_id;
        app.view.state.thread.started = true;
        app.view.state.model = "test model".into();

        frame(&mut app, &ctx, vec![]);
        let labels = frame(&mut app, &ctx, vec![]);
        let menu = click(&mut app, &ctx, labels["New chat"], PointerButton::Secondary);
        let window = click(
            &mut app,
            &ctx,
            menu["Conversation settings"],
            PointerButton::Primary,
        );
        for control in [
            "Name",
            "Model",
            "+  No project",
            "Section",
            "Conversation analytics",
            "Context compaction",
            "Save",
            "Delete…",
        ] {
            assert!(
                window.contains_key(control),
                "Missing {control} among {:?}",
                window.keys()
            );
        }

        // Menu actions such as Archive live in the thread menu, not in settings.
        assert!(!window.contains_key("Archive"));
        app.threads.editors.get_mut(&id).unwrap().title = "My own name".into();
        app.view.state.thread.title = "Model title".into();
        let window = frame(&mut app, &ctx, vec![]);
        assert_eq!(app.threads.editors[&id].title, "My own name");
        let confirm = click(&mut app, &ctx, window["Delete…"], PointerButton::Primary);
        let sent = commands.try_recv();
        assert!(sent.is_err(), "Opening confirmation sent {sent:?}");
        assert!(
            app.threads.editors[&id].confirm_delete,
            "Delete did not open confirmation"
        );
        assert!(
            confirm.contains_key("Keep conversation"),
            "Visible controls: {:?}",
            confirm.keys()
        );
        click(
            &mut app,
            &ctx,
            confirm["Keep conversation"],
            PointerButton::Primary,
        );
        assert!(!app.threads.editors[&id].confirm_delete);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn original_device_offers_explicit_deletion_scope_and_resets_after_cancel() {
        let root = tempfile::tempdir().unwrap();
        let (ctx, mut app) = crate::desktop::transcript_tests::fixture(root.path(), 2);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        let id = app.view.state.chat_id;
        let space = crate::sync::space::Space::create("Desktop", None).unwrap();
        let mut sync = crate::sync::adapter::SyncState::new(space.id.clone());
        sync.chats.insert(id, format!("{}-{id}", &space.id.device.id[..12]));
        app.view.state.space = Some(sync);
        app.edit_thread(id);
        ctx.style_mut(|style| style.animation_time = 0.);
        frame(&mut app, &ctx, vec![]);
        let labels = frame(&mut app, &ctx, vec![]);
        let confirm = click(&mut app, &ctx, labels["Delete…"], PointerButton::Primary);
        assert!(confirm.contains_key("This device only") && confirm.contains_key("All devices"));
        assert!(!app.threads.editors[&id].delete_everywhere);
        let confirm = click(&mut app, &ctx, confirm["All devices"], PointerButton::Primary);
        assert!(confirm.contains_key("Delete on all devices"));
        let window = click(&mut app, &ctx, confirm["Keep conversation"], PointerButton::Primary);
        let confirm = click(&mut app, &ctx, window["Delete…"], PointerButton::Primary);
        assert!(!app.threads.editors[&id].delete_everywhere && commands.try_recv().is_err());
        let confirm = click(&mut app, &ctx, confirm["All devices"], PointerButton::Primary);
        click(&mut app, &ctx, confirm["Delete on all devices"], PointerButton::Primary);
        assert_eq!(commands.try_recv().unwrap(), format!("/thread {id} \"delete_everywhere\""));
        app.view.state.space.as_mut().unwrap().chats.insert(id, "other-1".into());
        app.threads.editors.get_mut(&id).unwrap().confirm_delete = true;
        let copy = frame(&mut app, &ctx, vec![]);
        assert!(!copy.contains_key("All devices"));
        click(&mut app, &ctx, copy["Delete conversation"], PointerButton::Primary);
        assert_eq!(commands.try_recv().unwrap(), format!("/thread {id} \"delete\""));
    }

    #[test]
    fn ctrl_scroll_zooms_and_the_level_is_saved() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let run = |app: &mut Desktop, events: Vec<Event>, modifiers| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(1280., 900.),
                )),
                events,
                modifiers,
                ..Default::default()
            };
            let mut frame = eframe::Frame::_new_kittest();
            let _ = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
        };
        run(&mut app, vec![], Default::default());
        while commands.try_recv().is_ok() {}
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0., 3.),
            modifiers: ctrl,
        };
        run(
            &mut app,
            vec![Event::PointerMoved(Pos2::new(700., 400.)), wheel],
            ctrl,
        );
        // egui spreads a wheel notch over a few frames.
        for _ in 0..20 {
            run(&mut app, vec![], ctrl);
        }
        let zoomed = ctx.zoom_factor();
        assert!(zoomed > 1.01, "Ctrl+Scroll up zooms in, got {zoomed}");
        let early: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            early.iter().all(|c| !c.starts_with("/preferences")),
            "not saved mid-scroll: {early:?}"
        );
        app.zoom_changed = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        run(&mut app, vec![], Default::default());
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        let prefs: crate::state::Preferences =
            serde_json::from_str(sent[0].strip_prefix("/preferences ").unwrap()).unwrap();
        assert_eq!(prefs.zoom, (zoomed * 100.).round() as u16);
        run(
            &mut app,
            vec![Event::Key {
                key: egui::Key::Num0,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: ctrl,
            }],
            ctrl,
        );
        run(&mut app, vec![], Default::default());
        assert!((ctx.zoom_factor() - 1.0).abs() < 0.001, "Ctrl+0 resets");
    }

    #[test]
    fn navigating_away_preserves_only_unfinished_edits_for_their_original_chat() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut app) = crate::desktop::transcript_tests::fixture(dir.path(), 2);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        let id = app.view.state.chat_id;
        app.view.state.chats.insert(74, Default::default());
        app.edit_thread(id);
        let editor = app.threads.editors.get_mut(&id).unwrap();
        editor.title = "Unfinished title".into();
        editor.confirm_delete = true;
        app.open_conversation(74);
        assert_eq!(commands.try_recv().unwrap(), "/open 74");
        assert!(!app.has_detail_panel());
        app.view.state.switch_chat(Some(74)).unwrap();
        app.threads.observe(&app.view);
        app.edit_thread(74);
        assert_eq!(app.threads.editing, Some(74));
        assert_ne!(app.threads.editors[&74].title, "Unfinished title");
        // Picking the current chat must work even without a change of chat ID.
        app.open_conversation(74);
        assert_eq!(commands.try_recv().unwrap(), "/open 74");
        assert!(!app.has_detail_panel());
        assert!(!app.threads.editors.contains_key(&74));
        app.edit_thread(id);
        assert_eq!(app.threads.editors[&id].title, "Unfinished title");
        assert!(!app.threads.editors[&id].confirm_delete);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn new_chat_is_the_plus_beside_chats() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        frame(&mut app, &ctx, vec![]);
        let labels = frame(&mut app, &ctx, vec![]);
        let chats = labels.get("Chats").copied().expect("a Chats heading");
        app.edit_thread(app.view.state.chat_id);
        assert!(
            !labels.contains_key("New chat"),
            "no separate New chat item"
        );
        // The + sits at the right end of the Chats row.
        let plus = Pos2::new(app_sidebar_right(&ctx) - 22., chats.y);
        frame(&mut app, &ctx, vec![Event::PointerMoved(plus)]);
        for pressed in [true, false] {
            frame(
                &mut app,
                &ctx,
                vec![Event::PointerButton {
                    pos: plus,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(sent, vec!["/new".to_owned()]);
        assert!(!app.has_detail_panel());
    }

    fn app_sidebar_right(ctx: &egui::Context) -> f32 {
        egui::containers::panel::PanelState::load(ctx, egui::Id::new("workspace"))
            .map(|s| s.rect.right())
            .unwrap_or(220.)
    }

    #[test]
    fn sidebar_width_is_dragged_and_saved_once() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![]);
        assert!(
            commands.try_recv().is_err(),
            "an untouched sidebar saves nothing"
        );
        let at = |x| Pos2::new(x, 450.);
        let press = |x, pressed| Event::PointerButton {
            pos: at(x),
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let grab_x = app_sidebar_right(&ctx) + 7.;
        frame(&mut app, &ctx, vec![Event::PointerMoved(at(grab_x))]);
        frame(&mut app, &ctx, vec![press(grab_x, true)]);
        for x in [240., 270., 300.] {
            frame(&mut app, &ctx, vec![Event::PointerMoved(at(x))]);
        }
        assert!(commands.try_recv().is_err(), "nothing is saved mid-drag");
        frame(&mut app, &ctx, vec![press(300., false)]);
        frame(&mut app, &ctx, vec![]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        let prefs: crate::state::Preferences =
            serde_json::from_str(sent[0].strip_prefix("/preferences ").unwrap()).unwrap();
        let width = prefs.sidebar_width.unwrap();
        assert!((290..=310).contains(&width), "{width}");
    }

    #[test]
    fn dynamic_project_is_opt_in_at_creation() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        ctx.style_mut(|style| style.animation_time = 0.);
        app.view.state.preferences.projects_dir = dir.path().display().to_string();
        app.threads.archived = true;
        app.threads.projects_hidden = true;
        app.projects.start_create();
        frame(&mut app, &ctx, vec![]);
        let page = frame(&mut app, &ctx, vec![]);
        assert!(page.keys().any(|s| s.starts_with("Start independent chats")));
        let page = click(&mut app, &ctx, page["Dynamic"], PointerButton::Primary);
        assert!(page.keys().any(|s| s.starts_with("One main thread orchestrates")));
        let page = click(&mut app, &ctx, page["Classic"], PointerButton::Primary);
        assert!(page.keys().any(|s| s.starts_with("Start independent chats")));
        let page = click(&mut app, &ctx, page["Dynamic"], PointerButton::Primary);
        click(&mut app, &ctx, page["Name your project"], PointerButton::Primary);
        let page = frame(&mut app, &ctx, vec![Event::Text("Sky atlas".into())]);
        click(&mut app, &ctx, page["Create project"], PointerButton::Primary);
        let path = dir.path().join("Sky atlas").canonicalize().unwrap();
        assert_eq!(app.projects.home.as_ref().unwrap().path, path);
        assert_eq!(app.page, Page::Project);
        assert!(app.sidebar_tab == sidebar::Tab::Projects);
        assert!(!app.threads.archived && !app.threads.projects_hidden);
        let commands: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
            .filter(|cmd| cmd.starts_with("/project-")).collect();
        assert_eq!(commands, [format!("/project-lead {}", serde_json::json!(path))]);
    }

    #[test]
    fn dynamic_project_exposes_task_threads_on_the_project_page() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        ctx.style_mut(|style| style.animation_time = 0.);
        let path = dir.path().canonicalize().unwrap();
        crate::projects::create(&path, "Field guide").unwrap();
        let state = &mut app.view.state;
        state.thread.started = true;
        state.thread.project = Some(path.clone());
        state.thread.project_lead = true;
        state.thread.title = "Main · Field guide".into();
        let chat = state.chat_id;
        let key = state.start_helper(chat, 1, "fixture", "Describe the forest").unwrap();
        state.thread.helper_runs[0].name = Some("Rowan".into());
        let second = state.start_helper(chat, 2, "fixture", "Describe the lake").unwrap();
        state.start_helper(chat, 3, "fixture", "Revise the forest").unwrap();
        state.thread.helper_runs[2].conversation = Some(key.clone());
        state.thread.helper_runs[2].name = Some("Rowan".into());
        app.open_project(&path);
        frame(&mut app, &ctx, vec![]);
        let page = frame(&mut app, &ctx, vec![]);
        assert!(page.contains_key("Send to main"));
        assert!(page.contains_key("Main · Field guide"));
        assert!(page.contains_key("2 tasks"));
        assert!(page.contains_key("Describe the forest"));
        assert!(page.contains_key("Describe the lake"));
        let child = *page.iter().find(|(s,_)| s.contains("Rowan")).unwrap().1;
        click(&mut app, &ctx, child, PointerButton::Primary);
        assert_eq!(app.page, Page::Subagent);
        assert_eq!(app.main_helper, Some((chat, key)));
        let task = frame(&mut app, &ctx, vec![]);
        assert!(task.contains_key("← Main thread"));
        click(&mut app, &ctx, task["All project tasks"], PointerButton::Primary);
        assert_eq!(app.page, Page::Project);
        let tasks = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, tasks["Describe the lake"], PointerButton::Primary);
        assert_eq!(app.main_helper, Some((chat, second)));
        app.navigate_to(Page::Chat);
        app.sidebar_tab = sidebar::Tab::Projects;
        let state = &mut app.view.state;
        state.thread.prompt_family = Some("edit".into());
        let other = state.chats.entry(74).or_default();
        other.thread.project = Some(path);
        other.thread.title = "Independent edit".into();
        other.thread.prompt_family = Some("edit".into());
        frame(&mut app, &ctx, vec![]);
        let sidebar = frame(&mut app, &ctx, vec![]);
        assert!(sidebar["Main · Field guide"].y < sidebar["Describe the forest"].y);
        assert!(sidebar["Describe the forest"].y < sidebar["Independent edit"].y);
        click(&mut app, &ctx, sidebar["Describe the lake"], PointerButton::Primary);
        assert_eq!(app.page, Page::Subagent);
    }

    #[test]
    fn project_home_shows_first_model_and_usage_without_expanding_a_report() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        ctx.style_mut(|style| style.animation_time = 0.);
        app.page = Page::Project;
        let path = dir.path().join("plans");
        app.projects.home = Some(crate::projects::Project {
            name: "Plans".into(), requirements: Default::default(), path: path.clone(),
            description: String::new(), instructions: String::new(),
        });
        app.view.state.model = "first model".into();
        app.view.models = vec!["first model".into(), "second model".into()];
        frame(&mut app, &ctx, vec![]);
        let new = frame(&mut app, &ctx, vec![]);
        assert!(new.contains_key("Model"));
        let models = click(&mut app, &ctx, new["+  first model"], PointerButton::Primary);
        let selected = click(&mut app, &ctx, models["second model"], PointerButton::Primary);
        assert!(selected.contains_key("+  second model"), "{:?}", selected.keys());
        assert_eq!(app.view.state.model, "first model");
        app.view.state.thread.project = Some(path);
        app.view.state.thread.turns.insert(1, crate::state::Turn {
            model: "archived model".into(), input: 21, output: 7, ..Default::default()
        });
        app.view.state.thread.archived = true;
        app.analytics = Default::default();
        let saved = frame(&mut app, &ctx, vec![]);
        for text in ["Project analytics · 1 chat", "28 tokens", "archived model", "Input 21", "Output 7", "Archived conversations"] {
            assert!(saved.contains_key(text), "Missing {text} among {:?}", saved.keys());
        }
    }

    #[test]
    fn project_rows_have_a_context_menu() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        ctx.style_mut(|style| style.animation_time = 0.);
        app.projects.recent = vec![crate::projects::Project {
            name: "Plans".into(),
            requirements: Default::default(),
            path: dir.path().join("plans"),
            description: String::new(),
            instructions: String::new(),
        }];
        app.sidebar_tab = sidebar::Tab::Projects;
        frame(&mut app, &ctx, vec![]);
        let labels = frame(&mut app, &ctx, vec![]);
        let menu = click(&mut app, &ctx, labels["Plans"], PointerButton::Secondary);
        for item in [
            "New chat in project",
            "Open project page",
            "Hide chats",
            "Rename or edit goal…",
            "Instructions…",
            "Memories…",
            "Copy folder path",
            "Delete project…",
        ] {
            assert!(
                menu.contains_key(item),
                "Missing {item} among {:?}",
                menu.keys()
            );
        }
        click(&mut app, &ctx, menu["Memories…"], PointerButton::Primary);
        assert!(app.page == Page::Settings && app.settings_nav.section == settings::Section::Memory);
        assert_eq!(app.memory.filter, Some(dir.path().join("plans")));
    }
}
