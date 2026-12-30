//! The right panel's other tabs: this chat's files, the project library, and a browser.
//!
//! Tabs hand back what the user picked as a [`Pick`]. The desktop opens HTML in the
//! Browser and other documents in the Viewer.

use super::*;

mod library;
pub(super) use library::Library;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Viewer,
    Files,
    Library,
    Browser,
    Plan,
    Context,
    Helpers,
}

impl Tab {
    /// The icon in the side panel's tab row (the name is its tooltip and accessible label).
    pub fn icon(self) -> crate::widgets::Icon {
        use crate::widgets::Icon;
        match self {
            Tab::Viewer => Icon::Document,
            Tab::Files => Icon::Attach,
            Tab::Library => Icon::Folder,
            Tab::Browser => Icon::Globe,
            Tab::Plan => Icon::Plan,
            Tab::Context => Icon::Chip,
            Tab::Helpers => Icon::Branch,
        }
    }

    pub const ALL: [(Tab, &'static str, &'static str); 7] = [
        (Tab::Viewer, "Viewer", "Documents and source"),
        (
            Tab::Files,
            "Files",
            "Files attached to and made in this chat",
        ),
        (
            Tab::Library,
            "Library",
            "Every file in this chat's project or workspace",
        ),
        (Tab::Browser, "Browser", "Browse the web and preview HTML"),
        (Tab::Plan, "Summary", "Plan, helpers, models, tools and file changes"),
        (Tab::Helpers, "Subagents", "Open a helper conversation"),
        (Tab::Context, "Context", "Inspect the latest model request for this chat"),
    ];
}

/// A file attached to or made in the current chat.
pub(super) struct ChatFile {
    pub name: String,
    /// Attached by the user (rather than made by a model or tool).
    pub input: bool,
    pub disk: Option<PathBuf>,
    pub text: String,
    pub size: usize,
    pub changed: bool,
}

/// What the user picked in a tab.
pub(super) enum Pick {
    Helper(String),
    ReplyToHelper { owner: u64, run: String },
    HelperGlyph { id: String, badge: crate::state::HelperBadge },
    PlanSteps(Vec<crate::plan::Step>),
    RevisePlan { change: String, replace_goal: bool },
    DisconnectBrowser(u64),
    #[cfg(windows)]
    ShareBrowserPage { id: u64, snapshot: String },
    #[cfg(windows)]
    PanelResult { id: u64, snapshot: Option<serde_json::Value>, error: String },
    /// Open a chat file: from disk if it's there, or else its snapshot.
    ChatFile {
        input: bool,
        name: String,
        disk: Option<PathBuf>,
        text: String,
    },
    /// Open a file from the library.
    Path(PathBuf),
    History(PathBuf),
    /// Show a file's folder.
    Reveal(PathBuf),
}

pub(super) fn files_tab(
    ui: &mut egui::Ui, files: &[ChatFile], folder: Option<&str>,
    selected: Option<(bool, &str)>, reveal: bool,
) -> Option<Pick> {
    let mut pick = None;
    if files.is_empty() {
        ui.add_space(12.);
        ui.label(Text::new("No files in this chat yet").strong());
        ui.weak("Files you attach and files the model makes show up here.");
        return None;
    }
    egui::ScrollArea::vertical()
        .id_salt(("chat-files", folder))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (input, heading) in [(true, "Inputs"), (false, "Outputs")] {
                let group: Vec<&ChatFile> = files.iter().filter(|f| f.input == input
                    && folder.is_none_or(|prefix| !input && f.name.replace('\\', "/").starts_with(prefix))).collect();
                if group.is_empty() {
                    continue;
                }
                ui.add_space(6.);
                ui.label(
                    Text::new(format!("{heading} · {}", group.len()))
                        .strong()
                        .color(muted()),
                );
                for f in group {
                    ui.push_id(("chat-file", input, &f.name), |ui| {
                        let filename = f.name.rsplit(['/', '\\']).next().unwrap_or(&f.name);
                        let file = FileRow { name: filename, path_label: &f.name, size: f.size as u64, disk: f.disk.as_deref(), changed: f.changed };
                        let active = selected == Some((input, f.name.as_str()));
                        if active && reveal {
                            ui.scroll_to_cursor(Some(egui::Align::Center));
                        }
                        if let Some(p) = file.show(ui, FILE_ROW_HEIGHT, active, |_| false) {
                            pick = Some(match p {
                                RowAction::Open => Pick::ChatFile {
                                    input,
                                    name: f.name.clone(),
                                    disk: f.disk.clone(),
                                    text: f.text.clone(),
                                },
                                RowAction::Reveal(p) => Pick::Reveal(p),
                                RowAction::History(p) => Pick::History(p),
                            });
                        }
                    });
                }
            }
        });
    pick
}

enum RowAction {
    Open,
    Reveal(PathBuf),
    History(PathBuf),
}

const FILE_ROW_HEIGHT: f32 = 30.;

struct FileRow<'a> {
    name: &'a str,
    path_label: &'a str,
    size: u64,
    disk: Option<&'a std::path::Path>,
    changed: bool,
}

