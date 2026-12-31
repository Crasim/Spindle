//! Read-only file review. Selecting a row never replaces the open editor or runs HTML.
use super::ReaderPane;
use crate::desktop::{
    artifact_thumbnail,
    file_scan::Scan,
    file_versions, image_artifact,
    side_tabs::{ChatFile, Pick, Tab},
};
use eframe::egui;
use std::{
    fs,
    path::{Path, PathBuf},
};

mod formats;
mod model;
#[cfg(test)]
mod tests;
use crate::desktop::tool_syntax::Syntax;
use crate::documents::extension;

#[derive(Default)]
pub(super) struct Reviews {
    library: Review,
    files: Review,
    folder: Option<String>,
    external: Option<PathBuf>,
    direct: Option<ChatFile>,
}

/// Only turn a folder reference into a link if this reply already names its children.
/// The link filters known chat outputs. It never grants filesystem access.
pub(super) fn linked_folder(local: &str, files: &[String]) -> Option<String> {
    let local = local.trim_end_matches('/');
    if local.contains([':', '\\', '?', '#'])
        || local.chars().any(char::is_control)
        || local.split('/').any(|s| s.is_empty() || s.starts_with('.'))
    {
        return None;
    }
    [Some(local), local.strip_prefix("artifacts/")]
        .into_iter()
        .flatten()
        .find_map(|dir| {
            let prefix = format!("{dir}/");
            files
                .iter()
                .any(|file| file.replace('\\', "/").starts_with(&prefix))
                .then_some(prefix)
        })
}

#[derive(Clone, Default, Eq, Ord, PartialEq, PartialOrd)]
enum Cycle {
    #[default]
    All,
    Pictures,
    Models,
    Presented,
    Type(String),
}
impl Cycle {
    fn label(&self) -> String {
        match self {
            Cycle::All => "All files".into(),
            Cycle::Pictures => "Images".into(),
            Cycle::Models => "3D models".into(),
            Cycle::Presented => "This reply".into(),
            Cycle::Type(ext) if ext.is_empty() => "No extension".into(),
            Cycle::Type(ext) => ext.to_uppercase(),
        }
    }
}

#[derive(Default)]
struct Review {
    items: Vec<PathBuf>,
    pos: usize,
    matching: Vec<usize>,
    presented: std::collections::BTreeSet<PathBuf>,
    cycle: Cycle,
    types: std::collections::BTreeMap<Cycle, usize>,
    recursive: bool,
    loop_files: bool,
    log_start: bool,
    layout: Layout,
    companion: Option<usize>,
    input: Option<bool>,
    revision: u64,
    scan_revision: u64,
    expanded: bool,
    reveal: bool,
    scan: Scan<Result<Content, String>>,
    display: Option<Preview>,
    details: bool,
}

enum Content {
    Pixels(egui::ColorImage),
    Model(model::Mesh),
    Log(String, String),
    Binary(String),
    Text(String),
}
enum Preview {
    Picture(egui::TextureHandle),
    Model(Box<model::View>),
    Log(String, String),
    Binary(String),
    Text(String),
    Error(String),
}
const MAX_TEXT: usize = 64 * 1024;

fn short_text(raw: &[u8], json: bool) -> Result<Content, String> {
    let bytes = &raw[..raw.len().min(MAX_TEXT)];
    let mut text = crate::documents::decode_prefix(bytes, raw.len() > MAX_TEXT)
        .map_err(|_| "No text preview for this file.")?;
    if text.contains('\0') {
        return Err("No text preview for this file.".into());
    }
    if raw.len() > MAX_TEXT {
        text.push_str("\n\n… Showing the first 64 KB.");
    } else if json
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        && let Ok(pretty) = serde_json::to_string_pretty(&value)
        && pretty.len() <= MAX_TEXT
    {
        text = pretty;
    }
    Ok(Content::Text(text))
}

