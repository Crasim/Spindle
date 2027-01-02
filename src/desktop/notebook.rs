mod activity;
mod bulk;
pub(super) use activity::Item as NoteItem;
use super::{Page, android_ime::ComposerIme, audio::Voice, reader};
use crate::{notebook::{self, Library, Link}, widgets::{Icon, small}};
use eframe::egui::{
    self, RichText,
    text::{CCursor, CCursorRange},
};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};

#[derive(Default)]
pub(super) struct Notebook {
    bulk: bulk::Selection,
    pub(super) activity: activity::Activity,
    library: Library,
    root: Option<PathBuf>,
    listing: Option<mpsc::Receiver<anyhow::Result<Vec<NoteCard>>>>,
    files: Vec<NoteCard>,
    note: Option<Note>,
    filter: String,
    focus_editor: bool,
    vault_input: String,
    vault_status: String,
    status: String,
    capture: Option<String>,
    chat: bool,
    chat_focus: bool,
    chat_request: Option<Link>,
    history_request: Option<PathBuf>,
    review_command: Option<String>,
    voice: Voice,
    next_check: Option<Instant>,
    selection: Option<String>,
}

struct Note {
    path: PathBuf,
    draft_title: Option<String>,
    saved: String,
    text: String,
    preview: bool,
    images: HashMap<String, Option<egui::TextureHandle>>,
    stamp: Option<(SystemTime, u64)>,
    reported: bool,
}

struct NoteCard {
    path: PathBuf,
    excerpt: String,
    stamp: Option<notebook::trash::Stamp>,
}

#[derive(Clone, Copy, Default)]
enum AttachmentTab { #[default] Sources, Notes, Conversations }

#[derive(Default)]
pub(super) struct AttachmentPicker {
    picked: Option<std::collections::BTreeSet<PathBuf>>,
    attach_many: bool,
    tab: AttachmentTab,
    library: Library,
    filter: String,
    list: HashMap<u8, Vec<PathBuf>>,
    pending: Option<(Library, mpsc::Receiver<anyhow::Result<Vec<PathBuf>>>)>,
    loaded: Option<Instant>,
    error: String,
    project: Option<PathBuf>,
    #[cfg(target_os = "android")]
    android_target: Option<u64>,
}

impl AttachmentPicker {
    fn update(&mut self, ctx: &egui::Context) {
        if let Some((library, incoming)) = &self.pending
            && let Ok(result) = incoming.try_recv()
        {
            match result {
                Ok(list) => { self.list.insert(*library as u8, list); self.error.clear(); }
                Err(error) => {
                    self.list.insert(*library as u8, Vec::new());
                    self.error = if *library == Library::Spindle { String::new() } else { format!("{error:#}") };
                }
            }
            self.pending = None;
            self.loaded = Some(Instant::now());
        }
        if self.pending.is_none() && (!self.list.contains_key(&(self.library as u8))
            || self.loaded.is_none_or(|loaded| loaded.elapsed() >= Duration::from_secs(10)))
        {
            let library = self.library;
            let (send, incoming) = mpsc::channel();
            self.pending = Some((library, incoming));
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = send.send(library.root().and_then(|root| notebook::list(&root)));
                ctx.request_repaint();
            });
        }
    }

    fn rows(&self, query: &str) -> impl Iterator<Item = &PathBuf> {
        let query = query.to_lowercase();
        self.list.get(&(self.library as u8)).into_iter().flatten()
            .filter(move |path| path.to_string_lossy().to_lowercase().contains(&query))
    }

    fn notes(
        &mut self,
        ui: &mut egui::Ui,
        ime: &mut ComposerIme,
        height: f32,
        multiple: bool,
    ) -> Option<Link> {
        ui.horizontal_wrapped(|ui| {
            for library in [Library::Spindle, Library::Obsidian] {
                if ui
                    .selectable_label(self.library == library, library.label())
                    .clicked()
                {
                    self.picked = None;
                    self.library = library;
                    self.error.clear();
                }
            }
            if small(ui, Icon::Cycle, "Refresh note names") {
                self.loaded = None;
            }
        });
        let before = self.filter.clone();
        ime.field(
            ui,
            "attachment-note-filter",
            &mut self.filter,
            Default::default(),
            |field| field.hint_text("Find a note").desired_width(f32::INFINITY),
        );
        self.update(ui.ctx());
        if !self.error.is_empty() {
            ui.weak(&self.error);
        }
        let mut chosen = None;
        let mut batch = if multiple { self.picked.take() } else { None };
        if multiple {
            ui.horizontal_wrapped(|ui| {
                if let Some(paths) = &mut batch {
                    if self.filter != before {
                        paths.clear();
                    }
                    if ui.small_button("Select all").clicked() {
                        *paths = self.rows(&self.filter).cloned().collect();
                    }
                    if ui
                        .add_enabled(
                            !paths.is_empty(),
                            egui::Button::new(format!("Attach {}", paths.len())),
                        )
                        .clicked()
                    {
                        self.attach_many = true;
                    }
                    if ui.small_button("Cancel").clicked() {
                        batch = None;
                    }
                } else if ui.small_button("Select multiple").clicked() {
                    batch = Some(Default::default());
                }
            });
        }
        egui::ScrollArea::vertical()
            .max_height((height - if multiple { 34. } else { 0. }).max(32.))
            .show(ui, |ui| {
                for path in self.rows(&self.filter) {
                    if let Some(paths) = &mut batch {
                        let mut checked = paths.contains(path);
                        if ui
                            .checkbox(&mut checked, path.to_string_lossy().as_ref())
                            .changed()
                        {
                            if checked {
                                paths.insert(path.clone());
                            } else {
                                paths.remove(path);
                            }
                        }
                    } else if super::thread_view::menu_item(
                        ui,
                        Icon::Memory,
                        &path.to_string_lossy(),
                    ) {
                        chosen = Some(Link {
                            library: self.library,
                            path: path.clone(),
                        });
                    }
                }
                if self.pending.is_some() {
                    ui.spinner();
                } else if self.rows(&self.filter).next().is_none() {
                    ui.weak("No matching notes");
                }
            });
        if multiple {
            self.picked = batch;
        }
        chosen
    }
}

impl Note {
    fn open(root: &Path, path: PathBuf) -> anyhow::Result<Self> {
        let text = notebook::read(root, &path)?;
        let stamp = note_stamp(root, &path);
        Ok(Self {
            path,
            draft_title: None,
            saved: text.clone(),
            text,
            preview: false,
            images: HashMap::new(),
            stamp,
            reported: false,
        })
    }

    fn draft() -> Self {
        Self {
            path: PathBuf::from("Untitled note.md"),
            draft_title: Some("Untitled note".into()),
            saved: String::new(),
            text: String::new(),
            preview: false,
            images: HashMap::new(),
            stamp: None,
            reported: false,
        }
    }

    fn modified(&self) -> bool {
        self.text != self.saved
            || self
                .draft_title
                .as_deref()
                .is_some_and(|title| title != "Untitled note")
    }

    fn save(&mut self, root: &Path) -> anyhow::Result<()> {
        if let Some(title) = &self.draft_title {
            self.path = notebook::create(root, title, &self.text)?;
            self.draft_title = None;
            self.saved.clone_from(&self.text);
        } else if self.modified() {
            notebook::save(root, &self.path, &self.saved, &self.text)?;
            self.saved.clone_from(&self.text);
        }
        self.stamp = note_stamp(root, &self.path);
        self.reported = false;
        Ok(())
    }
}

impl Notebook {
    pub(super) fn editing_unsaved(&self, path: &Path) -> bool {
        self.library == Library::Spindle && self.has_unsaved_work()
            && self.note.as_ref().is_some_and(|n| n.path == path)
    }