impl FileRow<'_> {
    fn show(
        self,
        ui: &mut egui::Ui,
        row_height: f32,
        selected: bool,
        leading: impl FnOnce(&mut egui::Ui) -> bool,
    ) -> Option<RowAction> {
        let background = ui.painter().add(egui::Shape::Noop);
        let mut action = None;
        let row = ui
            .horizontal(|ui| {
                if leading(ui) {
                    action = Some(RowAction::Open);
                }
                let gap = ui.spacing().item_spacing.x;
                let button_size = egui::vec2(row_height + 2., row_height);
                let controls = if self.disk.is_some() {
                    2. * (button_size.x + gap)
                } else {
                    0.
                };
                let width = ui.available_width();
                let size = (self.size > 0)
                    .then(|| {
                        egui::WidgetText::from(Text::new(size_text(self.size)).weak()).into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Body,
                        )
                    })
                    .filter(|size| width - controls - gap - size.size().x >= 40.);
                let metadata = size.as_ref().map_or(0., |size| size.size().x + gap);
                let name_width = (width - controls - metadata).max(0.);
                let (slot, open) =
                    ui.allocate_exact_size(egui::vec2(name_width, row_height), egui::Sense::click());
                self.paint_name(ui, slot);
                open.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), self.name)
                });
                let open = open
                    .on_hover_ui(|ui| {
                        ui.add(egui::Label::new(self.path_label).wrap());
                        if self.changed {
                            ui.weak("Recorded changes available");
                        }
                    })
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if open.clicked() {
                    action = Some(RowAction::Open);
                }
                if let Some(size) = size {
                    ui.label(size);
                }
                if let Some(path) = self.disk {
                    if crate::widgets::small_control_sized(
                        ui,
                        Icon::Clock,
                        "Compare and restore file versions",
                        false,
                        button_size,
                    )
                    .clicked()
                    {
                        action = Some(RowAction::History(path.to_owned()));
                    }
                    if crate::widgets::small_control_sized(
                        ui,
                        Icon::Folder,
                        "Open containing folder",
                        false,
                        button_size,
                    )
                    .clicked()
                    {
                        action = Some(RowAction::Reveal(path.to_owned()));
                    }
                }
                open
            });
        let bounds = row.response.rect;
        // A full-path tooltip can temporarily cover its own row in a small window.
        let under_own_tooltip = || {
            ui.input(|i| i.pointer.hover_pos().is_some_and(|p| ui.clip_rect().intersect(bounds).contains(p)))
                && row.inner.is_tooltip_open()
        };
        if selected || row.inner.has_focus() || row.response.contains_pointer() || under_own_tooltip() {
            ui.painter().set(
                background,
                egui::Shape::rect_filled(bounds, 6, if selected { accent().gamma_multiply(0.22) } else { crate::widgets::raised() }),
            );
        }
        action
    }

    fn paint_name(&self, ui: &egui::Ui, slot: egui::Rect) {
        let color = if self.changed {
            crate::widgets::diff_added()
        } else {
            ui.visuals().text_color()
        };
        let layout = |text: &str, width| {
            egui::WidgetText::from(Text::new(text).size(13.).color(color)).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                width,
                egui::TextStyle::Body,
            )
        };
        let painter = ui.painter_at(slot);
        let draw = |x, text: std::sync::Arc<egui::Galley>| {
            painter.galley(egui::pos2(x, slot.center().y - text.size().y / 2.), text, color);
        };
        let full = layout(self.name, slot.width());
        if full.elided
            && let Some((stem, extension)) = self.name.rsplit_once('.')
            && !stem.is_empty()
            && !extension.is_empty()
        {
            let suffix = layout(&self.name[stem.len()..], slot.width());
            let remaining = slot.width() - suffix.size().x;
            // At very narrow widths, give the available space to the start of the filename.
            if !suffix.elided && remaining > 0. {
                let prefix = layout(stem, remaining);
                if prefix.rows.first().is_some_and(|row| row.glyphs.len() >= 2) && prefix.size().x <= remaining {
                    let x = slot.left() + prefix.size().x;
                    draw(slot.left(), prefix);
                    draw(x, suffix);
                    return;
                }
            }
        }
        draw(slot.left(), full);
    }
}

fn size_text(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.0} KB", n as f64 / 1024.),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.),
    }
}

pub(super) struct BrowserPane {
    tabs: Vec<BrowserTab>,
    selected: usize,
}

impl Default for BrowserPane {
    fn default() -> Self {
        Self { tabs: vec![BrowserTab::default()], selected: 0 }
    }
}

#[derive(PartialEq)]
enum BrowserSource {
    Public { chat: u64, address: String },
    Linked { chat: u64 },
    Local { name: String, disk: Option<PathBuf> },
}

#[derive(Default)]
struct BrowserTab {
    #[cfg(not(windows))]
    navigating: Option<std::sync::mpsc::Receiver<anyhow::Result<String>>>,
    source: Option<BrowserSource>,
    address: String,
    error: String,
    model_page: Option<(String, String)>,
    activity: Option<crate::execution::BrowserActivity>,
    local: Option<html_preview::HtmlPreview>,
    #[cfg(windows)]
    web: Option<wry::WebView>,
    #[cfg(windows)]
    profile: Option<tempfile::TempDir>,
    #[cfg(windows)]
    network: Option<std::sync::Arc<crate::public_web::PanelProxy>>,
    #[cfg(windows)]
    visible: bool,
    #[cfg(windows)]
    bounds: Option<wry::Rect>,
    #[cfg(windows)]
    current: std::sync::Arc<std::sync::Mutex<String>>,
    #[cfg(windows)]
    pending_read: Option<PendingRead>,
}

#[cfg(windows)]
struct PendingRead {
    id: u64,
    proxy: Option<u16>,
    address: String,
    started: std::time::Instant,
    result: Option<std::sync::mpsc::Receiver<String>>,
    loaded: std::sync::Arc<std::sync::atomic::AtomicBool>,
    marked: Option<std::time::Instant>,
}