fn read(
    path: &Path,
    disk: Option<&Path>,
    snapshot: Option<&str>,
    root: Option<&Path>,
) -> Result<Content, String> {
    let json = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    if let Some(file) = disk {
        if let Some(root) = root {
            let safe = root
                .canonicalize()
                .and_then(|base| file.canonicalize().map(|p| p.starts_with(base)));
            if !safe.unwrap_or(false) {
                return Err("This file moved or is outside the selected folder.".into());
            }
        }
        if let Ok(meta) = fs::symlink_metadata(file) {
            if !meta.is_file() {
                return Err("Only regular files can be previewed.".into());
            }
            if image_artifact(&path.to_string_lossy()) {
                return artifact_thumbnail(file, meta.len())
                    .map(Content::Pixels)
                    .ok_or_else(|| {
                        "Unable to preview this image. Check its format and size.".into()
                    });
            }
            return formats::load(path, file, meta.len(), json);
        }
    }
    if let Some(text) = snapshot.filter(|s| !s.is_empty()) {
        return short_text(text.as_bytes(), json);
    }
    Err("File unavailable. Refresh the folder or choose another file.".into())
}

fn chat_paths(
    files: &[ChatFile],
    input: bool,
    path: &Path,
    recursive: bool,
    folder: Option<&str>,
) -> Vec<PathBuf> {
    files
        .iter()
        .filter(|f| {
            f.input == input
                && if recursive {
                    folder.is_none_or(|prefix| f.name.replace('\\', "/").starts_with(prefix))
                } else {
                    Path::new(&f.name).parent() == path.parent()
                }
        })
        .map(|f| PathBuf::from(&f.name))
        .collect()
}
fn chat_entry<'a>(files: &'a [ChatFile], input: bool, name: &Path) -> Option<&'a ChatFile> {
    files
        .iter()
        .find(|f| f.input == input && Path::new(&f.name) == name)
}

impl Review {
    fn current(&self) -> Option<&Path> {
        self.items.get(self.pos).map(PathBuf::as_path)
    }

    fn reset_preview(&mut self) {
        self.display = None;
        self.scan.invalidate();
        self.reveal = true;
    }