    pub(super) fn open_shared_note(&mut self, ctx: &egui::Context, path: PathBuf) {
        let library = Library::Spindle;
        let Ok(root) = library.root() else {
            self.status = "Cannot open the notes folder.".into();
            return;
        };
        let Some(stamp) = note_stamp(&root, &path) else {
            self.status = "The shared note was moved or removed.".into();
            return;
        };
        self.open_item(ctx, &NoteItem {
            library, root: root.into(), path, stamp, pinned: false, unread: false,
        });
    }

    pub(super) fn open_item(&mut self, ctx: &egui::Context, item: &NoteItem) {
        if self.bulk.moving() {return;}
        self.chat_focus = false;
        if self.has_unsaved_work() {
            self.status = "Finish dictation and save the open note before switching notes.".into();
            return;
        }
        let open = || -> anyhow::Result<Note> {
            let root = item.library.root()?;
            anyhow::ensure!(root == *item.root, "The notes folder has changed. Choose the note again.");
            Note::open(&root, item.path.clone())
        };
        match open() {
            Ok(note) => {
                let switched = self.bulk.trash || self.library != item.library || self.root.as_ref() != Some(&item.root);
                self.bulk=Default::default();
                self.library = item.library;
                self.root = Some(item.root.as_ref().clone());
                self.note = Some(note);
                self.chat = false;
                self.selection = None;
                self.filter.clear();
                self.status.clear();
                self.focus_editor = false;
                if switched { self.refresh(ctx); }
            }
            Err(e) => {
                self.activity.invalidate();
                self.status = format!("Couldn't open note. {e:#}");
            }
        }
    }

    pub(super) fn has_unsaved_work(&self) -> bool {
        self.note.as_ref().is_some_and(Note::modified)
            || self.voice.recording().is_some() || self.voice.transcribing()
    }

    pub(super) fn editing(&self) -> bool {
        self.note.is_some() && self.root.is_some()
    }

    pub(super) fn new_draft(&mut self) {
        if self.has_unsaved_work() || self.bulk.moving() { return; }
        self.bulk.reset();
        self.note = Some(Note::draft());
        self.chat_focus = false;
        self.focus_editor = true;
        self.status.clear();
    }

    pub(super) fn save_shortcut(&mut self, ctx: &egui::Context) {
        if let (Some(note),Some(root))=(&mut self.note,&self.root) {
            match note.save(root) {
                Ok(()) => {
                    self.status = "Note saved".into();
                    self.refresh(ctx);
                }
                Err(error) => self.status = format!("{error:#}"),
            }
        }
    }

    pub(super) fn export_shortcut(&mut self) {
        if let Some(note)=&self.note {
            self.status = match export_markdown(note) {
                Ok(Some(path)) => format!("Exported {}", crate::projects::display_path(&path)),
                Ok(None) => String::new(),
                Err(error) => format!("Couldn't export Markdown: {error:#}"),
            };
        }
    }

    pub(super) fn capture(&mut self, text: String) {
        self.capture = Some(text);
        self.chat = false;
    }

    pub(super) fn link(&self) -> Option<Link> {
        self.note.as_ref().filter(|note| note.draft_title.is_none())
            .map(|note| Link { library: self.library, path: note.path.clone() })
    }