/// Turn what the user typed into a URL: add https:// to a bare host, and search for anything
/// that isn't one.
pub(super) fn to_url(typed: &str) -> String {
    let t = typed.trim();
    if t.contains("://") || t.starts_with("about:") {
        return t.to_owned();
    }
    let host = t.split('/').next().unwrap_or("");
    let looks_like_host = !t.contains(' ')
        && (host.contains('.') || host.starts_with("localhost") || host.contains(':'));
    if looks_like_host {
        let name = host.split(':').next().unwrap_or(host);
        let local = name == "localhost"
            || name.ends_with(".local")
            || name.ends_with(".lan")
            || name
                .parse::<std::net::Ipv4Addr>()
                .is_ok_and(|ip| ip.is_private() || ip.is_loopback());
        format!("{}://{t}", if local { "http" } else { "https" })
    } else {
        let mut q = String::new();
        for b in t.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    q.push(b as char)
                }
                b' ' => q.push('+'),
                _ => q.push_str(&format!("%{b:02X}")),
            }
        }
        format!("https://duckduckgo.com/?q={q}")
    }
}

impl BrowserPane {
    fn new_tab_for(&mut self, source: BrowserSource) -> usize {
        if let Some(index) = self.tabs.iter().position(|tab| tab.source.is_none() && tab.address.is_empty()) {
            self.tabs[index].source = Some(source);
            index
        } else {
            self.tabs.push(BrowserTab { source: Some(source), ..Default::default() });
            self.tabs.len() - 1
        }
    }

    pub fn open_html(&mut self, name: String, text: String, disk: Option<PathBuf>) {
        let source = BrowserSource::Local { name: name.clone(), disk: disk.clone() };
        let index = self.tabs.iter().position(|tab| tab.source.as_ref() == Some(&source))
            .unwrap_or_else(|| self.new_tab_for(source));
        self.select(index);
        let tab = &mut self.tabs[index];
        tab.address.clone_from(&name);
        tab.local.get_or_insert_with(Default::default).load_with_path(name, text, disk);
    }

    pub fn local_path(&self) -> Option<&Path> {
        match self.tabs[self.selected].source.as_ref()? {
            BrowserSource::Local { disk, .. } => disk.as_deref(),
            _ => None,
        }
    }

    pub fn showing_html(&self) -> bool {
        self.tabs[self.selected].local.is_some()
    }

    pub fn close_html_tabs(&mut self) {
        for index in (0..self.tabs.len()).rev() {
            if self.tabs[index].local.is_some() {
                self.close(index);
            }
        }
    }

    pub fn focus_chat(&self) {
        let tab = &self.tabs[self.selected];
        if let Some(page) = &tab.local {
            page.focus_chat();
        }
        #[cfg(windows)]
        if let Some(web) = &tab.web {
            let _ = web.focus_parent();
        }
    }

    /// Opening and linking may select a tab. Finishing a background load only updates it.
    pub fn present(&mut self, page: crate::execution::BrowserPanel, foreground: bool) -> bool {
        use crate::execution::BrowserActivity;
        let starting = matches!(page.activity, BrowserActivity::Opening | BrowserActivity::Linked);
        #[cfg(windows)]
        let starting = starting || matches!(page.activity, BrowserActivity::Reading { .. });
        let source = if matches!(page.activity, BrowserActivity::Linked) {
            BrowserSource::Linked { chat: page.chat }
        } else {
            BrowserSource::Public { chat: page.chat, address: page.address.clone() }
        };
        let index = match self.tabs.iter().position(|tab| tab.source.as_ref() == Some(&source)) {
            Some(index) => index,
            None if starting => self.new_tab_for(source),
            None => return false,
        };
        self.tabs[index].present(page);
        if foreground && starting {
            self.select(index);
        }
        foreground && starting
    }

    pub fn disconnected(&mut self, chat: u64) {
        for tab in &mut self.tabs {
            if tab.source == Some(BrowserSource::Linked { chat }) {
                tab.activity = Some(crate::execution::BrowserActivity::Unavailable("Browser Link disconnected.".into()));
            }
        }
    }

    #[cfg(windows)]
    pub fn reveal_public(&mut self, chat: u64, address: String) {
        use crate::execution::{BrowserActivity, BrowserPanel};
        let source = BrowserSource::Public { chat, address: address.clone() };
        if let Some(index) = self.tabs.iter().position(|tab| tab.source.as_ref() == Some(&source)) {
            self.select(index);
        } else {
            self.present(BrowserPanel { chat, address: address.clone(), activity: BrowserActivity::Opening }, true);
            self.present(BrowserPanel { chat, address,
                activity: BrowserActivity::Unavailable("The isolated browser could not read this page.".into()) }, true);
        }
    }

    pub fn hide(&mut self) {
        self.tabs[self.selected].hide();
    }

    fn select(&mut self, index: usize) {
        if index != self.selected {
            self.hide();
            self.selected = index;
        }
    }