    fn select(&mut self, items: Vec<PathBuf>, path: &Path, input: Option<bool>) {
        let Some(pos) = items.iter().position(|p| p == path) else {
            self.close();
            return;
        };
        self.presented.clear();
        self.cycle = if image_artifact(&path.to_string_lossy()) {
            Cycle::Pictures
        } else {
            Cycle::Type(extension(path))
        };
        self.loop_files = matches!(self.cycle, Cycle::Type(_));
        self.input = input;
        self.log_start = false;
        self.install(items, pos);
        self.reset_preview();
        self.reveal = false;
    }
    fn install(&mut self, items: Vec<PathBuf>, pos: usize) {
        self.items = items;
        self.pos = pos;
        self.types.clear();
        self.types.insert(Cycle::All, self.items.len());
        for path in &self.items {
            *self.types.entry(Cycle::Type(extension(path))).or_default() += 1;
            if crate::model_preview::is_model(path) {
                *self.types.entry(Cycle::Models).or_default() += 1;
            }
            if self.presented.contains(path) {
                *self.types.entry(Cycle::Presented).or_default() += 1;
            }
            if image_artifact(&path.to_string_lossy()) {
                *self.types.entry(Cycle::Pictures).or_default() += 1;
            }
        }
        if !self.types.contains_key(&self.cycle) {
            self.cycle = Cycle::All;
        }
        self.filter(self.cycle.clone());
        self.companion = self.sidecar();
        self.details = false;
    }
    fn refresh(&mut self, items: Vec<PathBuf>) {
        let Some(pos) = items
            .iter()
            .position(|p| Some(p.as_path()) == self.current())
        else {
            self.close();
            return;
        };
        self.install(items, pos);
    }
    fn filter(&mut self, cycle: Cycle) {
        self.matching = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, path)| {
                match &cycle {
                    Cycle::All => true,
                    Cycle::Models => crate::model_preview::is_model(path),
                    Cycle::Presented => self.presented.contains(path),
                    Cycle::Pictures => image_artifact(&path.to_string_lossy()),
                    Cycle::Type(ext) => extension(path) == *ext,
                }
                .then_some(i)
            })
            .collect();
        self.cycle = cycle;
        if self.matching.binary_search(&self.pos).is_err() && !self.matching.is_empty() {
            self.go(0);
        }
    }
    fn close(&mut self) {
        self.items.clear();
        self.matching.clear();
        self.types.clear();
        self.companion = None;
        self.expanded = false;
        self.reset_preview();
        self.reveal = false;
    }
    fn sidecar(&self) -> Option<usize> {
        let path = self.current()?;
        if crate::model_preview::source_hint(&extension(path)).is_some() {
            return self.items.iter().position(|p| {
                p.parent() == path.parent()
                    && p.file_stem() == path.file_stem()
                    && crate::model_preview::is_model(p)
            });
        }
        if !image_artifact(&path.to_string_lossy()) {
            return None;
        }
        self.items.iter().position(|p| {
            p.parent() == path.parent()
                && p.file_stem() == path.file_stem()
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
    }

    fn showing(&self) -> Option<&Path> {
        if self.details
            && let Some(i) = self.companion
        {
            return Some(&self.items[i]);
        }
        self.current()
    }

    fn position(&self) -> (usize, usize) {
        (
            self.matching.binary_search(&self.pos).unwrap_or(0),
            self.matching.len(),
        )
    }
    fn step(&mut self, forward: bool) {
        let (pos, total) = self.position();
        if total < 2 {
            return;
        }
        if forward && (pos + 1 < total || self.loop_files) {
            self.go((pos + 1) % total);
        }
        if !forward && (pos > 0 || self.loop_files) {
            self.go((pos + total - 1) % total);
        }
    }
    fn go(&mut self, index: usize) {
        let Some(&pos) = self.matching.get(index) else {
            return;
        };
        self.pos = pos;
        self.companion = self.sidecar();
        self.details = false;
        self.reset_preview();
    }

    fn poll(&mut self, ctx: &egui::Context, files: &[ChatFile], root: Option<&Path>) {
        if self.display.is_some() || self.current().is_none() {
            return;
        }
        let path = self.showing().unwrap().to_owned();
        let input = self.input;
        let Some(result) = self.scan.poll(ctx, || {
            let entry = input.and_then(|b| chat_entry(files, b, &path));
            let disk = if input.is_none() {
                Some(path.clone())
            } else {
                entry.and_then(|f| f.disk.clone())
            };
            let snapshot = entry.map(|f| f.text.chars().take(MAX_TEXT + 1).collect::<String>());
            let root = root.map(Path::to_owned);
            move || read(&path, disk.as_deref(), snapshot.as_deref(), root.as_deref())
        }) else {
            return;
        };
        self.display = Some(match result {
            Ok(Content::Pixels(p)) => {
                Preview::Picture(ctx.load_texture("file-review", p, egui::TextureOptions::LINEAR))
            }
            Ok(Content::Model(mesh)) => Preview::Model(Box::new(model::View::new(mesh))),
            Ok(Content::Log(first, last)) => Preview::Log(first, last),
            Ok(Content::Binary(info)) => Preview::Binary(info),
            Ok(Content::Text(t)) => Preview::Text(t),
            Err(e) => Preview::Error(e),
        });
    }

    fn panel(
        &mut self,
        ui: &mut egui::Ui,
        files: &[ChatFile],
        root: Option<&Path>,
        dirty: bool,
        prefs: &crate::state::Preferences,
    ) -> Option<Pick> {
        let mut picked = None;
        self.current()?;
        let (at, count) = self.position();
        use crate::desktop::Hotkey;
        let mut back = false;
        let mut forward = false;
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let btn = |ui: &mut egui::Ui, enabled: bool, label: &str, hint: &str| {
                ui.add_enabled(
                    enabled,
                    egui::Button::new(label).min_size(egui::vec2(32., 30.)),
                )
                .on_hover_text(hint)
                .clicked()
            };
            back |= btn(
                ui,
                at > 0 || self.loop_files && count > 1,
                "←",
                &Hotkey::Previous.hint(prefs, "Previous file"),
            );
            ui.label(format!("{} / {}", at + 1, count));
            forward |= btn(
                ui,
                at + 1 < count || self.loop_files && count > 1,
                "→",
                &Hotkey::Next.hint(prefs, "Next file"),
            );
            if btn(
                ui,
                true,
                if self.expanded { "Split" } else { "Focus" },
                "Toggle the file list",
            ) {
                self.expanded = !self.expanded;
                self.reveal = true;
            }
            close = btn(ui, true, "List", "Close preview and keep this folder open");
            if !self.expanded {
                ui.menu_button("Layout", |ui| {
                    ui.selectable_value(&mut self.layout.beside, None, "Automatic");
                    ui.selectable_value(&mut self.layout.beside, Some(false), "Stacked");
                    ui.selectable_value(&mut self.layout.beside, Some(true), "Side by side")
                        .on_hover_text("Expand to at least 570 px");
                    if ui.button("Reset split").clicked() {
                        self.layout = Layout::default();
                        ui.close_menu();
                    }
                });
            }
        });
        if close {
            self.close();
            ui.ctx().request_repaint();
            return None;
        }
        if back {
            self.step(false);
        }
        if forward {
            self.step(true);
        }
        if back || forward {
            ui.ctx().request_repaint();
        }
        ui.horizontal_wrapped(|ui| {
            let mut choice = self.cycle.clone();
            egui::ComboBox::from_id_salt("review-types")
                .width(110.)
                .selected_text(self.cycle.label())
                .show_ui(ui, |ui| {
                    for (group, n) in &self.types {
                        ui.selectable_value(
                            &mut choice,
                            group.clone(),
                            format!("{}  ({n})", group.label()),
                        );
                    }
                });
            if choice != self.cycle {
                self.loop_files =
                    matches!(choice, Cycle::Type(_) | Cycle::Presented | Cycle::Models);
                self.filter(choice);
                ui.ctx().request_repaint();
            }
            ui.checkbox(&mut self.recursive, "Subfolders")
                .on_hover_text(
                    "Include all matching files under the selected root, even in collapsed folders",
                );
            if count > 1 {
                ui.checkbox(&mut self.loop_files, "Loop")
                    .on_hover_text("Continue from the other end");
            }
        });
        let path = self.current().unwrap().to_owned();
        let image = image_artifact(&path.to_string_lossy());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if matches!(self.display, Some(Preview::Log(..))) {
                ui.selectable_value(&mut self.log_start, true, "Start");
                ui.selectable_value(&mut self.log_start, false, "End");
            }
            if image
                && self.companion.is_some()
                && ui
                    .selectable_label(self.details, if self.details { "Image" } else { "JSON" })
                    .on_hover_text("Switch between the image and its matching JSON")
                    .clicked()
            {
                self.details = !self.details;
                self.reset_preview();
            }
            if (!image || self.details)
                && (!matches!(self.display, Some(Preview::Model(_) | Preview::Binary(_)))
                    || crate::documents::readable(&path.to_string_lossy()))
                && !crate::model_preview::is_model(&path)
                && ui
                    .add_enabled(!dirty, egui::Button::new("Open"))
                    .on_hover_text("Open in the full viewer")
                    .on_disabled_hover_text("Save or cancel your edits first")
                    .clicked()
            {
                let file = self.showing().unwrap();
                picked = match self.input {
                    None => Some(Pick::Path(file.to_owned())),
                    Some(input) => chat_entry(files, input, file).map(|f| Pick::ChatFile {
                        input,
                        name: f.name.clone(),
                        disk: f.disk.clone(),
                        text: f.text.clone(),
                    }),
                };
            }
        });
        let shown = self.showing().unwrap().to_owned();
        let display = if self.recursive {
            shown
                .strip_prefix(root.unwrap_or(Path::new("")))
                .unwrap_or(&shown)
                .to_string_lossy()
        } else {
            shown.file_name().unwrap_or_default().to_string_lossy()
        };
        ui.add(egui::Label::new(egui::RichText::new(display).strong()).truncate())
            .on_hover_text(shown.display().to_string());
        if let Some(hint) = crate::model_preview::source_hint(&extension(&shown)) {
            ui.weak(hint);
            if let Some(pos) = self.companion
                && ui
                    .small_button(format!(
                        "View matching {}",
                        extension(&self.items[pos]).to_uppercase()
                    ))
                    .on_hover_text(self.items[pos].display().to_string())
                    .clicked()
            {
                self.pos = pos;
                self.filter(Cycle::Models);
                self.loop_files = true;
                self.companion = None;
                self.reset_preview();
                ui.ctx().request_repaint();
                return picked;
            }
        }
        self.poll(ui.ctx(), files, root);
        match &mut self.display {
            None => {
                ui.spinner();
            }
            Some(Preview::Error(e)) => {
                ui.weak(e.as_str());
            }
            Some(Preview::Model(view)) => view.show(ui),
            Some(Preview::Binary(info)) => formats::text_preview(ui, &shown, info, false),
            Some(Preview::Log(start, end)) => formats::text_preview(
                ui,
                &shown,
                if self.log_start { start } else { end },
                !self.log_start,
            ),
            Some(Preview::Text(text)) => formats::text_preview(ui, &shown, text, false),
            Some(Preview::Picture(p)) => {
                let rect = ui.available_rect_before_wrap();
                let size = p.size_vec2();
                let scale = (rect.width() / size.x)
                    .min(rect.height() / size.y)
                    .clamp(0., 2.);
                let target = egui::Rect::from_center_size(rect.center(), size * scale);
                let response = ui.put(
                    target,
                    egui::Image::new((p.id(), size * scale)).sense(egui::Sense::click()),
                );
                if response.double_clicked() {
                    self.expanded = !self.expanded;
                    self.reveal = true;
                }
            }
        }
        picked
    }
}