    fn capture_panel(&mut self, ui: &mut egui::Ui, root: &Path) {
        let Some(excerpt) = self.capture.as_deref() else { return };
        let mut target = None;
        let mut new = false;
        let mut cancel = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Add selection to note");
                cancel = crate::widgets::close_button(ui, "Cancel adding selection").clicked();
            });
            let preview: String = excerpt.chars().take(180).collect();
            ui.weak(if preview.len() < excerpt.len() { format!("{preview}…") } else { preview });
            let dirty = self.note.as_ref().is_some_and(Note::modified);
            if ui.add_enabled(!dirty, egui::Button::new("New note")).clicked() { new = true; }
            if self.note.is_some() && ui.button("Append to open note").clicked() {
                if let Some(note) = &mut self.note { append(&mut note.text, excerpt); }
                cancel = true;
                self.focus_editor = true;
            }
            egui::ScrollArea::vertical().id_salt("capture-note-list").max_height(155.).show(ui, |ui| {
                for file in &self.files {
                    if ui.button(file.path.to_string_lossy()).clicked() { target = Some(file.path.clone()); }
                }
            });
        });
        if new {
            let mut note = Note::draft();
            note.text = excerpt.to_owned();
            self.note = Some(note);
            self.focus_editor = true;
            self.selection = None;
            cancel = true;
        }
        if let Some(path) = target {
            if let Some(note) = &mut self.note && note.path == path {
                append(&mut note.text, excerpt);
                self.focus_editor = true;
                cancel = true;
            } else {
                let result = Note::open(root, path).and_then(|mut note| {
                    append(&mut note.text, excerpt);
                    note.save(root)?;
                    if let Some(stamp) = note.stamp {
                        self.activity.set_unread(self.library, root, &note.path, stamp, false);
                        self.activity.invalidate();
                    }
                    Ok(())
                });
                match result {
                    Ok(()) => { self.status = "Selection added to the saved note".into(); cancel = true; }
                    Err(error) => self.status = format!("{error:#}"),
                }
            }
        }
        if cancel { self.capture = None; }
        ui.add_space(8.);
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        self.bulk.reset();
        let trash = self.bulk.trash;
        self.listing = None;
        self.files.clear();
        match self.library.open_editor() {
            Ok(root) => {
                if self.root.as_ref().is_some_and(|previous| previous != &root) {
                    if self.note.as_ref().is_some_and(Note::modified) {
                        self.status = "The notes folder changed. Save or discard this draft before switching folders.".into();
                        return;
                    }
                    self.note = None;
                }
                self.root = Some(root.clone());
                let (tx, rx) = mpsc::channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(notebook::trash::list_root(&root, trash).and_then(|folder| {
                        let Some(root) = folder else {
                            return Ok(Vec::new());
                        };
                        Ok(notebook::list(&root)?
                            .into_iter()
                            .enumerate()
                            .map(|(i, path)| {
                                let excerpt = if i < 150 {
                                    card_excerpt(&root, &path)
                                } else {
                                    String::new()
                                };
                                NoteCard {
                                    stamp: notebook::trash::stamp(&root.join(&path)),
                                    path,
                                    excerpt,
                                }
                            })
                            .collect())
                    }));
                    ctx.request_repaint();
                });
                self.listing = Some(rx);
            }
            Err(e) => {
                if !self.note.as_ref().is_some_and(Note::modified) {
                    self.root = None;
                    self.note = None;
                }
                self.status = e.to_string();
            }
        }
    }

    pub(super) fn connector(&mut self, ui: &mut egui::Ui, ime: &mut ComposerIme) {
        let linked = notebook::vault();
        if let Some(root) = &linked {
            ui.label(crate::projects::display_path(root));
        }
        let dirty =
            self.library == Library::Obsidian && self.note.as_ref().is_some_and(Note::modified);
        if dirty {
            ui.weak("Save or discard the open vault note before changing this connection.");
        }
        ui.add_enabled_ui(!dirty, |ui| {
            ime.field(
                ui,
                "vault-folder",
                &mut self.vault_input,
                Default::default(),
                |field| {
                    field
                        .hint_text("Path to an Obsidian vault folder")
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(12, 8))
                },
            );
            ui.horizontal_wrapped(|ui| {
                #[cfg(windows)]
                if ui.button("Browse").clicked()
                    && let Some(folder) = rfd::FileDialog::new()
                        .set_title("Choose the Obsidian vault folder")
                        .pick_folder()
                {
                    self.vault_input = crate::projects::display_path(&folder);
                }
                let path = self.vault_input.trim();
                let label = if linked.is_some() { "Update" } else { "Connect" };
                let result = if ui
                    .add_enabled(!path.is_empty(), egui::Button::new(label))
                    .clicked()
                {
                    Some((notebook::connect(Path::new(path)), "Vault connected"))
                } else if linked.is_some() && ui.button("Disconnect").clicked() {
                    Some((notebook::disconnect(), "Vault disconnected"))
                } else {
                    None
                };
                if let Some((result, message)) = result {
                    match result {
                        Ok(()) => {
                            self.vault_input.clear();
                            self.vault_status = message.into();
                            self.activity.invalidate();
                            self.activity.items.clear();
                            self.status.clear();
                            if self.library == Library::Obsidian {
                                self.note = None;
                                self.refresh(ui.ctx());
                            }
                        }
                        Err(e) => self.vault_status = format!("{e:#}"),
                    }
                }
            });
        });
        if !self.vault_status.is_empty() {
            ui.label(&self.vault_status);
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        ime: &mut ComposerIme,
        speech: &crate::speech::Settings,
        state: &crate::state::State,
    ) -> Option<(String, String)> {
        use super::Hotkey;
        if self.poll_moves(ui) {return None;}
        let prefs=&state.preferences;
        let live = prefs.live_dictation;
        self.activity.update(ui.ctx());
        if !self.activity.error.is_empty() { ui.weak(&self.activity.error); }
        if self.root.is_none() && self.library == Library::Spindle && self.status.is_empty() {
            self.refresh(ui.ctx());
        }
        if let Some(result) = self.listing.as_ref().map(mpsc::Receiver::try_recv) {
            match result {
                Ok(result) => {
                    self.listing = None;
                    match result {
                        Ok(files) => self.files = files,
                        Err(e) => self.status = format!("{e:#}"),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.listing = None;
                    self.status = "The notes scan stopped. Try Refresh.".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let polled = self.voice.poll(ui.ctx());
        if let Some(error) = polled.error {
            self.status = error;
        }
        let recording = self.voice.recording().is_some() || self.voice.transcribing();
        if polled.dictated.is_some() && let Some(note) = &mut self.note {
            note.preview = false;
        }
        let dirty = self.note.as_ref().is_some_and(Note::modified) || recording || polled.dictated.is_some();
        ui.horizontal_wrapped(|ui| {
            for library in [Library::Spindle, Library::Obsidian] {
                if ui
                    .add_enabled(
                        !dirty,
                        egui::Button::new(library.label()).selected(self.library == library),
                    )
                    .clicked()
                    && self.library != library
                {
                    self.library = library;
                    self.bulk=Default::default();
                    self.note = None;
                    self.chat = false;
                    self.selection = None;
                    self.focus_editor = false;
                    self.filter.clear();
                    self.status.clear();
                    self.refresh(ui.ctx());
                }
            }
            if small(ui, Icon::Cycle, "Refresh notes") {
                self.activity.invalidate();
                self.status.clear();
                if !dirty
                    && let (Some(note), Some(root)) = (&self.note, &self.root)
                    && note.draft_title.is_none()
                {
                    match Note::open(root, note.path.clone()) {
                        Ok(fresh) => self.note = Some(fresh),
                        Err(e) => self.status = format!("{e:#}"),
                    }
                }
                self.refresh(ui.ctx());
            }
        });
        ui.add_space(8.);
        let Some(root) = self.root.clone() else {
            if self.library == Library::Obsidian {
                self.connector(ui, ime);
                if notebook::vault().is_some() && !self.status.is_empty() {
                    ui.label(&self.status);
                }
            } else if !self.status.is_empty() {
                ui.label(&self.status);
            }
            return None;
        };
        if !self.bulk.trash {self.capture_panel(ui, &root);}
        if self.next_check.is_none_or(|at| Instant::now() >= at) {
            self.next_check = Some(Instant::now() + Duration::from_secs(1));
            if let Some(note) = &mut self.note
                && note.draft_title.is_none()
                && let Some(stamp) = note_stamp(&root, &note.path)
                && note.stamp != Some(stamp)
            {
                if dirty {
                    self.status = "The saved note changed. Your draft is still open.".into();
                } else {
                    match Note::open(&root, note.path.clone()) {
                        Ok(mut fresh) => {
                            fresh.preview = note.preview;
                            *note = fresh;
                            self.selection = None;
                        }
                        Err(error) => self.status = format!("{error:#}"),
                    }
                }
            }
        }
        let mut attachment = None;
        let mut refresh = false;
        if self.note.is_none() && !self.bulk.active && !self.bulk.trash && super::thread_view::menu_item(ui, Icon::New, &Hotkey::NewNote.hint(prefs, "New note")) {
            self.new_draft();
        }
        if let Some(note) = &mut self.note {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
            if !note.reported && ui.input(|i| i.focused) && let Some(stamp) = note.stamp {
                self.activity.set_unread(self.library, &root, &note.path, stamp, false);
                note.reported = true;
            }
            let close = egui::ScrollArea::vertical()
                .id_salt("note-editor-scroll")
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(680.));
                    let mut close = false;
                    ui.horizontal_wrapped(|ui| {
                        close = ui.add_enabled_ui(!dirty, |ui| small(ui, Icon::Back, "All notes")).inner;
                        if note.draft_title.is_none() {
                            let pinned = self.activity.pinned(self.library, &root, &note.path);
                            if crate::widgets::small_control(ui, Icon::Pin, if pinned { "Unpin note" } else { "Pin note" }, pinned).clicked() {
                                self.activity.pin(self.library, &root, &note.path, !pinned);
                            }
                            ui.label(
                                RichText::new(
                                    note.path.file_stem().unwrap_or_default().to_string_lossy(),
                                )
                                .strong()
                                .size(20.),
                            );
                        }
                    });
                    if close {
                        return true;
                    }
                    if self.library == Library::Spindle && note.draft_title.is_none() {
                        for (id, profile) in &state.bobbins.profiles {
                            for (key, page) in &profile.desk.book.pages {
                                if page.source.as_ref() != Some(&note.path) { continue; }
                                let Some(change) = &page.suggestion else { continue };
                                egui::CollapsingHeader::new(format!("Suggested edits · {}", profile.draft.name))
                                    .id_salt(("note-review", id, key))
                                    .show(ui, |ui| {
                                        if let Some(edit) = super::bobbins::review_suggestions(
                                            ui, key, page, change, Some(&note.saved), dirty,
                                        ) {
                                            let cmd = serde_json::json!({"action":"journal","id":id,"edit":edit});
                                            self.review_command = Some(format!("/bobbin {cmd}"));
                                        }
                                    });
                            }
                        }
                    }
                    if let Some(title) = &mut note.draft_title {
                        ime.field(ui, "draft-note-title", title, Default::default(), |field| {
                            field
                                .hint_text("Note title")
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(12, 8))
                        });
                        ui.add_space(4.);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if small(ui, Icon::Rename, "Edit Markdown") {
                            note.preview = false;
                        }
                        if small(ui, Icon::Eye, "Preview Markdown") {
                            note.preview = true;
                        }
                        if ui
                            .add_enabled_ui(note.modified() || note.draft_title.is_some(),
                            |ui| crate::widgets::control(ui, Icon::Check, "Save", egui::vec2(76., 30.), false)
                                .on_hover_text(Hotkey::Save.hint(prefs, "Save note")).clicked()).inner
                        {
                            match note.save(&root) {
                                Ok(()) => {
                                    self.status = "Note saved".into();
                                    refresh = true;
                                }
                                Err(error) => self.status = format!("{error:#}"),
                            }
                        }
                        if ui
                            .add_enabled_ui(note.draft_title.is_none() && !note.modified(),
                                |ui| small(ui, Icon::Attach, "Attach this saved note to the current chat")).inner
                        {
                            let name = note
                                .path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            attachment = Some((name, note.saved.clone()));
                        }
                        if small(ui, Icon::Import, &Hotkey::ExportNote.hint(prefs, "Export Markdown")) {
                            self.status = match export_markdown(note) {
                                Ok(Some(path)) => format!("Exported {}", crate::projects::display_path(&path)),
                                Ok(None) => String::new(),
                                Err(error) => format!("Couldn't export Markdown: {error:#}"),
                            };
                        }
                        if note.draft_title.is_none() && small(ui, Icon::Clock, "Note versions") {
                            match notebook::resolve(&root, &note.path) {
                                Ok(path) => self.history_request = Some(path),
                                Err(error) => self.status = format!("{error:#}"),
                            }
                        }
                        if small(ui, Icon::Chat, "Chat about this note") {
                            let ready = if !self.chat && note.draft_title.is_some() { note.save(&root) } else { Ok(()) };
                            match ready {
                                Ok(()) => {
                                    self.chat = !self.chat;
                                    self.chat_focus = self.chat;
                                    self.chat_request = self.chat.then(|| Link { library: self.library, path: note.path.clone() });
                                    refresh = self.chat;
                                }
                                Err(error) => self.status = format!("{error:#}"),
                            }
                        }
                        if self.voice.recording().is_some() {
                            if small(ui, Icon::Stop, "Finish note dictation") {
                                self.voice.stop_recording(ui.ctx());
                            }
                            if crate::widgets::close_button(ui, "Cancel recording").clicked() { self.voice.cancel_recording(); }
                        } else if self.voice.transcribing() {
                            ui.spinner();
                        } else if small(ui, Icon::Mic, "Dictate into this note") {
                            if let Err(error) = self.voice.start_recording(speech.clone(), live, None) { self.status = format!("{error:#}"); }
                            note.preview = false;
                        }
                        #[cfg(any(windows, target_os = "linux"))]
                        if self.library == Library::Obsidian
                            && note.draft_title.is_none()
                            && ui.button("Open in Obsidian").clicked()
                        {
                            self.status = open_obsidian(&root, &note.path)
                                .err()
                                .map_or_else(String::new, |e| format!("{e:#}"));
                        }
                        if (note.modified() || note.draft_title.is_some())
                            && !recording && small(ui, Icon::Undo, "Discard unsaved edits")
                        {
                            if note.draft_title.is_some() {
                                close = true;
                            } else {
                                match Note::open(&root, note.path.clone()) {
                                    Ok(fresh) => {
                                        *note = fresh;
                                        self.status.clear();
                                    }
                                    Err(e) => self.status = format!("{e:#}"),
                                }
                            }
                        }
                    });
                    if close {
                        return true;
                    }
                    self.voice.preview(ui);
                    if note.modified() {
                        ui.weak("Unsaved edits");
                    }
                    if !self.status.is_empty() {
                        ui.label(&self.status);
                    }
                    ui.separator();
                    if note.preview {
                        let mut markdown = reader::Markdown::note(ui, &note.text);
                        markdown.show(
                            ui,
                            false,
                            &mut Default::default(),
                            &mut |ui, url| {
                                render_image(ui, &root, &note.path, &mut note.images, url)
                            },
                            false,
                        );
                    } else {
                        let key = ("markdown-note", self.library as u8, &note.path);
                        let id = ui.make_persistent_id(key);
                        if let Some(text) = polled.dictated.as_deref().filter(|text| !text.is_empty()) {
                            apply(ui, id, &mut note.text, Format::Insert(text.to_owned()));
                        }
                        if let Some(action) = toolbar(ui) {
                            apply(ui, id, &mut note.text, action);
                        }
                        #[cfg(windows)]
                        if ui.small_button("Add image file…").clicked()
                            && let Some(source) = rfd::FileDialog::new()
                                .add_filter("PNG or JPEG", &["png", "jpg", "jpeg"])
                                .pick_file()
                        {
                            match copy_image(&root, &note.path, &source) {
                                Ok(image) => {
                                    apply(ui, id, &mut note.text, Format::ImageFile(image))
                                }
                                Err(e) => self.status = format!("{e:#}"),
                            }
                        }
                        let response = ime.multiline(ui, key, &mut note.text, |field| {
                            field
                                .font(egui::TextStyle::Monospace)
                                .desired_rows(11)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(9, 8))
                                .hint_text("Write your note in Markdown…")
                        });
                        if std::mem::take(&mut self.focus_editor) {
                            response.request_focus();
                        }
                        if response.changed() {
                            self.status.clear();
                        }
                        let range = editor_selection(ui, id, &note.text);
                        let selected: String = note.text.chars().skip(range.start).take(range.len()).collect();
                        self.selection = (!selected.is_empty()).then(|| selected.clone());
                        response.context_menu(|ui| {
                            if ui.add_enabled(!selected.is_empty(), egui::Button::new("Copy")).clicked() {
                                #[cfg(target_os = "android")]
                                crate::android::copy_text(&selected);
                                ui.ctx().copy_text(selected.clone());
                                ui.close_menu();
                            }
                            if ui.button("Select all").clicked() {
                                let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                                state.cursor.set_char_range(Some(CCursorRange {
                                    primary: CCursor::new(note.text.chars().count()),
                                    secondary: CCursor::new(0),
                                }));
                                state.store(ui.ctx(), id);
                                ui.memory_mut(|memory| memory.request_focus(id));
                                ui.close_menu();
                            }
                            if ui.add_enabled(!selected.is_empty(), egui::Button::new("Add to Note")).clicked() {
                                self.capture = Some(selected);
                                self.chat = false;
                                ui.close_menu();
                            }
                        });
                    }
                    false
                })
                .inner;
            if close {
                self.note = None;
                self.chat = false;
                self.selection = None;
                self.status.clear();
            }
        } else {
            if !self.status.is_empty() {
                ui.label(&self.status);
            }
            if self.bulk.trash {ui.strong("Trash");}
            if self.bulk_controls(ui,&root,ime,state) {return None;}
            let before=self.filter.clone();
            ime.field(
                ui,
                "notes-filter",
                &mut self.filter,
                Default::default(),
                |field| {
                    field
                        .hint_text("Find a note by name")
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(12, 8))
                },
            );
            if before!=self.filter {
                let active=self.bulk.active;
                self.bulk.reset();
                self.bulk.active=active;
            }
            let filter = self.filter.to_lowercase();
            let mut open = None;
            ui.scope(|ui| {
                if self.listing.is_some() {
                    ui.spinner();
                }
                if self.files.is_empty() && self.listing.is_none() {
                    ui.weak(if self.bulk.trash { "Trash is empty." } else { "No notes in this folder." });
                }
                let columns = ((ui.available_width() + 10.) / 180.).floor().clamp(1., 5.) as usize;
                let width = ((ui.available_width() - (columns - 1) as f32 * 10.) / columns as f32)
                    .min(232.);
                let cards: Vec<_> = self
                    .files
                    .iter()
                    .filter(|card| {
                        filter.is_empty()
                            || card.path.to_string_lossy().to_lowercase().contains(&filter)
                    })
                    .collect();
                if !self.files.is_empty() && cards.is_empty() {
                    ui.weak("No matching notes.");
                }
                if !cards.is_empty() {
                    let height = (width * 0.84).max(116.);
                    egui::ScrollArea::vertical()
                        .id_salt("sticky-cards")
                        .show_rows(
                            ui,
                            height + 6.,
                            cards.len().div_ceil(columns),
                            |ui, rows| {
                                for row in rows {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.;
                                        for &card in cards.iter().skip(row * columns).take(columns)
                                        {
                                            let item = self.activity.card(self.library, &root, &card.path);
                                            let pinned = item.is_some_and(|i| i.pinned);
                                            let unread = item.is_some_and(|i| i.unread);
                                            let stamp = item.map(|i| i.stamp);
                                            let picked=self.bulk.paths.contains(&card.path);
                                            let response = sticky_card(ui, card, egui::vec2(width, height), pinned, unread, self.bulk.active.then_some(picked));
                                            if response.clicked() {
                                                let modifiers=ui.input(|i|i.modifiers);
                                                if self.bulk.active || self.bulk.trash || modifiers.command || modifiers.shift {
                                                    self.bulk.toggle(&card.path,modifiers.shift,&cards);
                                                } else { open = Some(card.path.clone()); }
                                            }
                                            if self.bulk.trash || self.bulk.active {continue;}
                                            response.context_menu(|ui| {
                                                if ui.button(if pinned { "Unpin note" } else { "Pin note" }).clicked() {
                                                    self.activity.pin(self.library, &root, &card.path, !pinned);
                                                    ui.close_menu();
                                                }
                                                if let Some(stamp) = stamp && ui.button(if unread { "Mark as read" } else { "Mark as unread" }).clicked() {
                                                    self.activity.set_unread(self.library, &root, &card.path, stamp, !unread);
                                                    ui.close_menu();
                                                }
                                            });
                                        }
                                    });
                                    ui.add_space(6.);
                                }
                            },
                        );
                }
            });
            if let Some(path) = open {
                match Note::open(&root, path) {
                    Ok(note) => {
                        self.note = Some(note);
                        self.selection = None;
                        self.status.clear();
                    }
                    Err(e) => self.status = format!("{e:#}"),
                }
            }
        }
        if refresh {
            self.activity.invalidate();
            if let Some(note) = &mut self.note && !note.reported && let Some(stamp) = note.stamp {
                self.activity.set_unread(self.library, &root, &note.path, stamp, false);
                note.reported = true;
            }
            self.refresh(ui.ctx());
        }
        attachment
    }
}