    fn close(&mut self, index: usize) {
        self.tabs[index].hide();
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.tabs.push(BrowserTab::default());
        }
        self.selected = (self.selected - usize::from(index < self.selected)).min(self.tabs.len() - 1);
    }

    fn select_for_chat(&mut self, chat: u64) {
        if !self.tabs[self.selected].visible_in(chat) {
            let index = self.tabs.iter().position(|tab| tab.owner() == Some(chat))
                .or_else(|| self.tabs.iter().position(|tab| tab.visible_in(chat)))
                .unwrap_or_else(|| {
                    self.tabs.push(BrowserTab::default());
                    self.tabs.len() - 1
                });
            self.select(index);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame,
        chat: u64, fallbacks: &[(u64, String)], ready: bool, prefs: &crate::state::Preferences) -> Option<Pick> {
        self.select_for_chat(chat);
        let mut select = None;
        let mut close = None;
        // One compact row: each tab is a chip holding its title and its ×, then + for a new tab.
        let new_tab = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let room = (ui.available_width() - 30.).max(60.);
            egui::ScrollArea::horizontal()
                .id_salt("browser-tabs")
                .max_width(room)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (index, tab) in self.tabs.iter().enumerate() {
                            if !tab.visible_in(chat) { continue; }
                            let (title, chip_close) = tab_chip(ui, index == self.selected, &tab.label(), &tab.address);
                            if title { select = Some(index); }
                            if chip_close { close = Some(index); }
                        }
                    });
                });
            crate::widgets::control(ui, crate::widgets::Icon::New, "", egui::vec2(26., 26.), false)
                .on_hover_text("New browser tab")
                .clicked()
        }).inner;
        if let Some(index) = close {
            #[cfg(windows)]
            let pending = self.tabs[index].pending_read.take().filter(|r| r.proxy.is_some());
            self.close(index);
            self.select_for_chat(chat);
            #[cfg(windows)]
            if let Some(read) = pending {
                return Some(Pick::PanelResult { id: read.id, snapshot: None, error: "You closed the browser tab.".into() });
            }
        } else if new_tab {
            self.tabs.push(BrowserTab::default());
            self.select(self.tabs.len() - 1);
        } else if let Some(index) = select {
            self.select(index);
        }
        ui.add_space(4.);
        let tab = &mut self.tabs[self.selected];
        let retry = if let Some(BrowserSource::Public { chat: owner, address }) = &tab.source
            && *owner == chat {
            fallbacks.iter().find(|(_, url)| url == address)
        } else { None };
        ui.push_id(self.selected, |ui| tab.show(ui, frame, retry, ready, prefs)).inner
    }
}

/// A browser tab's chip: its title and its close button in one rounded frame.
/// Returns (title clicked, × clicked).
fn tab_chip(ui: &mut egui::Ui, selected: bool, label: &str, address: &str) -> (bool, bool) {
    let shown: String = label.chars().take(28).collect();
    let shown = if shown.chars().count() < label.chars().count() { format!("{shown}…") } else { shown };
    let mut title = false;
    let mut close = false;
    egui::Frame::new()
        .fill(if selected { crate::widgets::highlight() } else { crate::widgets::raised() })
        .corner_radius(7)
        .inner_margin(egui::Margin { left: 8, right: 2, top: 1, bottom: 1 })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            ui.horizontal(|ui| {
                let text = egui::RichText::new(shown).size(12.5);
                let text = if selected { text.color(crate::widgets::ink()) } else { text.color(crate::widgets::muted()) };
                title = ui.add(egui::Label::new(text).selectable(false).sense(egui::Sense::click()))
                    .on_hover_text(if address.is_empty() { label } else { address })
                    .clicked();
                close = ui.add(egui::Button::new(egui::RichText::new("×").size(14.)).frame(false).min_size(egui::vec2(18., 20.)))
                    .on_hover_text("Close tab")
                    .clicked();
            });
        });
    (title, close)
}

/// A compact icon button in the browser's address row.
fn nav_button(ui: &mut egui::Ui, icon: crate::widgets::Icon, label: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let response = crate::widgets::control(ui, icon, "", egui::vec2(26., 26.), false);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
        response.on_hover_text(label)
    })
    .inner
    .clicked()
}

impl BrowserTab {
    fn owner(&self) -> Option<u64> {
        match &self.source {
            Some(BrowserSource::Public { chat, .. } | BrowserSource::Linked { chat }) => Some(*chat),
            _ => None,
        }
    }

    fn visible_in(&self, chat: u64) -> bool {
        self.owner().is_none_or(|owner| owner == chat)
    }

    fn reading_pointer(ui: &mut egui::Ui) {
        let id = egui::Id::new("spindle-browser-pointer");
        let cached = ui.ctx().data(|data| data.get_temp::<egui::TextureHandle>(id));
        let texture = cached.unwrap_or_else(|| {
            let image = image::load_from_memory(crate::browser::POINTER_PNG).expect("bundled browser pointer").to_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            let texture = ui.ctx().load_texture("Spindle browser pointer", pixels, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|data| data.insert_temp(id, texture.clone()));
            texture
        });
        ui.image((texture.id(), egui::vec2(34.65, 44.)));
    }

    fn label(&self) -> String {
        if matches!(self.source, Some(BrowserSource::Linked { .. })) {
            return "Browser Link".into();
        }
        if let Ok(url) = reqwest::Url::parse(&self.address)
            && let Some(host) = url.host_str()
        {
            return format!("{host}{}", url.path().trim_end_matches('/'));
        }
        if self.address.is_empty() { "New tab".into() } else { self.address.clone() }
    }