/// Give both views independent clipping and stable scroll IDs across layout changes.
#[derive(Default)]
struct Layout {
    beside: Option<bool>,
    horizontal: Option<f32>,
    vertical: Option<f32>,
}

#[cfg(test)]
fn regions(
    bounds: egui::Rect,
    active: bool,
    expanded: bool,
) -> (Option<egui::Rect>, Option<egui::Rect>) {
    split_regions(bounds, active, expanded, &Layout::default())
}
fn split_regions(
    bounds: egui::Rect,
    active: bool,
    expanded: bool,
    layout: &Layout,
) -> (Option<egui::Rect>, Option<egui::Rect>) {
    if !active {
        return (Some(bounds), None);
    }
    if expanded {
        return (None, Some(bounds));
    }
    let mut list = bounds;
    let mut view = bounds;
    if bounds.width() >= 570. && layout.beside.unwrap_or(bounds.width() >= 630.) {
        let size = layout.horizontal.map_or_else(
            || (bounds.width() * 0.4).clamp(265., 410.),
            |f| bounds.width() * f,
        );
        list.max.x = list.min.x + size.clamp(250., bounds.width() - 290.);
        view.min.x = list.max.x + 10.;
    } else if bounds.height() >= 360. {
        let size = layout.vertical.map_or_else(
            || (bounds.height() * 0.37).clamp(136., 320.),
            |f| bounds.height() * f,
        );
        list.max.y = list.min.y + size.clamp(110., bounds.height() - 210.);
        view.min.y = list.max.y + 10.;
    } else {
        return (None, Some(bounds));
    }
    (Some(list), Some(view))
}