fn append(text: &mut String, excerpt: &str) {
    if !text.is_empty() && !text.ends_with("\n\n") {
        if !text.ends_with('\n') { text.push('\n'); }
        text.push('\n');
    }
    text.push_str(excerpt);
}

fn note_stamp(root: &Path, relative: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(notebook::resolve(root, relative).ok()?).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn export_markdown(note: &Note) -> anyhow::Result<Option<PathBuf>> {
    let name = if let Some(title) = &note.draft_title {
        let clean: String = title.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')).take(120).collect();
        let title = if clean.trim().is_empty() { "Untitled note" } else { clean.trim() };
        if title.to_ascii_lowercase().ends_with(".md") { title.into() } else { format!("{title}.md") }
    } else {
        note.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    };
    #[cfg(target_os = "android")]
    return crate::android::download_file(&name, note.text.as_bytes()).map(|path| Some(path.into()));
    #[cfg(not(target_os = "android"))]
    {
        let Some(target) = super::download_target(&name) else { return Ok(None) };
        if let Some(folder) = target.parent() { std::fs::create_dir_all(folder)?; }
        crate::tools::write_generated(&target, note.text.as_bytes(), cfg!(windows))?;
        Ok(Some(target))
    }
}

fn card_excerpt(root: &Path, path: &Path) -> String {
    use std::io::Read;
    let Ok(path) = notebook::resolve(root, path) else {
        return String::new();
    };
    let Ok(file) = std::fs::File::open(path) else {
        return String::new();
    };
    let mut bytes = vec![];
    if file.take(801).read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let Ok(text) =
        crate::documents::decode_prefix(&bytes[..bytes.len().min(800)], bytes.len() > 800)
    else {
        return String::new();
    };
    let mut lines = text.lines().peekable();
    if lines.peek().is_some_and(|line| line.trim() == "---") {
        lines.next();
        for line in lines.by_ref() {
            if line.trim() == "---" {
                break;
            }
        }
    }
    lines
        .filter(|line| !line.starts_with("# "))
        .flat_map(str::split_whitespace)
        .take(27)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(180)
        .collect()
}

fn sticky_card(
    ui: &mut egui::Ui,
    card: &NoteCard,
    size: egui::Vec2,
    pinned: bool,
    unread: bool,
    selected: Option<bool>,
) -> egui::Response {
    let size = egui::vec2(size.x.max(1.), size.y);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let dark = ui.visuals().dark_mode;
    let paper = if dark {
        egui::Color32::from_rgb(60, 51, 34)
    } else {
        egui::Color32::from_rgb(255, 243, 189)
    };
    let edge = if dark {
        egui::Color32::from_rgb(102, 82, 48)
    } else {
        egui::Color32::from_rgb(198, 166, 87)
    };
    let color = if dark {
        egui::Color32::from_rgb(252, 229, 170)
    } else {
        egui::Color32::from_rgb(67, 50, 21)
    };
    ui.painter().rect(
        rect,
        6.,
        if response.hovered() {
            paper.lerp_to_gamma(edge, 0.21)
        } else {
            paper
        },
        if selected == Some(true) {
            egui::Stroke::new(3_f32, ui.visuals().selection.stroke.color)
        } else {
            egui::Stroke::new(1_f32, edge)
        },
        egui::StrokeKind::Inside,
    );
    let fold = rect.right_bottom() - egui::vec2(2., 2.);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![fold - egui::vec2(15., 0.), fold - egui::vec2(0., 15.), fold],
        edge,
        egui::Stroke::NONE,
    ));
    let mut content = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(12.))
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    content.set_clip_rect(content.clip_rect().intersect(rect.shrink(10.)));
    let title = card.path.file_stem().unwrap_or_default().to_string_lossy();
    if pinned || unread || selected.is_some() {
        content.horizontal(|ui| {
            if let Some(on) = selected {
                ui.label(
                    RichText::new(if on { "☑" } else { "☐" })
                        .strong()
                        .color(color),
                );
            }
            if pinned {
                crate::widgets::symbol(ui, Icon::Pin, color);
            }
            if unread {
                ui.label(RichText::new("● Unread").strong().color(color));
            }
        });
    }
    content.add(
        egui::Label::new(RichText::new(title.as_ref()).strong().color(color))
            .truncate()
            .selectable(false),
    );
    content.add_space(6.);
    content.add(
        egui::Label::new(RichText::new(&card.excerpt).color(color.gamma_multiply(0.86)))
            .wrap()
            .selectable(false),
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title.as_ref()));
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(card.path.display().to_string())
}