    fn present(&mut self, page: crate::execution::BrowserPanel) {
        use crate::execution::BrowserActivity;
        self.address = page.address;
        self.error.clear();
        self.model_page = None;
        self.activity = None;
        #[cfg(windows)]
        {
            self.pending_read = None;
            if let Some(web) = &self.web {
                let _ = web.evaluate_script("window.dispatchEvent(new Event('spindle-read-finished'))");
            }
            if matches!(page.activity, BrowserActivity::Opening) && self.network.is_some() {
                self.web = None;
                self.network = None;
                self.profile = None;
                self.visible = false;
                self.current = Default::default();
            }
        }
        match page.activity {
            #[cfg(windows)]
            BrowserActivity::Loaded(_) | BrowserActivity::Unavailable(_) if self.profile.is_some() && self.web.is_some() => {
                // The live document is already here, including any site-generated error.
                // Re-navigating would show a different page from the one the model read.
            }
            BrowserActivity::Loaded(text) => self.model_page = Some((self.address.clone(), text)),
            activity => {
                self.hide();
                self.activity = Some(activity);
            }
        }
    }

    fn hide(&mut self) {
        if let Some(local) = &mut self.local {
            local.hide();
        }
        #[cfg(windows)]
        if self.visible
            && let Some(web) = &self.web
        {
            self.visible = web.set_visible(false).is_err();
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame,
        retry: Option<&(u64, String)>, ready: bool, prefs: &crate::state::Preferences) -> Option<Pick> {
        if let Some(local) = &mut self.local {
            local.show(ui, frame, &prefs.browser_path);
            return None;
        }
        #[cfg(not(windows))]
        let _ = (retry, ready);
        #[cfg(windows)]
        if let Some(pick) = self.poll_shared_page(ui, retry.map(|(id, _)| *id), ready) {
            return Some(pick);
        }
        let mut go = None;
        #[cfg(windows)]
        let mut navigation_result = None;
        #[cfg(windows)]
        let mut share_here = false;
        #[cfg(windows)]
        let mut direct = None;
        let mut typing = false;
        ui.horizontal(|ui| {
            use crate::widgets::Icon;
            ui.spacing_mut().item_spacing.x = 2.;
            #[cfg(windows)]
            let live = self.activity.is_none() && self.web.is_some();
            #[cfg(not(windows))]
            let live = false;
            if nav_button(ui, Icon::Back, "Back", live) {
                #[cfg(windows)]
                if let Some(web) = &self.web { let _ = web.evaluate_script("history.back()"); }
            }
            if nav_button(ui, Icon::Forward, "Forward", live) {
                #[cfg(windows)]
                if let Some(web) = &self.web { let _ = web.evaluate_script("history.forward()"); }
            }
            let has_address = !self.address.trim().is_empty();
            if nav_button(ui, Icon::Reload, "Reload", live || has_address) {
                #[cfg(windows)]
                let reloaded = live && self.web.as_ref().is_some_and(|web| web.reload().is_ok());
                #[cfg(not(windows))]
                let reloaded = false;
                if !reloaded && has_address {
                    go = Some(to_url(&self.address));
                }
            }
            ui.add_space(2.);
            let output = egui::TextEdit::singleline(&mut self.address)
                .hint_text("Address or search")
                .desired_width((ui.available_width() - 30.).max(60.))
                .show(ui);
            let field = output.response;
            // Like a browser: clicking into the address selects all of it, so typing replaces it.
            if field.gained_focus() {
                let mut state = output.state;
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(self.address.chars().count()),
                );
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), field.id);
            }
            typing = field.has_focus();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (nav_button(ui, Icon::Forward, "Go", has_address) || enter) && has_address {
                go = Some(to_url(&self.address));
            }
        });
        if go.is_some() {
            self.activity = None;
            self.source = None;
            self.model_page = None;
            #[cfg(windows)]
            {
                let pending = self.pending_read.take();
                if self.network.take().is_some() {
                    self.web = None;
                    self.profile = None;
                    self.visible = false;
                    self.current = Default::default();
                }
                if let Some(read) = pending.filter(|r| r.proxy.is_some()) {
                    navigation_result = Some(Pick::PanelResult { id: read.id, snapshot: None,
                        error: "You navigated away during the browser read.".into() });
                }
            }
        } else if let Some(activity) = &self.activity {
            use crate::execution::BrowserActivity;
            ui.add_space(8.);
            match activity {
                #[cfg(windows)]
                BrowserActivity::Reading { id, proxy } => {
                    direct = Some((*id, proxy.port));
                    self.network = Some(proxy.clone());
                    go = Some(self.address.clone());
                }
                BrowserActivity::Opening => {
                    ui.horizontal_wrapped(|ui| {
                        Self::reading_pointer(ui);
                        ui.label("Spindle is opening this page…");
                    });
                }
                BrowserActivity::Unavailable(reason) => {
                    #[cfg(windows)]
                    if let Some((_, address)) = retry {
                        ui.label("Open the page in this panel and share its visible text and links with this chat.");
                        share_here = ui.add_enabled(ready, egui::Button::new("Open and share here")).clicked();
                        if share_here { go = Some(address.clone()); }
                    }
                    if go.is_none() {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            ui.add(egui::Label::new(reason).wrap().selectable(true));
                        });
                    }
                }
                BrowserActivity::Linked => {
                    ui.strong("Browser Link");
                    ui.label("Spindle is using the tab in your regular browser. Press Esc in that tab to revoke access.");
                    if ui.button("Disconnect").clicked()
                        && let Some(BrowserSource::Linked { chat }) = self.source
                    {
                        return Some(Pick::DisconnectBrowser(chat));
                    }
                }
                BrowserActivity::Snapshot(text) => {
                    ui.weak("Page snapshot");
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.add(egui::Label::new(text).wrap().selectable(true));
                    });
                }
                BrowserActivity::Loaded(_) => {}
            }
            if go.is_none() { return None; }
        }
        #[cfg(windows)]
        if direct.is_some() || share_here {
            let (id, proxy) = direct.map(|(id, port)| (id, Some(port)))
                .unwrap_or_else(|| (retry.expect("explicit retry").0, None));
            self.hide();
            self.web = None;
            self.profile = None;
            self.visible = false;
            self.current = Default::default();
            self.activity = None;
            self.pending_read = Some(PendingRead { id, proxy, address: self.address.clone(),
                started: std::time::Instant::now(), result: None, loaded: Default::default(), marked: None });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        }
        #[cfg(windows)]
        let automatic = self.model_page.take().filter(|_| go.is_none());
        #[cfg(windows)]
        let from_model = automatic.is_some();
        #[cfg(windows)]
        if let Some((url, _)) = automatic {
            go = Some(url);
        }
        #[cfg(windows)]
        // Follow the page's address while the user isn't typing in the field.
        if !typing
            && let Ok(now) = self.current.lock()
            && !now.is_empty()
            && *now != self.address
        {
            self.address = now.clone();
        }
        #[cfg(not(windows))]
        let _ = typing;
        if !self.error.is_empty() {
            ui.colored_label(accent(), &self.error);
        }
        #[cfg(windows)]
        if let Some(read) = &self.pending_read {
            let stop = ui.horizontal_wrapped(|ui| {
                if read.marked.is_none() { Self::reading_pointer(ui); }
                ui.label("Waiting for the requested page…");
                read.proxy.is_some() && ui.button("Stop reading").clicked()
            }).inner;
            if stop {
                return Some(Pick::PanelResult { id: self.pending_read.take()?.id, snapshot: None,
                    error: "You stopped this browser read.".into() });
            }
        }
        #[cfg(windows)]
        {
            let rect = ui.available_rect_before_wrap();
            let scale = ui.ctx().pixels_per_point();
            let bounds = wry::Rect {
                position: wry::dpi::PhysicalPosition::new(
                    (rect.min.x * scale).round() as i32,
                    (rect.min.y * scale).round() as i32,
                )
                .into(),
                size: wry::dpi::PhysicalSize::new(
                    (rect.width() * scale).max(1.) as u32,
                    (rect.height() * scale).max(1.) as u32,
                )
                .into(),
            };
            if let Some(url) = &go {
                self.address = url.clone();
                if let Some(web) = &self.web {
                    if let Err(e) = web.load_url(url) {
                        self.error = format!("Could not open the page: {e}");
                    } else {
                        self.error.clear();
                    }
                }
            }
            if let Some(web) = &self.web {
                if self.bounds != Some(bounds) && web.set_bounds(bounds).is_ok() {
                    self.bounds = Some(bounds);
                }
                if !self.visible {
                    self.visible = web.set_visible(true).is_ok();
                }
                // A click Spindle sees is outside the page, so take the keyboard back from it:
                // otherwise typing in the address bar or the chat goes to the page.
                crate::desktop::take_keyboard_back(ui, web);
            } else if let Some(url) = go {
                let current = self.current.clone();
                let ctx = ui.ctx().clone();
                let loaded = self.pending_read.as_ref().map(|request| request.loaded.clone());
                // A browser for the user, not the model: ordinary web pages, no access to
                // Spindle or the workspace, and no downloads.
                let port = self.pending_read.as_ref().and_then(|read| read.proxy);
                let mut context;
                let builder = if let Some(port) = port {
                    use wry::WebViewBuilderExtWindows;
                    let profile = match tempfile::Builder::new().prefix("spindle-browser-").tempdir() {
                        Ok(profile) => profile,
                        Err(error) => return Some(Pick::PanelResult { id: self.pending_read.take()?.id,
                            snapshot: None, error: error.to_string() }),
                    };
                    context = wry::WebContext::new(Some(profile.path().to_owned()));
                    self.profile = Some(profile);
                    wry::WebViewBuilder::new_with_web_context(&mut context)
                        .with_additional_browser_args(format!("--proxy-server=http://127.0.0.1:{port} --proxy-bypass-list=<-loopback> --disable-quic --force-webrtc-ip-handling-policy=disable_non_proxied_udp --disable-background-networking"))
                } else { wry::WebViewBuilder::new() };
                let web = builder
                    .with_url(&url)
                    .with_incognito(share_here || port.is_some())
                    .with_focused(!from_model && port.is_none())
                    .with_devtools(port.is_none())
                    .with_bounds(bounds)
                    .with_download_started_handler(|_, _| false)
                    .with_on_page_load_handler(move |event, _| {
                        if let Some(loaded) = &loaded {
                            loaded.store(matches!(event, wry::PageLoadEvent::Finished), std::sync::atomic::Ordering::Relaxed);
                        }
                    })
                    .with_navigation_handler(move |url| {
                        let ok = if port.is_some() { crate::browser::public_page(&url).is_ok_and(|u| u.scheme() == "https") } else { url.starts_with("http://")
                            || url.starts_with("https://")
                            || url.starts_with("about:") };
                        if ok && let Ok(mut c) = current.lock() {
                            *c = url;
                            ctx.request_repaint();
                        }
                        ok
                    })
                    .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                    .build_as_child(frame);
                match web {
                    Ok(w) => {
                        self.web = Some(w);
                        self.bounds = Some(bounds);
                        self.visible = true;
                        self.error.clear();
                    }
                    Err(e) => {
                        self.error = format!("WebView2 could not start the browser: {e}");
                        if port.is_some() {
                            return Some(Pick::PanelResult { id: self.pending_read.take()?.id, snapshot: None, error: self.error.clone() });
                        }
                    }
                }
            } else {
                ui.add_space(12.);
                ui.weak("Type an address or a search and press Enter.");
            }
        }
        #[cfg(not(windows))]
        {
            let _ = frame;
            if let Some(url) = go {
                self.model_page = None;
                self.address = url.clone();
                self.error.clear();
                let (send, receive) = std::sync::mpsc::channel();
                self.navigating = Some(receive);
                let browser_path = prefs.browser_path.clone();
                let policy = prefs.web_access.clone();
                let blocked = prefs.block_web;
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let result = tokio::runtime::Runtime::new().map_err(anyhow::Error::from)
                        .and_then(|rt| rt.block_on(crate::execution::open_page(url, 0, false, blocked,
                            &browser_path, Default::default(), policy)));
                    let _ = send.send(result);
                    ctx.request_repaint();
                });
            }
            if let Some(job) = &self.navigating {
                match job.try_recv() {
                    Ok(result) => {
                        self.navigating = None;
                        match result {
                            Ok(text) => self.model_page = Some((self.address.clone(), text)),
                            Err(error) => self.error = format!("Could not read this page. {error:#}"),
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => { ui.spinner(); }
                    Err(_) => { self.navigating = None; self.error = "Page read interrupted.".into(); }
                }
            }
            ui.add_space(12.);
            if let Some((_, text)) = &self.model_page {
                ui.weak("Page snapshot");
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                });
            } else {
                ui.weak("Enter an HTTP(S) address to read the page here.");
            }
        }
        #[cfg(windows)]
        { navigation_result }
        #[cfg(not(windows))]
        { None }
    }

    #[cfg(windows)]
    fn poll_shared_page(&mut self, ui: &mut egui::Ui, retry: Option<u64>, ready: bool) -> Option<Pick> {
        let mut pending = self.pending_read.take()?;
        let direct = pending.proxy.is_some();
        if !direct && retry != Some(pending.id) { return None; }
        // A site can briefly navigate to a verification or consent screen.
        // Wait for its normal return to the requested address before reading any text.
        let waiting_for_return = direct && self.current.lock().ok().is_some_and(|current| {
            !current.is_empty() && crate::browser::public_page(&current).is_ok_and(|mut url| {
                url.set_fragment(None);
                crate::browser::public_page(&pending.address).is_ok_and(|mut expected| {
                    expected.set_fragment(None); url != expected
                })
            })
        });
        let loaded = pending.loaded.load(std::sync::atomic::Ordering::Relaxed);
        if direct && loaded && pending.marked.is_none() && let Some(web) = &self.web {
            let _ = web.evaluate_script(&crate::browser::panel_cursor_script());
            pending.marked = Some(std::time::Instant::now());
        } else if !loaded {
            pending.marked = None;
        }
        let result = if waiting_for_return && pending.started.elapsed().as_secs() >= 30 {
            return Some(Pick::PanelResult { id: pending.id, snapshot: None,
                error: "The website redirected away from the requested page.".into() });
        } else if pending.marked.is_some_and(|mark| mark.elapsed().as_millis() < 500) {
            None
        } else if pending.started.elapsed().as_secs() >= 30 {
            Some(Err(anyhow::anyhow!("The page did not finish loading in time.")))
        } else if !ready && !direct {
            None
        } else if let Some(receiver) = &pending.result {
            match receiver.try_recv() {
                Ok(snapshot) if snapshot != "null" && snapshot.len() <= 300_000 => {
                    if direct {
                        let page = serde_json::from_str::<serde_json::Value>(&snapshot).ok();
                        let stopped = page.as_ref().is_some_and(|v| v["stopped"] == true);
                        return Some(Pick::PanelResult { id: pending.id, snapshot: page.filter(|v| v["address"].is_string()),
                            error: if stopped { "You stopped this browser read." } else { "The page did not return a readable document." }.into() });
                    }
                    Some(serde_json::from_str::<crate::browser::VisiblePage>(&snapshot)
                        .map_err(anyhow::Error::from)
                        .and_then(|page| page.read(&pending.address))
                        .map(|_| snapshot))
                }
                // Too large to share: say so once, instead of re-reading the whole page each frame.
                Ok(snapshot) if snapshot.len() > 300_000 => {
                    Some(Err(anyhow::anyhow!("This page is too large to read ({} KB).", snapshot.len() / 1024)))
                }
                Ok(_) | Err(std::sync::mpsc::TryRecvError::Disconnected) => { pending.result = None; None }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            }
        } else if pending.loaded.load(std::sync::atomic::Ordering::Relaxed) && let Some(web) = &self.web {
            let (sender, receiver) = std::sync::mpsc::channel();
            let ctx = ui.ctx().clone();
            let script = if waiting_for_return {
                "document.documentElement.dataset.spindleReadStopped === '1' ? {stopped:true} : null"
            } else {
                crate::browser::VISIBLE_PAGE_SCRIPT
            };
            match web.evaluate_script_with_callback(script, move |snapshot| {
                let _ = sender.send(snapshot);
                ctx.request_repaint();
            }) {
                Ok(()) => { pending.result = Some(receiver); None }
                Err(error) => Some(Err(error.into())),
            }
        } else { None };
        match result {
            Some(Err(error)) if direct => Some(Pick::PanelResult { id: pending.id, snapshot: None, error: error.to_string() }),
            Some(Ok(snapshot)) => Some(Pick::ShareBrowserPage { id: pending.id, snapshot }),
            Some(Err(error)) => {
                self.hide();
                self.activity = Some(crate::execution::BrowserActivity::Unavailable(format!("Could not share this page. {error}")));
                None
            }
            None => {
                self.pending_read = Some(pending);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::{BrowserActivity, BrowserPanel};

    #[test]
    fn file_rows_highlight_and_keep_names_and_actions_inside_a_narrow_panel() {
        for (name, size) in [
            ("main.rs", 356),
            ("a-very-long-native-executable-name-0112233445566778899.exe", 3_500_000),
            ("résumé-長いファイル名-notes-for-december.md", 128),
            ("a-very-long-filename-with-no-extension", 128),
        ] {
            let ctx = egui::Context::default();
            let path = PathBuf::from(name);
            let path_label = format!("project/folder/{name}");
            let time = std::cell::Cell::new(10.);
            let render = |events| {
                time.set(time.get() + 1. / 60.);
                let mut action = None;
                let mut left = 0.;
                let mut buttons = [egui::Pos2::ZERO; 2];
                let output = ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360., 640.))),
                    time: Some(time.get()),
                    events,
                    ..Default::default()
                }, |ctx| {
                    egui::SidePanel::left("file-test-panel").exact_width(190.).show(ctx, |ui| {
                        let row = ui.available_rect_before_wrap();
                        left = row.left();
                        let center = row.top() + FILE_ROW_HEIGHT / 2.;
                        let gap = ui.spacing().item_spacing.x;
                        buttons = [egui::pos2(row.right() - 48. - gap, center), egui::pos2(row.right() - 16., center)];
                        let file = FileRow { name, path_label: &path_label, size, disk: Some(&path), changed: true };
                        action = file.show(ui, FILE_ROW_HEIGHT, false, |_| false);
                        assert!(ui.min_rect().right() <= row.right() + 1.);
                    });
                });
                (output, action, left, buttons)
            };
            let (output, _, left, [history, folder]) = render(vec![egui::Event::PointerMoved(egui::pos2(10., 140.))]);
            let text: Vec<_> = output.shapes.iter().filter_map(|s| {
                if let egui::Shape::Text(text) = &s.shape { Some(text) } else { None }
            }).collect();
            let size_label = text.iter().find(|s| s.galley.text() == size_text(size)).unwrap();
            let parts: Vec<_> = text.iter().filter(|s| s.pos.x < size_label.pos.x).collect();
            assert!((parts[0].pos.x - left).abs() <= 1.);
            assert!(parts.iter().all(|s| s.pos.x + s.galley.size().x <= size_label.pos.x));
            let displayed: String = parts.iter().flat_map(|s| s.galley.rows[0].glyphs.iter().map(|g| g.chr)).collect();
            if name == "main.rs" {
                assert_eq!(displayed, name);
            } else {
                assert!(displayed.contains('…'), "{displayed}");
                if let Some((_, ext)) = name.rsplit_once('.') {
                    assert!(displayed.ends_with(&format!(".{ext}")), "{displayed}");
                }
            }
            let name_pos = egui::pos2(left + 5., history.y);
            let highlight = |output: &egui::FullOutput| output.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Rect(r) if r.rect.contains(name_pos) && r.rect.contains(folder)
                    && r.corner_radius == egui::CornerRadius::same(6) && r.fill == crate::widgets::raised())
            });
            assert!(!highlight(&output));
            for pos in [name_pos, size_label.pos + size_label.galley.size() / 2., history, folder] {
                let hovered = render(vec![egui::Event::PointerMoved(pos)]).0;
                assert!(highlight(&hovered), "{name} at {pos:?}");
            }
            // Let the name tooltip appear and finish sizing at the narrow panel edge.
            render(vec![egui::Event::PointerMoved(name_pos)]);
            time.set(time.get() + 1.);
            assert!((0..4).any(|_| render(vec![]).0.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == path_label)
            })), "{path_label}");
            let click = |pos| {
                let pointer = |pressed| render(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                    },
                ]).1;
                pointer(true);
                pointer(false)
            };
            assert!(matches!(click(name_pos), Some(RowAction::Open)));
            assert!(matches!(click(history), Some(RowAction::History(found)) if found == path));
            assert!(matches!(click(folder), Some(RowAction::Reveal(found)) if found == path));
        }
    }

    #[test]
    fn addresses_become_urls() {
        assert_eq!(to_url("example.com"), "https://example.com");
        assert_eq!(
            to_url("model-host.local:8188"),
            "http://model-host.local:8188"
        );
        assert_eq!(to_url("localhost:3000/x"), "http://localhost:3000/x");
        assert_eq!(to_url("https://a.b/c"), "https://a.b/c");
        assert_eq!(
            to_url("rust egui panels"),
            "https://duckduckgo.com/?q=rust+egui+panels"
        );
    }

    #[test]
    fn browser_results_update_their_own_tab_without_changing_selection() {
        let mut pane = BrowserPane::default();
        let page = |address: &str, activity| BrowserPanel { chat: 7, address: address.into(), activity };
        let first = "https://example.com/one";
        let second = "https://example.com/two";
        assert!(pane.present(page(first, BrowserActivity::Opening), true));
        assert!(pane.present(page(second, BrowserActivity::Opening), true));
        assert!(!pane.present(page(first, BrowserActivity::Loaded("First page".into())), true));
        assert_eq!(pane.tabs.len(), 2);
        assert_eq!(pane.selected, 1);
        assert_eq!(pane.tabs[0].model_page, Some((first.into(), "First page".into())));
        pane.close(1);
        assert!(!pane.present(page(second, BrowserActivity::Loaded("Second page".into())), true));
        assert_eq!(pane.tabs.len(), 1);
        assert_eq!(pane.tabs[pane.selected].address, first);
    }
}