fn child(ui: &mut egui::Ui, rect: egui::Rect, id: &str) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child
}

impl ReaderPane {
    pub(in crate::desktop) fn review_output(
        &mut self,
        name: String,
        disk: Option<PathBuf>,
        text: String,
        models: Vec<String>,
    ) {
        self.open = true;
        self.history = None;
        self.tab = Tab::Files;
        self.reviews.folder = None;
        let path = PathBuf::from(&name);
        self.reviews.direct = Some(ChatFile {
            name,
            input: false,
            disk,
            size: text.len(),
            text,
            changed: false,
        });
        let files = std::mem::take(&mut self.chat_files);
        self.replace_chat_files(files);
        let deck = &mut self.reviews.files;
        if !models.is_empty() {
            deck.recursive = true;
        }
        deck.select(
            chat_paths(&self.chat_files, false, &path, deck.recursive, None),
            &path,
            Some(false),
        );
        if !models.is_empty() {
            deck.presented = models.into_iter().map(PathBuf::from).collect();
            deck.cycle = Cycle::Presented;
            deck.loop_files = true;
            let paths = std::mem::take(&mut deck.items);
            deck.install(paths, deck.pos);
        }
        deck.reveal = true;
    }
    pub(in crate::desktop) fn replace_chat_files(&mut self, mut files: Vec<ChatFile>) {
        if let Some(f) = &self.reviews.direct {
            if let Some(row) = files
                .iter_mut()
                .find(|row| !row.input && row.name == f.name)
            {
                if row.disk.is_none() {
                    row.disk = f.disk.clone();
                }
                if row.text.is_empty() {
                    row.text = f.text.clone();
                }
            } else {
                files.push(ChatFile {
                    name: f.name.clone(),
                    input: false,
                    disk: f.disk.clone(),
                    text: f.text.clone(),
                    size: f.size,
                    changed: false,
                });
            }
        }
        self.chat_files = files;
        let deck = &mut self.reviews.files;
        if let (Some(input), Some(path)) = (deck.input, deck.current().map(Path::to_owned)) {
            let paths = chat_paths(
                &self.chat_files,
                input,
                &path,
                deck.recursive,
                self.reviews.folder.as_deref(),
            );
            if paths != deck.items {
                deck.refresh(paths);
            }
        }
    }
    pub(in crate::desktop) fn reviewing(&self) -> bool {
        self.open
            && self.history.is_none()
            && match self.tab {
                Tab::Library => self.reviews.library.current().is_some(),
                Tab::Files => self.reviews.files.current().is_some(),
                _ => false,
            }
    }
    pub(in crate::desktop) fn step_review(&mut self, forward: bool) {
        if !self.reviewing() {
            return;
        }
        let review = if self.tab == Tab::Library {
            &mut self.reviews.library
        } else {
            &mut self.reviews.files
        };
        review.step(forward);
    }
    pub(in crate::desktop) fn clear_reviews(&mut self) {
        self.reviews = Reviews::default();
    }