impl super::Desktop {
    pub(super) fn notes_page(&mut self, ui: &mut egui::Ui) {
        if self.notebook.chat && ui.available_width() >= 740. {
            ui.columns(2, |columns| {
                self.note_editor(&mut columns[0]);
                self.note_chat(&mut columns[1]);
            });
        } else if self.notebook.chat {
            ui.horizontal(|ui| {
                if ui.selectable_label(!self.notebook.chat_focus, "Note").clicked() { self.notebook.chat_focus = false; }
                if ui.selectable_label(self.notebook.chat_focus, "Chat").clicked() { self.notebook.chat_focus = true; }
                if crate::widgets::close_button(ui, "Close note chat").clicked() { self.notebook.chat = false; }
            });
            if self.notebook.chat && self.notebook.chat_focus { self.note_chat(ui); } else { self.note_editor(ui); }
        } else {
            self.note_editor(ui);
        }
    }

    fn note_editor(&mut self, ui: &mut egui::Ui) {
        if self.notebook.library == Library::Spindle && !self.view.state.bobbins.profiles.is_empty()
            && let Some(note) = self.notebook.note.as_ref().filter(|n|n.draft_title.is_none() && !n.modified()) {
            let mut choice = None;
            egui::CollapsingHeader::new("Share with a Bobbin…").show(ui, |ui| {
                ui.weak("Share a snapshot of this saved note. Its model can read the text. Only changes you merge will update your note.");
                for (id, p) in &self.view.state.bobbins.profiles {
                    if p.archived { continue; }
                    let shared = p.desk.book.pages.values().any(|page|page.source.as_ref()==Some(&note.path));
                    if shared {
                        ui.weak(format!("Shared with {} · Suggestions only",p.draft.name));
                    } else if ui.add_enabled(p.draft.continuity && !p.desk.book.disabled,
                        egui::Button::new(format!("Share with {}",p.draft.name))).on_disabled_hover_text("Enable memory and notebook access first").clicked() {
                        choice=Some(serde_json::json!({"action":"journal","id":id,"edit":{"operation":"lend","path":note.path,"hash":crate::tools::hash(note.saved.as_bytes())}}));
                    }
                }
            });
            if let Some(cmd)=choice { self.send(format!("/bobbin {cmd}")); }
        }
        let settings = self.speech_settings();
        let moving = self.notebook.bulk.moving();
        if let Some((name, text)) =
            self.notebook
                .show(ui, &mut self.android_ime, &settings, &self.view.state)
        {
            self.attach_text(name, text);
            self.page = Page::Chat;
        }
        if let Some(cmd) = self.notebook.review_command.take() {
            self.send(cmd);
        }
        if moving && !self.notebook.bulk.moving() {
            self.attachment_picker.loaded = None;
            self.attachment_picker.pending = None;
            self.attachment_picker.list.clear();
            self.attachment_picker.picked = None;
        }
        if let Some(chat) = self.notebook.bulk.attach_to.take() {
            let result = self.notebook.library.root().and_then(|root| {
                anyhow::ensure!(
                    self.notebook.root.as_ref() == Some(&root),
                    "The notes folder changed. Refresh notes first."
                );
                self.attach_notes(chat, &root, &self.notebook.bulk.paths.clone())
            });
            match result {
                Ok(()) => {
                    self.notebook.bulk.reset();
                    if chat == self.view.state.chat_id {
                        self.navigate_to(Page::Chat);
                    } else {
                        self.open_conversation(chat);
                    }
                }
                Err(error) => self.notebook.status = format!("No notes attached. {error:#}"),
            }
        }
        if let Some(note) = self.notebook.chat_request.take() {
            self.send(format!(
                "/note-chat {}",
                serde_json::to_string(&note).expect("Serializable note link")
            ));
        }
        if let Some(path) = self.notebook.history_request.take() {
            self.open_file_history(path);
        }
    }

