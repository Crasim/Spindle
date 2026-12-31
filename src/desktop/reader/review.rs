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
    io::Read,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Reviews {
    library: Review,
    files: Review,
    folder: Option<String>,
    external: Option<PathBuf>,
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

#[derive(Default)]
struct Review {
    items: Vec<PathBuf>,
    pos: usize,
    pictures: Vec<usize>,
    companion: Option<usize>,
    input: Option<bool>,
    revision: u64,
    images: bool,
    expanded: bool,
    reveal: bool,
    scan: Scan<Result<Content, String>>,
    display: Option<Preview>,
    details: bool,
}

enum Content {
    Pixels(egui::ColorImage),
    Text(String),
}
enum Preview {
    Picture(egui::TextureHandle),
    Text(String),
    Error(String),
}
const MAX_TEXT: usize = 64 * 1024;

fn short_text(raw: &[u8], json: bool) -> Result<Content, String> {
    let mut bytes = &raw[..raw.len().min(MAX_TEXT)];
    if bytes.contains(&0) {
        return Err("No text preview for this file.".into());
    }
    if raw.len() > MAX_TEXT
        && let Err(e) = std::str::from_utf8(bytes)
        && e.error_len().is_none()
    {
        bytes = &bytes[..e.valid_up_to()];
    }
    let mut text = std::str::from_utf8(bytes)
        .map_err(|_| "No text preview for this file.")?
        .to_owned();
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
            let mut buf = Vec::new();
            fs::File::open(file)
                .and_then(|f| f.take((MAX_TEXT + 1) as u64).read_to_end(&mut buf))
                .map_err(|e| e.to_string())?;
            return short_text(&buf, json);
        }
    }
    if let Some(text) = snapshot.filter(|s| !s.is_empty()) {
        return short_text(text.as_bytes(), json);
    }
    Err("File unavailable. Refresh the folder or choose another file.".into())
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
        self.pictures = items
            .iter()
            .enumerate()
            .filter(|(_, p)| image_artifact(&p.to_string_lossy()))
            .map(|(i, _)| i)
            .collect();
        self.items = items;
        self.pos = pos;
        self.input = input;
        self.images = image_artifact(&path.to_string_lossy());
        self.companion = self.sidecar();
        self.details = false;
        self.reset_preview();
        // The clicked row is already visible. Preserve the user's scroll position.
        self.reveal = false;
    }

    fn close(&mut self) {
        self.items.clear();
        self.pictures.clear();
        self.companion = None;
        self.expanded = false;
        self.reset_preview();
        self.reveal = false;
    }

    fn sidecar(&self) -> Option<usize> {
        let path = self.current()?;
        if !image_artifact(&path.to_string_lossy()) {
            return None;
        }
        self.items.iter().position(|p| {
            p.file_stem() == path.file_stem()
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
        if self.images {
            (
                self.pictures.binary_search(&self.pos).unwrap_or(0),
                self.pictures.len(),
            )
        } else {
            (self.pos, self.items.len())
        }
    }

    fn go(&mut self, index: usize) {
        self.pos = if self.images {
            self.pictures[index]
        } else {
            index
        };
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
            back |= btn(ui, at > 0, "←", &Hotkey::Previous.hint(prefs,"Previous file"));
            ui.label(format!("{} / {}", at + 1, count));
            forward |= btn(ui, at + 1 < count, "→", &Hotkey::Next.hint(prefs,"Next file"));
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
        });
        if close {
            self.close();
            ui.ctx().request_repaint();
            return None;
        }
        if back && at > 0 {
            self.go(at - 1);
        }
        if forward && at + 1 < count {
            self.go(at + 1);
        }
        if back || forward {
            ui.ctx().request_repaint();
        }
        let path = self.current().unwrap().to_owned();
        let image = image_artifact(&path.to_string_lossy());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if image && self.items.len() > 1 {
                ui.checkbox(&mut self.images, "Images only")
                    .on_hover_text("Skip other files when stepping through this folder");
            }
            if self.companion.is_some()
                && ui
                    .selectable_label(self.details, if self.details { "Image" } else { "JSON" })
                    .on_hover_text("Switch between the image and its matching JSON")
                    .clicked()
            {
                self.details = !self.details;
                self.reset_preview();
            }
            if (!image || self.details)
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
        let shown = self.showing().unwrap();
        ui.add(
            egui::Label::new(
                egui::RichText::new(shown.file_name().unwrap_or_default().to_string_lossy())
                    .strong(),
            )
            .truncate(),
        )
        .on_hover_text(shown.display().to_string());
        self.poll(ui.ctx(), files, root);
        match &self.display {
            None => {
                ui.spinner();
            }
            Some(Preview::Error(e)) => {
                ui.weak(e);
            }
            Some(Preview::Text(text)) => {
                egui::ScrollArea::both()
                    .id_salt(("review-text", self.showing()))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(text.as_str()).monospace())
                                .selectable(true)
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
            }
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
fn regions(
    bounds: egui::Rect,
    active: bool,
    expanded: bool,
) -> (Option<egui::Rect>, Option<egui::Rect>) {
    if !active {
        return (Some(bounds), None);
    }
    if expanded {
        return (None, Some(bounds));
    }
    let mut list = bounds;
    let mut view = bounds;
    if bounds.width() >= 630. {
        list.max.x = list.min.x + (bounds.width() * 0.4).clamp(265., 410.);
        view.min.x = list.max.x + 10.;
    } else if bounds.height() >= 360. {
        list.max.y = list.min.y + (bounds.height() * 0.37).clamp(136., 320.);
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
    pub(in crate::desktop) fn reviewing(&self) -> bool {
        self.open && self.history.is_none() && match self.tab {
            Tab::Library => self.reviews.library.current().is_some(),
            Tab::Files => self.reviews.files.current().is_some(),
            _ => false,
        }
    }
    pub(in crate::desktop) fn step_review(&mut self, forward: bool) {
        if !self.reviewing() { return; }
        let review=if self.tab==Tab::Library { &mut self.reviews.library } else { &mut self.reviews.files };
        let (pos,total)=review.position();
        if forward && pos+1<total { review.go(pos+1); }
        if !forward && pos>0 { review.go(pos-1); }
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
            #[cfg(windows)]
            ui.horizontal_wrapped(|ui| {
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
        let (list, preview) = regions(bounds, deck.current().is_some(), deck.expanded);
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
                    if let Some(path) = deck.current().map(Path::to_owned) {
                        let images = deck.images;
                        deck.select(self.library.siblings(&path), &path, None);
                        deck.images = images;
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
                    Pick::Path(path) => deck.select(self.library.siblings(&path), &path, None),
                    Pick::ChatFile { input, name, .. } => {
                        let path = Path::new(&name);
                        let items = self
                            .chat_files
                            .iter()
                            .filter(|f| {
                                f.input == input && Path::new(&f.name).parent() == path.parent()
                            })
                            .map(|f| PathBuf::from(&f.name))
                            .collect();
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
                ui.painter().rect_filled(
                    line,
                    0,
                    ui.visuals().widgets.noninteractive.bg_stroke.color,
                );
            }
            let mut pane = child(ui, rect, "preview");
            if let Some(pick) = deck.panel(
                &mut pane,
                &self.chat_files,
                library.then_some(folder.as_path()),
                self.dirty,
                &state.preferences,
            ) {
                self.picked = Some(pick);
            }
        }
        ui.advance_cursor_after_rect(bounds);
    }
}