    pub(in crate::desktop) fn open_chat_folder(&mut self, folder: &str) {
        self.open = true;
        self.history = None;
        self.tab = Tab::Files;
        self.reviews.folder = Some(folder.to_owned());
        self.reviews.files.close();
    }

    pub(super) fn browse(&mut self, ui: &mut egui::Ui, root: &Path, state: &crate::state::State) {
        let library = self.tab == Tab::Library;
        let (mut folder, mut label) = self
            .library_root
            .clone()
            .unwrap_or_else(|| (root.to_owned(), "Workspace".into()));
        if library {
            ui.horizontal_wrapped(|ui| {
                if self.library.model_count > 0
                    && ui
                        .small_button(format!("3D models · {}", self.library.model_count))
                        .on_hover_text("Review all matching models across subfolders")
                        .clicked()
                {
                    let deck = &mut self.reviews.library;
                    let paths = self.library.review_paths(&folder, true);
                    if let Some(start) =
                        paths.iter().position(|p| crate::model_preview::is_model(p))
                    {
                        deck.recursive = true;
                        deck.cycle = Cycle::Models;
                        deck.loop_files = true;
                        deck.input = None;
                        deck.install(paths, start);
                        deck.reset_preview();
                    }
                }
                #[cfg(windows)]
                if ui
                    .small_button("Choose folder…")
                    .on_hover_text(
                        "Review a folder here without changing the project or model access",
                    )
                    .clicked()
                    && let Some(p) = rfd::FileDialog::new()
                        .set_directory(self.reviews.external.as_ref().unwrap_or(&folder))
                        .pick_folder()
                {
                    self.reviews.external = Some(p);
                    self.reviews.library.close();
                    self.library = Default::default();
                }
                if self.reviews.external.is_some() && ui.small_button("Back to project").clicked() {
                    self.reviews.external = None;
                    self.reviews.library.close();
                    self.library = Default::default();
                }
            });
            if let Some(dir) = &self.reviews.external {
                folder = dir.clone();
                label = dir
                    .file_name()
                    .unwrap_or(dir.as_os_str())
                    .to_string_lossy()
                    .into();
            }
        } else if self.reviews.folder.is_some() {
            ui.horizontal(|ui| {
                if ui.small_button("All files").clicked() {
                    self.reviews.folder = None;
                    self.reviews.files.close();
                }
                if let Some(prefix) = &self.reviews.folder {
                    ui.add(egui::Label::new(prefix).truncate());
                }
            });
        }
        let deck = if library {
            &mut self.reviews.library
        } else {
            &mut self.reviews.files
        };
        if library && deck.current().is_some_and(|p| !p.starts_with(&folder)) {
            deck.close();
        }
        let bounds = ui.available_rect_before_wrap();
        let (list, preview) = split_regions(
            bounds,
            deck.current().is_some(),
            deck.expanded,
            &deck.layout,
        );
        if let Some(rect) = list {
            let ui = &mut child(ui, rect, if library { "library-list" } else { "chat-list" });
            let reveal = std::mem::take(&mut deck.reveal);
            let action = if library {
                let external = self.reviews.external.is_some();
                let clicked =
                    self.library
                        .show(ui, &folder, &label, deck.current(), reveal, || {
                            if external {
                                Default::default()
                            } else {
                                file_versions::recorded::paths(state)
                            }
                        });
                if deck.revision != self.library.revision {
                    deck.revision = self.library.revision;
                    let rescanned = deck.scan_revision != self.library.scan_revision;
                    deck.scan_revision = self.library.scan_revision;
                    if let Some(path) = deck.current().map(Path::to_owned) {
                        deck.refresh(self.library.review_paths(&path, deck.recursive));
                        if rescanned && deck.current().is_some() {
                            deck.reset_preview();
                        }
                        ui.ctx().request_repaint();
                    }
                }
                clicked
            } else {
                let selected = deck.input.zip(deck.current().and_then(Path::to_str));
                crate::desktop::side_tabs::files_tab(
                    ui,
                    &self.chat_files,
                    self.reviews.folder.as_deref(),
                    selected,
                    reveal,
                )
            };
            if let Some(action) = action {
                match action {
                    Pick::Path(path) => {
                        let keep = deck.current().is_some()
                            && deck.cycle == Cycle::Models
                            && crate::model_preview::is_model(&path);
                        deck.select(
                            self.library.review_paths(&path, deck.recursive),
                            &path,
                            None,
                        );
                        if keep {
                            deck.filter(Cycle::Models);
                        }
                    }
                    Pick::ChatFile { input, name, .. } => {
                        let path = Path::new(&name);
                        let items = chat_paths(
                            &self.chat_files,
                            input,
                            path,
                            deck.recursive,
                            self.reviews.folder.as_deref(),
                        );
                        deck.select(items, path, Some(input));
                    }
                    other => self.picked = Some(other),
                }
                ui.ctx().request_repaint();
            }
        }
        if let Some(rect) = preview {
            if list.is_some() {
                let line = if rect.left() > bounds.left() {
                    egui::Rect::from_min_size(
                        rect.min - egui::vec2(5., 0.),
                        egui::vec2(1., rect.height()),
                    )
                } else {
                    egui::Rect::from_min_size(
                        rect.min - egui::vec2(0., 5.),
                        egui::vec2(rect.width(), 1.),
                    )
                };
                let beside = rect.left() > bounds.left();
                let grip = ui
                    .interact(
                        line.expand2(if beside {
                            egui::vec2(4., 0.)
                        } else {
                            egui::vec2(0., 4.)
                        }),
                        ui.id().with(("review-split", library)),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_cursor(if beside {
                        egui::CursorIcon::ResizeHorizontal
                    } else {
                        egui::CursorIcon::ResizeVertical
                    })
                    .on_hover_text("Drag to resize · double-click to reset");
                if grip.double_clicked() {
                    deck.layout.horizontal = None;
                    deck.layout.vertical = None;
                } else if grip.dragged()
                    && let Some(point) = grip.interact_pointer_pos()
                {
                    if beside {
                        deck.layout.horizontal = Some((point.x - bounds.left()) / bounds.width());
                    } else {
                        deck.layout.vertical = Some((point.y - bounds.top()) / bounds.height());
                    }
                }
                ui.painter().rect_filled(
                    line,
                    0,
                    if grip.hovered() || grip.dragged() {
                        crate::widgets::accent()
                    } else {
                        ui.visuals().widgets.noninteractive.bg_stroke.color
                    },
                );
            }
            let mut pane = child(ui, rect, "preview");
            let recursive = deck.recursive;
            if let Some(pick) = deck.panel(
                &mut pane,
                &self.chat_files,
                library.then_some(folder.as_path()),
                self.dirty,
                &state.preferences,
            ) {
                self.picked = Some(pick);
            }
            if recursive != deck.recursive
                && let Some(path) = deck.current().map(Path::to_owned)
            {
                let paths = if library {
                    self.library.review_paths(&path, deck.recursive)
                } else {
                    chat_paths(
                        &self.chat_files,
                        deck.input.unwrap_or(false),
                        &path,
                        deck.recursive,
                        self.reviews.folder.as_deref(),
                    )
                };
                deck.refresh(paths);
                ui.ctx().request_repaint();
            }
        }
        ui.advance_cursor_after_rect(bounds);
    }
}