    fn note_chat(&mut self, ui: &mut egui::Ui) {
        let Some(note) = self.notebook.link() else { return };
        ui.horizontal_wrapped(|ui| {
            crate::widgets::symbol(ui, Icon::Chat, crate::widgets::accent());
            ui.label(RichText::new(note.title()).strong()).on_hover_text("Prompts here include the open note and any selected passage.");
            if crate::widgets::close_button(ui, "Close note chat").clicked() { self.notebook.chat = false; }
        });
        if !self.notebook.chat { return; }
        if self.view.state.thread.note.as_ref() != Some(&note) {
            if ui.button("Open note chat").clicked() {
                self.send(format!("/note-chat {}", serde_json::to_string(&note).expect("Serializable note link")));
            }
            return;
        }
        ui.separator();
        egui::TopBottomPanel::bottom("note-chat-composer").frame(egui::Frame::NONE).show_inside(ui, |ui| {
            self.composer_contents(ui);
        });
        self.conversation(ui, ui.max_rect().left());
    }

    pub(super) fn note_evidence(&self) -> Vec<super::paste::Draft> {
        let note = self.notebook.note.as_ref();
        if self.page != Page::Notes || !self.notebook.chat
            || self.view.state.thread.note.as_ref() != self.notebook.link().as_ref()
        {
            return Vec::new();
        }
        let Some(note) = note else { return Vec::new() };
        let mut files = vec![super::paste::Draft { name: "Open-note.md".into(), body: note.text.clone() }];
        if let Some(text) = &self.notebook.selection {
            files.push(super::paste::Draft { name: "Selected-passage.md".into(), body: text.clone() });
        }
        files
    }

    fn attach_saved_note(&mut self, note: &Link) -> bool {
        match note.library.root().and_then(|root| notebook::read(&root, &note.path)) {
            Ok(text) => {
                let name = note.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.attach_text(name, text)
            }
            Err(error) => { self.notice = format!("Couldn't attach note: {error:#}"); false }
        }
    }

    pub(super) fn note_mentions(&mut self, ui: &mut egui::Ui) {
        let Some((start, query)) = mention_tail(&self.draft) else { return };
        self.attachment_picker.update(ui.ctx());
        let choices = self.attachment_picker.rows(query).take(5).cloned().collect::<Vec<_>>();
        if choices.is_empty() { return; }
        let mut picked = None;
        ui.horizontal_wrapped(|ui| {
            ui.weak("Attach note");
            for path in choices {
                let note = Link { library: self.attachment_picker.library, path };
                if ui.small_button(note.title()).on_hover_text(note.path.to_string_lossy()).clicked() {
                    picked = Some(note);
                }
            }
        });
        if let Some(note) = picked && self.attach_saved_note(&note) {
            let title = note.title();
            let reference = if title.chars().any(char::is_whitespace) { format!("#[{title}] ") } else { format!("#{title} ") };
            self.draft.replace_range(start.., &reference);
            self.focus = true;
        }
    }

    pub(super) fn attachment_menu(&mut self, ui: &mut egui::Ui, compact: bool) {
        use super::composer_tools::tool_row;
        use super::settings::ComposerMenu;
        let menu = ComposerMenu::Attachments;
        let open = ComposerMenu::current(ui.ctx());
        let button = if compact {
            let button = crate::widgets::small_control_sized(
                ui, Icon::New, "Message tools", open.is_some_and(|m| !matches!(m, ComposerMenu::Models | ComposerMenu::RunOn)),
                egui::vec2(38., 38.),
            );
            #[cfg(test)]
            ui.ctx().data_mut(|data| data.insert_temp(egui::Id::new("composer-tools-hit-target"), button.interact_rect));
            if self.compact_tool_popup(ui, &button) { return; }
            button
        } else {
            crate::widgets::small_control(ui, Icon::Attach, "Attach files, notes, or a conversation", open == Some(menu))
        };
        if button.clicked() { self.attachment_picker.tab = AttachmentTab::Sources; self.attachment_picker.filter.clear(); self.attachment_picker.picked=None; }
        let mut files = false;
        let mut note = None;
        let mut chat = None;
        let tools = compact && matches!(self.attachment_picker.tab, AttachmentTab::Sources);
        let title = if tools { "Message tools" } else { "Attach to message" };
        menu.show_named(ui, &button, title, if tools { 268. } else { 400. }, |ui, height| {
            match self.attachment_picker.tab {
                AttachmentTab::Sources => {
                    // Show a scroll thumb when the keyboard leaves only a few rows visible.
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.;
                        // Keep the full touch height and leave room for Worklist and recovery.
                        let notes = if compact && ui.available_width() >= 200. {
                            ui.columns(2, |cols| {
                                files = tool_row(&mut cols[0], Icon::Folder, "Files");
                                tool_row(&mut cols[1], Icon::Memory, "Notes")
                            })
                        } else {
                            files = tool_row(ui, Icon::Folder, "Files");
                            tool_row(ui, Icon::Memory, "Notes")
                        };
                        if notes { self.attachment_picker.tab = AttachmentTab::Notes; }
                        if tool_row(ui, Icon::Chat, "Another conversation") { self.attachment_picker.tab = AttachmentTab::Conversations; }
                        if crate::computer_use::SUPPORTED && tool_row(ui, Icon::Screen, "Background draft") {
                            ComposerMenu::dismiss(ui.ctx());
                            self.draft_ui.open = true;
                        }
                        if compact { self.more_message_tools(ui); }
                    });
                }
                AttachmentTab::Notes => note = self.attachment_picker.notes(ui, &mut self.android_ime, height - 70.,true),
                AttachmentTab::Conversations => {
                    self.android_ime.field(ui, "attach-chat-filter", &mut self.attachment_picker.filter, Default::default(),
                        |field| field.hint_text("Find a conversation").desired_width(f32::INFINITY));
                    let filter = self.attachment_picker.filter.to_lowercase();
                    egui::ScrollArea::vertical().max_height((height - 36.).max(32.)).show(ui, |ui| {
                        for (&id, conversation) in self.view.state.chats.iter().rev() {
                            if conversation.history.is_empty() { continue; }
                            let title = conversation.thread.label(&conversation.history);
                            if title.to_lowercase().contains(&filter) && super::thread_view::menu_item(ui, Icon::Chat, title) { chat = Some(id); }
                        }
                    });
                }
            }
        });
        if std::mem::take(&mut self.attachment_picker.attach_many)
            && let Some(paths)=self.attachment_picker.picked.take() {
            match self.attachment_picker.library.root().and_then(|root|self.attach_notes(self.view.state.chat_id,&root,&paths)) {
                Ok(())=>{ComposerMenu::dismiss(ui.ctx());}
                Err(error)=>{
                    self.attachment_picker.picked=Some(paths);
                    self.attachment_picker.error=format!("No notes attached. {error:#}");
                }
            }
        }
        if files || note.is_some() || chat.is_some() { ComposerMenu::dismiss(ui.ctx()); }
        if files {
            #[cfg(windows)]
            if let Some(paths) = rfd::FileDialog::new().set_directory(&self.root).pick_files() {
                for path in paths {
                    if super::image_file(&path) { self.attach_image_file(ui.ctx(), &path); }
                    else { self.attach_file(&path); }
                }
            }
            #[cfg(target_os = "android")]
            if self.attachment_picker.android_target.is_none() {
                match crate::android::choose_attachment_file() {
                    Ok(()) => self.attachment_picker.android_target = Some(self.view.state.chat_id),
                    Err(error) => self.notice = format!("Couldn't open the Android file picker: {error}"),
                }
            }
            #[cfg(not(any(windows, target_os = "android")))]
            self.compose("/add ");
        }
        if let Some(note) = note { self.attach_saved_note(&note); }
        if let Some(id) = chat && let Some((thread, history)) = self.view.state.thread_data(id) {
            let title = thread.label(history);
            let mut text = format!("# {title}\n");
            for (index, message) in history.iter().enumerate() {
                if thread.tool_results.contains(&index) { continue; }
                let speaker = if message.role == "user" { "You" } else { "Assistant" };
                text.push_str(&format!("\n## {speaker}\n\n{}\n", message.content));
                if text.len() >= crate::pastes::MAX_BYTES {
                    self.notice = "This conversation is too large to attach. Select a passage to share.".into();
                    return;
                }
            }
            self.attach_text(format!("Conversation-{id}.md"), text);
        }
    }

    #[cfg(target_os = "android")]
    pub(super) fn poll_attachment_file(&mut self, ctx: &egui::Context) {
        let Some(chosen) = crate::android::take_attachment_file() else { return };
        let target = self.attachment_picker.android_target.take();
        match chosen {
            Ok(Some((path, name))) => {
                if let Some(chat) = target.filter(|chat| self.view.state.thread_data(*chat).is_some()) {
                    if super::image_file(&path) {
                        match std::fs::read(&path) {
                            Ok(bytes) => self.add_image_to(ctx, chat, name, bytes),
                            Err(error) => self.notice = format!("Couldn't read the image: {error}"),
                        }
                    } else if crate::speech::is_audio(&name) {
                        let speech = self.speech_settings();
                        self.notice = self.voice.attach(speech, chat, &path)
                            .map_or_else(|error| format!("Couldn't attach {name}: {error:#}"), |_| format!("Transcribing {name}…"));
                    } else {
                        match crate::pastes::file_text(&path) {
                            Ok(text) => { self.attach_text_to(chat, name, text); }
                            Err(error) => self.notice = format!("Couldn't attach {name}: {error:#}"),
                        }
                    }
                }
                let _ = std::fs::remove_file(&path);
            }
            Err(error) => self.notice = error,
            Ok(None) => {}
        }
    }

    pub(super) fn project_note_section(&mut self, ui: &mut egui::Ui, project: &Path) {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Notes");
            if small(ui, Icon::Attach, "Attach a saved note to this project") {
                self.attachment_picker.project = (self.attachment_picker.project.as_deref() != Some(project)).then(|| project.to_owned());
                self.attachment_picker.filter.clear();
            }
        });
        if self.attachment_picker.project.as_deref() == Some(project)
            && let Some(note) = self.attachment_picker.notes(ui, &mut self.android_ime, 160.,false)
        {
            self.attachment_picker.project = None;
            self.send(format!("/project-note attach {}", serde_json::json!([project, note])));
        }
        let mut remove = None;
        if let Some(notes) = self.view.state.project_notes.get(project) {
            for note in notes {
                ui.horizontal_wrapped(|ui| {
                    if super::thread_view::menu_item(ui, Icon::Memory, &note.path) {
                        self.reader.open_output(note.path.clone(), note.text.clone());
                    }
                    if crate::widgets::close_button(ui, "Detach note from project").clicked() {
                        remove = Some(note.path.clone());
                    }
                });
            }
        }
        if let Some(name) = remove { self.send(format!("/project-note remove {}", serde_json::json!([project, name]))); }
    }
}

fn mention_tail(draft: &str) -> Option<(usize, &str)> {
    let start = draft.rfind('#')?;
    let query = &draft[start + 1..];
    if draft[..start].chars().next_back().is_some_and(|c| !c.is_whitespace())
        || query.len() > 90 || query.ends_with(char::is_whitespace) || query.contains('\n')
    {
        return None;
    }
    Some((start, query.strip_prefix('[').unwrap_or(query).trim_end_matches(']')))
}

#[cfg(any(windows, target_os = "linux"))]
fn open_obsidian(root: &Path, path: &Path) -> anyhow::Result<()> {
    let path = notebook::resolve(root, path)?;
    let mut url = reqwest::Url::parse("obsidian://open")?;
    url.query_pairs_mut()
        .append_pair("path", &crate::projects::display_path(&path));
    webbrowser::open(url.as_str())?;
    Ok(())
}

fn render_image(
    ui: &mut egui::Ui,
    root: &Path,
    note: &Path,
    images: &mut HashMap<String, Option<egui::TextureHandle>>,
    url: &str,
) {
    if let Ok(link) = reqwest::Url::parse(url)
        && matches!(link.scheme(), "http" | "https")
    {
        ui.hyperlink_to("Open linked image", link.as_str());
        return;
    }
    let image = images.entry(url.to_owned()).or_insert_with(|| {
        let relative = crate::html_preview::decode(url)?;
        let path = notebook::resolve(root, &note.parent()?.join(relative)).ok()?;
        let pixels = super::artifact_thumbnail(&path, path.metadata().ok()?.len())?;
        Some(
            ui.ctx()
                .load_texture(url, pixels, egui::TextureOptions::LINEAR),
        )
    });
    if let Some(image) = image {
        let size = image.size_vec2();
        ui.add(egui::Image::new((
            image.id(),
            size * (ui.available_width() / size.x).min(1.),
        )));
    } else {
        ui.weak("Image unavailable in this note folder");
    }
}

#[cfg(windows)]
fn copy_image(root: &Path, note: &Path, source: &Path) -> anyhow::Result<String> {
    use std::{fs, io::Read};
    let ext = source
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    anyhow::ensure!(
        matches!(ext.as_str(), "png" | "jpg" | "jpeg"),
        "Choose a PNG or JPEG image"
    );
    let mut bytes = Vec::new();
    const LIMIT: u64 = 16 * 1024 * 1024;
    fs::File::open(source)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= LIMIT as usize,
        "Choose an image up to 16 MiB"
    );
    anyhow::ensure!(
        matches!(
            image::guess_format(&bytes)?,
            image::ImageFormat::Png | image::ImageFormat::Jpeg
        ),
        "Choose a PNG or JPEG image"
    );
    let name = format!(
        "note-image-{}.{ext}",
        crate::sync::core::hex(&crate::vault::random::<8>()?)
    );
    let relative = format!("note-images/{name}");
    let path = notebook::resolve(
        root,
        &note.parent().unwrap_or(Path::new("")).join(&relative),
    )?;
    fs::create_dir_all(path.parent().unwrap())?;
    crate::tools::write_generated(&path, &bytes, false)?;
    Ok(relative)
}

enum Format {
    Heading(&'static str),
    Wrap(&'static str, &'static str, &'static str),
    Table,
    Tag,
    Insert(String),
    #[cfg(windows)]
    ImageFile(String),
}

fn toolbar(ui: &mut egui::Ui) -> Option<Format> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        for (label, hint, format) in [
            (
                RichText::new("H1").strong(),
                "Heading 1",
                Format::Heading("# "),
            ),
            (
                RichText::new("H2").strong(),
                "Heading 2",
                Format::Heading("## "),
            ),
            (
                RichText::new("B").strong(),
                "Bold",
                Format::Wrap("**", "**", "bold text"),
            ),
            (
                RichText::new("I").italics(),
                "Italic",
                Format::Wrap("*", "*", "italic text"),
            ),
            (RichText::new("List"), "Bullet list", Format::Heading("- ")),
            (
                RichText::new("Link"),
                "Insert link",
                Format::Wrap("[", "](https://)", "link text"),
            ),
            (RichText::new("Table"), "Insert table", Format::Table),
            (
                RichText::new("Image"),
                "Insert image with a URL or note-relative PNG or JPEG path",
                Format::Wrap("![", "](image.png)", "description"),
            ),
            (RichText::new("Tag"), "Insert a searchable tag", Format::Tag),
        ] {
            if ui.button(label).on_hover_text(hint).clicked() {
                action = Some(format);
            }
        }
    });
    action
}

fn apply(ui: &egui::Ui, id: egui::Id, text: &mut String, action: Format) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let selection = selection_range(&state, text);
    let selected = format_text(text, selection, action);
    state.cursor.set_char_range(Some(CCursorRange {
        primary: CCursor::new(selected.end),
        secondary: CCursor::new(selected.start),
    }));
    state.store(ui.ctx(), id);
    ui.memory_mut(|memory| memory.request_focus(id));
}

fn editor_selection(ui: &egui::Ui, id: egui::Id, text: &str) -> Range<usize> {
    selection_range(&egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default(), text)
}

fn selection_range(state: &egui::text_edit::TextEditState, text: &str) -> Range<usize> {
    state
        .cursor
        .char_range()
        .map(|range| {
            range.primary.index.min(range.secondary.index)
                ..range.primary.index.max(range.secondary.index)
        })
        .unwrap_or_else(|| {
            let end = text.chars().count();
            end..end
        })
}

fn format_text(text: &mut String, selection: Range<usize>, action: Format) -> Range<usize> {
    let byte = |n| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    let mut start = byte(selection.start);
    let end = byte(selection.end);
    let previous = &text[start..end];
    let (replacement, selection) = match action {
        Format::Insert(text) => {
            let end = text.chars().count();
            (text, end..end)
        }
        Format::Heading(prefix) => {
            start = text[..start].rfind('\n').map_or(0, |i| i + 1);
            let before = &text[start..end];
            let existing = before.trim_start_matches('#');
            let line = if existing.len() < before.len() {
                existing.strip_prefix(' ').unwrap_or(before)
            } else {
                before
            };
            let result = format!("{prefix}{line}");
            let pos = result.chars().count();
            (result, pos..pos)
        }
        Format::Wrap(before, after, placeholder) => {
            let label = if previous.is_empty() {
                placeholder
            } else {
                previous
            };
            let offset = before.chars().count();
            (
                format!("{before}{label}{after}"),
                offset..offset + label.chars().count(),
            )
        }
        #[cfg(windows)]
        Format::ImageFile(path) => {
            let label = if previous.is_empty() {
                "description"
            } else {
                previous
            };
            (format!("![{label}]({path})"), 2..2 + label.chars().count())
        }
        Format::Table => (
            "\n\n| Column 1 | Column 2 |\n| --- | --- |\n| Value | Value |\n\n".into(),
            4..12,
        ),
        Format::Tag => {
            let tag = notebook::parse_tag(previous).unwrap_or_else(|| "tag".into());
            let space = if text[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| !ch.is_whitespace())
            {
                " "
            } else {
                ""
            };
            let offset = space.len() + 1;
            (
                format!("{space}#{tag}"),
                offset..offset + tag.chars().count(),
            )
        }
    };
    let offset = text[..start].chars().count();
    text.replace_range(start..end, &replacement);
    offset + selection.start..offset + selection.end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_references_match_the_end_of_the_composer() {
        assert_eq!(mention_tail("Use #Launch"), Some((4, "Launch")));
        assert_eq!(mention_tail("Use #[Project plan]"), Some((4, "Project plan")));
        assert_eq!(mention_tail("https://example.com/#launch"), None);
        assert_eq!(mention_tail("Use #Launch "), None);
    }

    #[test]
    fn new_note_opens_the_toolbar_before_it_needs_a_title() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut notebook = Notebook {
            root: Some(root.path().canonicalize().unwrap()),
            ..Default::default()
        };
        let mut ime = ComposerIme::default();
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(390., 760.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        notebook.show(ui, &mut ime, &Default::default(), &Default::default());
                    });
                },
            )
        };
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        let first = draw(vec![]);
        let pos = first
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape, "New note"))
            .unwrap();
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(vec![egui::Event::PointerMoved(pos), click(true)]);
        let editor = draw(vec![click(false)]);
        for label in ["H1", "B", "I", "Link", "Table", "Image", "Tag", "Save"] {
            assert!(
                editor
                    .shapes
                    .iter()
                    .any(|shape| find(&shape.shape, label).is_some()),
                "missing {label}"
            );
        }
        assert!(notebook.note.unwrap().draft_title.is_some());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn markdown_actions_work_on_selected_unicode() {
        let mut text = "Hello 勉 café".to_owned();
        let range = format_text(&mut text, 6..7, Format::Wrap("**", "**", "bold"));
        assert_eq!(text, "Hello **勉** café");
        assert_eq!(range, 8..9);
        format_text(&mut text, 2..2, Format::Heading("## "));
        assert_eq!(text, "## Hello **勉** café");
    }
}
