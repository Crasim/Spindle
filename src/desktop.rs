use crate::{
    engine::{HELP, View},
    state::Mode,
};
use eframe::egui::{self, Color32 as Color, RichText as Text};
use std::path::Path;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
mod shutdown;
mod fonts;
mod source_badge;
mod factory_panel;
mod shortcuts;
mod archive;
use shortcuts::Action as Hotkey;
pub(crate) use shutdown::DesktopShutdown;
#[cfg(not(target_os = "android"))]
mod window_mode;
#[cfg(not(target_os = "android"))]
pub(crate) use window_mode::WindowMode;
mod audio;
mod attachments;
mod chat_selection;
mod chat_layout;
mod composer_tools;
mod background_draft;
mod conversation_ui;
mod worklist_ui;
mod audio_settings;
mod html_preview;
mod images;
mod image_tasks;
mod story;
mod message_edit;
mod notes;
mod trust_settings;
mod privacy;
mod supervision;
mod notebook;
mod chat_search;
mod recovery_panel;
mod file_versions;
mod file_scan;
mod bobbins;
#[cfg(test)]
pub(crate) use bobbins::launch_test_forge;
mod paste;
mod submission;
mod android_ime;
mod project_view;
mod reader;
mod visuals;
mod remote_work;
mod settings;
mod sidebar;
mod finance_import;
#[cfg(any(windows, target_os = "linux", target_os = "android"))]
mod update_panel;
mod side_tabs;
mod prompt_context;
mod reply_files;
mod sync_view;
mod shared_history;
mod tasks;
mod runs;
mod health;
mod thread_view;
mod usage_page;
mod connected;
mod migration;
#[cfg(not(target_os = "android"))]
mod keepass;
#[cfg(not(target_os = "android"))]
mod optional_tools;
mod tool_activity;
mod helper_activity;
mod helper_badges;
mod tool_syntax;
mod transcript_rail;
mod transcript_heights;
mod session_summary;

pub fn spindle_icon(accent: Accent) -> egui::IconData {
    let png: &[u8] = match accent {
        Accent::Red => include_bytes!("../assets/accents/red/spindle-256.png"),
        Accent::Orange => include_bytes!("../assets/accents/orange/spindle-256.png"),
        Accent::Yellow => include_bytes!("../assets/accents/yellow/spindle-256.png"),
        Accent::Green => include_bytes!("../assets/accents/green/spindle-256.png"),
        Accent::Blue => include_bytes!("../assets/spindle-256.png"),
        Accent::Indigo => include_bytes!("../assets/accents/indigo/spindle-256.png"),
        Accent::Violet => include_bytes!("../assets/accents/violet/spindle-256.png"),
        Accent::Magenta => include_bytes!("../assets/accents/magenta/spindle-256.png"),
    };
    eframe::icon_data::from_png_bytes(png).expect("embedded Spindle accent icon")
}


#[cfg(windows)]
fn window_handle(window: &impl raw_window_handle::HasWindowHandle) -> Option<isize> {
    use raw_window_handle::RawWindowHandle;
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

struct SpindleLogo {
    accent: Accent,
    window: std::sync::Arc<egui::IconData>,
    texture: egui::TextureHandle,
}

impl SpindleLogo {
    fn new(ctx: &egui::Context, accent: Accent) -> Self {
        let icon = spindle_icon(accent);
        let texture = ctx.load_texture(
            "Spindle",
            egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            egui::TextureOptions::LINEAR,
        );
        Self {
            accent,
            window: icon.into(),
            texture,
        }
    }
}

/// Egui visuals for the current palette: no outline on selected items, rounded corners.
fn apply_style(ctx: &egui::Context, light: bool, text_size: u8) {
    crate::widgets::set_light(light);
    ctx.set_theme(if light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    let mut style = (*ctx.style()).clone();
    style.visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    style.visuals.panel_fill = surface();
    style.visuals.extreme_bg_color = panel();
    style.visuals.window_fill = panel();
    style.visuals.faint_bg_color = raised();
    style.visuals.override_text_color = Some(ink());
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(15.));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(f32::from(text_size)));
    style.spacing.item_spacing = egui::vec2(9., 8.);
    style.spacing.button_padding = egui::vec2(12., 7.);
    style.spacing.interact_size.y = 30.;
    let corners = egui::CornerRadius::same(8);
    let widgets = &mut style.visuals.widgets;
    for w in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        w.corner_radius = corners;
        w.expansion = 0.;
    }
    widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, line());
    widgets.inactive.bg_fill = raised();
    widgets.inactive.weak_bg_fill = raised();
    // A thin outline, so fields (and buttons) stand out from the card behind them; text
    // fields draw it from these same settings.
    widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, line());
    for w in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        w.bg_fill = hover();
        w.weak_bg_fill = hover();
        w.bg_stroke = egui::Stroke::new(1.0_f32, muted().gamma_multiply(0.6));
        w.fg_stroke.color = ink();
    }
    // Selected items get a quiet fill and no outline; the stroke only colors their text.
    style.visuals.selection.bg_fill = highlight();
    style.visuals.selection.stroke = egui::Stroke::new(0.0_f32, ink());
    style.visuals.window_corner_radius = egui::CornerRadius::same(12);
    style.visuals.menu_corner_radius = egui::CornerRadius::same(10);
    style.visuals.window_stroke = egui::Stroke::new(1.0_f32, line());
    style.interaction.resize_grab_radius_side = 9.;
    ctx.set_style(style);
}

#[cfg(windows)]
fn caption(window: &impl raw_window_handle::HasWindowHandle, light: bool) {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Graphics::Dwm::*;
    let Ok(window) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = window.as_raw() else {
        return;
    };
    let rgb = |c: Color| u32::from(c.r()) | (u32::from(c.g()) << 8) | (u32::from(c.b()) << 16);
    for (attr, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(!light)),
        (DWMWA_CAPTION_COLOR, rgb(surface())),
        (DWMWA_TEXT_COLOR, rgb(ink())),
        (DWMWA_BORDER_COLOR, rgb(line())),
    ] {
        // DWM copies this four-byte value during the call. The native window is owned by eframe.
        unsafe {
            DwmSetWindowAttribute(
                handle.hwnd.get() as _,
                attr as u32,
                (&value as *const u32).cast(),
                4,
            );
        }
    }
}
use crate::providers::{Connection, Protocol, route};
use crate::widgets::*;
use std::{path::PathBuf, sync::mpsc::Receiver, time::Duration};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Archive,
    Connected,
    Usage,
    Bobbins,
    Projects,
    Project,
    Chat,
    Subagent,
    Queue,
    Automations,
    Notes,
    ChatSearch,
    Attention,
    Settings,
}

// A system Back request uses the detail panel's existing dismissal path.
const PANEL_BACK: &str = "mobile-panel-back";
const PANEL_DISMISSED: &str = "mobile-panel-dismissed";

fn panel_header(ui: &mut egui::Ui, title: &str, button: &str) -> bool {
    let closed = ui
        .horizontal_wrapped(|ui| {
            let closed = if button == "Close" {
                crate::widgets::close_button(ui, "Close panel").clicked()
            } else {
                ui.button(button).clicked()
            };
            ui.heading(title);
            closed
        })
        .inner
        || ui.input(|input| input.key_pressed(egui::Key::Escape))
        || ui.data_mut(|data| data.remove_temp::<bool>(egui::Id::new(PANEL_BACK))).unwrap_or(false);
    if closed && mobile_navigation(ui.ctx()) {
        ui.data_mut(|data| data.insert_temp(egui::Id::new(PANEL_DISMISSED), true));
    }
    ui.separator();
    closed
}

fn mobile_navigation(ctx: &egui::Context) -> bool {
    cfg!(target_os = "android") || narrow(ctx)
}

fn detail_panel(
    ui: &mut egui::Ui,
    title: &str,
    close_label: &str,
    open: &mut bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    if *open {
        ui.set_max_width(ui.available_width().min(780.));
        if panel_header(ui, title, close_label) {
            *open = false;
        } else {
            egui::ScrollArea::vertical().id_salt(title).show(ui, body);
        }
    }
}

#[cfg(windows)]
fn export_skill(path: &std::path::Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| anyhow::anyhow!("Choose a destination directory"))?,
    )?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)
        .map_err(|e| anyhow::anyhow!("Choose a new file name: {}", e.error))?;
    Ok(())
}

struct WebLocationProbe {
    id: u64,
    started: std::time::Instant,
    result: Option<std::sync::mpsc::Receiver<Option<String>>>,
}

pub struct Desktop {
    /// On a phone-sized screen: the sidebar is shown full screen, as a drawer.
    drawer: bool,
    /// The Ollama address being typed in Settings (None: show the saved one).
    ollama_address: Option<String>,
    ollama_key: String,
    privacy_form: privacy::Form,
    /// The page and chat when the drawer opened: moving to another closes it.
    drawer_at: Option<(std::mem::Discriminant<Page>, u64)>,
    settings_return: Page,
    #[cfg(target_os = "android")]
    handles_system_back: bool,
    reported_view: Option<u64>,
    opening_thread: Option<(u64, std::time::Instant)>,
    main_helper: Option<(u64, String)>,
    helper_quotes: std::collections::BTreeMap<u64, helper_activity::Quote>,
    analytics: crate::project_usage::Analytics,
    usage_page: usage_page::Panel,
    connected: connected::Panel,
    message_editors: message_edit::MessageEditors,
    paste_drafts: paste::PasteDrafts,
    attachment_picker: notebook::AttachmentPicker,
    submissions: submission::Submissions,
    android_ime: android_ime::ComposerIme,
    threads: thread_view::Threads,
    drafts_by_thread: std::collections::BTreeMap<u64, String>,
    generating: Option<(u64, std::time::Instant, usize)>,
    tasks: tasks::TaskScreen,
    bobbins: bobbins::Screen,
    reader: reader::ReaderPane,
    images: images::ImagesForm,
    stories: story::Studio,
    voice: audio::Voice,
    sync_form: sync_view::SyncForm,
    tray: Option<crate::tray::Tray>,
    tray_retry: Option<std::time::Instant>,
    shutdown: Arc<DesktopShutdown>,
    #[cfg(not(target_os = "android"))]
    window_mode: Option<WindowMode>,
    voice_form: audio_settings::VoiceForm,
    projects: project_view::ProjectScreen,
    /// An image task opened from a file card (edit, extend or inpaint).
    image_task: Option<image_tasks::Dialog>,
    rx: Receiver<View>,
    preview: tokio::sync::watch::Receiver<crate::ollama::ReplyPreview>,
    tx: UnboundedSender<String>,
    root: PathBuf,
    view: View,
    supervisor: supervision::Panel,
    page: Page,
    draft: String,
    notice: String,
    focus: bool,
    details: bool,
    help: bool,
    /// Highlighted row in the slash-command list, and a draft the user dismissed it for.
    command_index: usize,
    commands_dismissed: String,
    swarm: bool,
    swarm_members: Vec<crate::state::MemberSpec>,
    assignment: String,
    heading_font: egui::FontFamily,
    logo: SpindleLogo,
    /// The palette last applied, so the style is rebuilt only when the theme changes.
    applied_light: Option<bool>,
    search: String,
    favorites_only: bool,
    select_focus: bool,
    /// Open the model picker on the next frame (from /model).
    requested_composer_menu: Option<settings::ComposerMenu>,
    project_execution: Option<PathBuf>,
    /// Images waiting to go with the next message: name, bytes and a thumbnail.
    image_drafts: Vec<submission::ImageDraft>,
    images_by_thread: std::collections::BTreeMap<u64, Vec<submission::ImageDraft>>,
    /// Copy the open conversation on the next frame (from /share).
    share_pending: bool,
    /// Settings › Model providers: which kind of provider is shown (chat, image or voice).
    provider_kind: settings::ProviderKind,
    settings_nav: settings::Navigation,
    factory: factory_panel::Panel,
    shortcuts: shortcuts::Panel,
    archive: archive::Panel,
    browser_setup: settings::BrowserSetup,
    app_control_manage: bool,
    app_control_results: Vec<(&'static str,bool)>,
    #[cfg(target_os = "linux")]
    app_control_check: Option<std::sync::mpsc::Receiver<String>>,
    #[cfg(target_os = "linux")]
    app_control_setup: String,
    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    updates: update_panel::UpdatePanel,
    connector_setup: settings::ConnectorSetup,
    plugin_detail: Option<String>,
    local_servers: settings::LocalServers,
    browser_path_draft: Option<String>,
    web_country_draft: Option<String>,
    web_location_probe: Option<WebLocationProbe>,
    chat_selection: chat_selection::Selection,
    transcript: TranscriptRows,
    build_files: Vec<String>,
    build_scan: file_scan::Scan<Vec<String>>,
    reader_scan: file_scan::Scan<Vec<side_tabs::ChatFile>>,
    /// Text to put on the clipboard on the next frame.
    pending_copy: Option<String>,
    /// The task being worked on and when it started, for the elapsed time.
    work_started: Option<(u64, std::time::Instant)>,
    /// Tool-step groups the user opened, by (chat, first message).
    open_steps: std::collections::HashSet<(u64, usize)>,
    overview: Option<u64>,
    worklist_ui: worklist_ui::Panel,
    draft_ui: background_draft::Panel,
    focus_mode: Option<(u64, bool)>,
    transcript_scroll_to: Option<(u64, f32)>,
    run_result: Option<(u64, u64)>,
    review_approval_in: Option<u64>,
    /// The notice shown as a toast, and when it appeared.
    toast: Option<(String, std::time::Instant)>,
    /// When the zoom last changed, to save it once the user stops scrolling.
    zoom_changed: Option<std::time::Instant>,
    /// Asking whether to throw away the sandbox copy.
    discarding: bool,
    /// The sidebar width last sent to be saved, so a drag is saved once.
    sidebar_sent: Option<u16>,
    sidebar_tab: sidebar::Tab,
    sidebar_reorder: Option<sidebar::Reorder>,
    collections: sidebar::Collections,
    plan: notes::PlanPane,
    notebook: notebook::Notebook,
    chat_search: chat_search::ChatSearch,
    recovery: Option<recovery_panel::Recovery>,
    diagnostic_models: bool,
    reviewing: Option<std::thread::JoinHandle<crate::engine::regression::Report>>,
    failure_review: Option<crate::engine::regression::Report>,
    memory: notes::MemoryPage,
    git: notes::GitPane,
    components: notes::ComponentsPane,
    model_query: String,
    model_provider: Option<String>,
    tuning_editor: Option<settings::ModelEditor>,
    provider_setup: settings::ProviderSetup,
    connection: Connection,
    #[cfg(not(target_os = "android"))]
    keepass: keepass::Form,
    #[cfg(not(target_os = "android"))]
    optional_tools: optional_tools::Setup,
    remove_provider: Option<String>,
    settings_feedback: String,

    builder: bool,
    skill_name: String,
    skill_brief: String,
}

/// Routine notices that would only be noise as a toast.
fn quiet_notice(n: &str) -> bool {
    n.is_empty()
        || matches!(n, "Response saved" | "Preferences saved" | "Conversation opened" | "Ollama connected" | "Connecting to Ollama…")
        || n.starts_with("Queued #")
        || n.starts_with("ext:")
        || n.starts_with("Pasted files queued")
        || n.ends_with("image(s) queued")
        || n.starts_with("Ready")
}

/// A page in a native child window (the browser or an HTML preview) keeps Windows keyboard
/// focus after a click in it. Clicks inside the page never reach Spindle, so when Spindle
/// sees a press, the user clicked its own UI: hand the keyboard back to Spindle's window.
#[cfg(windows)]
pub(crate) fn take_keyboard_back(ui: &egui::Ui, web: &wry::WebView) {
    if ui.input(|i| i.pointer.any_pressed()) {
        let _ = web.focus_parent();
    }
}

/// The short build name beside Settings: the version, and on Android its build number.
fn build_label() -> String {
    match option_env!("SPINDLE_ANDROID_BUILD") {
        Some(n) => format!("v{} · {n}", env!("CARGO_PKG_VERSION")),
        None => format!("v{}", env!("CARGO_PKG_VERSION")),
    }
}

impl Desktop {

    /// Show a new notice briefly in the status banner.
    fn show_notice(&mut self, ctx: &egui::Context) {
        if !quiet_notice(&self.notice) && self.toast.as_ref().is_none_or(|(n, _)| *n != self.notice)
        {
            self.toast = Some((self.notice.clone(), std::time::Instant::now()));
        }
        let Some((text, at)) = &self.toast else {
            return;
        };
        let error = text.starts_with("Error") || text.starts_with("Couldn't");
        let life = std::time::Duration::from_secs(if error { 8 } else { 4 });
        if at.elapsed() > life {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        let text = text.clone();
        egui::TopBottomPanel::top("notice-banner")
            .frame(egui::Frame::new().fill(raised()).inner_margin(8))
            .show(ctx, |ui| {
                let width = (ui.available_width() - 90.).max(40.);
                ui.horizontal_top(|ui| {
                    if ui.small_button("Dismiss").clicked() {
                        self.toast = Some((text.clone(), std::time::Instant::now() - life));
                    }
                    let color = if error {
                        Color::from_rgb(230, 160, 90)
                    } else {
                        ink()
                    };
                    let mut message = egui::text::LayoutJob::simple(
                        text,
                        egui::FontId::proportional(13.),
                        color,
                        width,
                    );
                    message.wrap.max_rows = 3;
                    message.wrap.break_anywhere = true;
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, 0.),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| ui.add(egui::Label::new(message).wrap()),
                    );
                });
            });
    }
}

/// For each message, the first message of the run of tool steps it belongs to: replies that
/// called a tool and the results sent back. The final answer after a run stays outside it.
/// Keep measured row heights so a stable transcript only lays out the visible messages.
#[derive(Default)]
struct TranscriptRows {
    shared: shared_history::Timeline,
    chat: Option<u64>,
    geometry: Option<(f32, f32, f32, bool, bool, Color)>,
    heights: Vec<Option<f32>>,
    estimates: Vec<f32>,
    prepared_pages: std::collections::BTreeSet<usize>,
    prefetch_page: Option<usize>,
    prefetch_after: f64,
    /// Offscreen page totals, including collapsed tool runs. Interactive rows opt out.
    block_heights: transcript_heights::Heights,
    expanded_groups: std::collections::HashSet<usize>,
    repeated: Vec<bool>,
    groups: Vec<Option<usize>>,
    markdown: std::collections::BTreeMap<usize, reader::Markdown>,
    file_images: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    sent_images: attachments::SentImages,
    file_metadata: Option<Receiver<Vec<ArtifactMetadata>>>,
    context_estimate: Option<crate::compaction::HistoryEstimate>,
    rail: transcript_rail::Rail,
}

type ArtifactMetadata = (String, Option<egui::ColorImage>);
const TRANSCRIPT_BLOCK: usize = crate::state::pages::ROWS;
const TOOL_GROUP_TOP_GAP: f32 = 5.;
const TOOL_GROUP_HEADER_HEIGHT: f32 = 32.;
const TOOL_GROUP_BOTTOM_PADDING: f32 = 4.;

fn message_model_change(state: &crate::state::State, index: usize) -> Option<&crate::state::ModelChange> {
    let row = if state.history[index].role == "user" {
        index + 1
    } else if index == 0 || state.history[index - 1].role != "user" {
        index
    } else {
        return None;
    };
    state.thread.turns.get(&row)?.model_selection.as_ref()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TranscriptSpeaker<'a> {
    User,
    Model(&'a str),
    Spindle,
}

impl<'a> TranscriptSpeaker<'a> {
    fn label(self) -> &'a str {
        match self {
            Self::User => "You",
            Self::Spindle => "Spindle",
            Self::Model(model) => route(model).1,
        }
    }
}

fn transcript_speaker(state: &crate::state::State, index: usize) -> Option<TranscriptSpeaker<'_>> {
    let message = &state.history[index];
    if message.role == "user" {
        return (!state.thread.tool_results.contains(&index)).then_some(TranscriptSpeaker::User);
    }
    let turn = state.thread.turns.get(&index);
    if turn.is_some_and(tool_activity::is_step) && message.content.trim().is_empty() {
        return None;
    }
    Some(match turn {
        Some(turn) if !turn.failed && !turn.model.is_empty() => TranscriptSpeaker::Model(&turn.model),
        _ => TranscriptSpeaker::Spindle,
    })
}

fn previous_transcript_speaker(state: &crate::state::State, before: usize) -> Option<TranscriptSpeaker<'_>> {
    (0..before).rev().find_map(|index| transcript_speaker(state, index))
}

fn ordinary_transcript_row(state: &crate::state::State, groups: &[Option<usize>], index: usize) -> bool {
    groups[index].is_none() && !state.thread.compactions.contains_key(&index)
        && !state.thread.plan_notes.contains_key(&index) && !state.thread.tool_results.contains(&index)
}

fn image_artifact(name: &str) -> bool {
    Path::new(name).extension().and_then(|ext| ext.to_str())
        .is_some_and(|ext| ["png", "jpg", "jpeg", "webp", "gif"].iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}

fn artifact_thumbnail(path: &Path, size: u64) -> Option<egui::ColorImage> {
    if size > 16 * 1024 * 1024 {
        return None;
    }
    let reader = image::ImageReader::open(path).ok()?;
    if !matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP | image::ImageFormat::Gif)) {
        return None;
    }
    let mut reader = reader;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(72 * 1024 * 1024);
    reader.limits(limits);
    let pixels = reader.decode().ok()?.thumbnail(640, 480).to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize], pixels.as_raw(),
    ))
}

fn artifact_gallery(
    ui: &mut egui::Ui,
    id: egui::Id,
    images: &[(&str, &egui::TextureHandle)],
) -> usize {
    let mut selected = ui.data(|data| data.get_temp::<usize>(id)).unwrap_or(0).min(images.len() - 1);
    let wide = ui.available_width() >= 285.;
    let thumb_width = 54.;
    let preview_width = (ui.available_width() - if wide { thumb_width + 12. } else { 0. }).min(640.);
    let (name, image) = images[selected];
    let size = image.size_vec2();
    let size = size * (preview_width / size.x).min(400. / size.y);
    let preview = |ui: &mut egui::Ui| {
        ui.add(egui::Image::new((image.id(), size)).corner_radius(10).alt_text(name));
    };
    let mut strip = |ui: &mut egui::Ui| {
        for (index, (name, image)) in images.iter().enumerate() {
            let size = image.size_vec2();
            let fit = size * (48. / size.x).min(40. / size.y);
            let chosen = index == selected;
            let button = egui::Button::image(egui::Image::new((image.id(), fit)).corner_radius(4).alt_text(*name))
                .min_size(egui::vec2(thumb_width, 46.))
                .corner_radius(6)
                .stroke(if chosen { egui::Stroke::new(2_f32, ink()) } else { egui::Stroke::NONE })
                .selected(chosen);
            if ui.add(button).on_hover_text(*name).clicked() {
                selected = index;
                ui.ctx().request_repaint();
            }
        }
    };
    if wide {
        ui.horizontal_top(|ui| {
            preview(ui);
            // Thumbnails stack in a column beside the preview.
            egui::ScrollArea::vertical().id_salt(id).max_height(size.y.max(96.)).show(ui, |ui| {
                ui.vertical(|ui| strip(ui));
            });
        });
    } else {
        preview(ui);
        egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
            ui.horizontal(|ui| strip(ui));
        });
    }
    ui.data_mut(|data| data.insert_temp(id, selected));
    selected
}

/// Images a reply made, shown with their Open and More actions right below them. Shown
/// images are left out of the Files card under the reply.
fn show_reply_images(
    ui: &mut egui::Ui, files: &mut reply_files::Summary<'_>,
    images: &std::collections::HashMap<String, Option<egui::TextureHandle>>,
    missing: Option<&mut std::collections::BTreeSet<String>>,
    inline: Option<&std::collections::BTreeSet<String>>,
) -> Option<reply_files::Click> {
    let mut gallery = Vec::new();
    let mut missing = missing;
    for &name in files.files.keys().filter(|name| image_artifact(name)) {
        // Inline photos are already in place. Keep their file actions in the summary.
        if inline.is_some_and(|names| names.contains(name)) { continue; }
        match images.get(name) {
            Some(Some(texture)) => gallery.push((name, texture)),
            None => {
                if let Some(missing) = missing.as_deref_mut() { missing.insert(name.to_owned()); }
            }
            _ => {}
        }
    }
    if gallery.is_empty() {
        return None;
    }
    // One card the width of the image (or gallery), with the file's actions under it.
    let available = ui.available_width() - 16.;
    let id = ui.make_persistent_id("artifact-gallery");
    let content_width = match gallery.as_slice() {
        [(_, texture)] => {
            let size = texture.size_vec2();
            size.x * (available / size.x).min(350. / size.y).min(1.)
        }
        _ => {
            let at = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(0).min(gallery.len() - 1);
            let wide = available >= 285.;
            let strip = if wide { 54. + 12. } else { 0. };
            let preview = (available - strip).min(640.);
            let size = gallery[at].1.size_vec2();
            let scaled = size.x * (preview / size.x).min(400. / size.y);
            if wide { scaled + strip } else { preview }
        }
    };
    let width = content_width.max(240.).min(available.max(0.));
    let mut selected = None;
    let click = egui::Frame::new().fill(raised()).corner_radius(10).inner_margin(8).show(ui, |ui| {
        ui.set_width(width);
        let shown = match gallery.as_slice() {
            [(name, texture)] => {
                let size = texture.size_vec2();
                let scale = (width / size.x).min(350. / size.y).min(1.);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Image::new((texture.id(), size * scale)).corner_radius(6).alt_text(*name));
                });
                *name
            }
            _ => gallery[artifact_gallery(ui, id, &gallery)].0,
        };
        ui.add_space(4.);
        ui.allocate_ui_with_layout(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| reply_files::rows(ui, shown, &files.files[shown], &mut selected, None),
        ).inner
    }).inner;
    // Images without edits to review only appear here, not again in the Files card.
    let names: Vec<String> = gallery.iter().map(|(name, _)| (*name).to_owned()).collect();
    files.shown.extend(names.into_iter().filter(|name| files.files[name.as_str()].edits.is_empty()));
    click
}

impl TranscriptRows {
    fn observe(&mut self, before: &crate::state::State, after: &crate::state::State) {
        if before.chat_id != after.chat_id {
            *self = Self::default();
            return;
        }
        let same_messages = before.history.shares_storage(&after.history);
        let same_turns = before.thread.turns.shares_storage(&after.thread.turns);
        if shared_history::Timeline::changed(before, after) {
            self.shared = shared_history::Timeline::build(after);
            self.heights.fill(None);
            self.block_heights.clear();
        }
        if !same_messages || !same_turns || before.thread.summary != after.thread.summary {
            self.context_estimate = None;
        }
        if self.heights.is_empty() { return; }
        if before.thread.project != after.thread.project {
            self.file_images.clear();
            self.file_metadata = None;
        }
        let known = after.history.unchanged_before(&before.history);
        let common = before.history.common_prefix(&after.history, known);
        if common < before.history.len() {
            self.file_images.retain(|name, _| attachments::slot(name).is_none_or(|(row, _)| row < common));
            self.file_metadata = None;
        }
        self.sent_images.retain_before(common, after.queue.iter().find(|q| q.origin.unwrap_or(after.chat_id) == after.chat_id).map(|q| q.id));
        let tool_results_changed = !before.thread.tool_results.shares_storage(&after.thread.tool_results);
        let controls_changed = before.thread.compactions != after.thread.compactions
            || before.thread.plan_notes != after.thread.plan_notes;
        let edits_changed = before.thread.edited_messages != after.thread.edited_messages;
        if same_messages && same_turns && !tool_results_changed && !controls_changed && !edits_changed {
            return;
        }
        let rail_from = after.thread.tool_results.unchanged_before(&before.thread.tool_results).min(common);
        self.rail.invalidate_from(rail_from);
        if after.history.len().saturating_sub(common) > TRANSCRIPT_BLOCK {
            self.file_images.clear();
            self.file_metadata = None;
        } else if !self.file_images.is_empty() {
            for name in after.thread.turns.range(common..).flat_map(|(_, turn)| &turn.files) {
                self.file_images.remove(name);
            }
        }
        let changed_length_or_text = common != before.history.len() || common != after.history.len();
        if changed_length_or_text {
            self.repeated.truncate(common);
            self.prepared_pages.retain(|page| (*page + 1) * TRANSCRIPT_BLOCK <= common);
            self.heights.truncate(common);
            self.estimates.truncate(common);
            self.markdown.retain(|index, _| *index < common);
        }
        // An append may extend a tool run or add a divider/paste to the preceding
        // prompt. Reuse only complete pages before that boundary. Compare ordered
        // indices once, since sync can also change an older turn during an append.
        if changed_length_or_text && !controls_changed && !edits_changed
            && (after.thread.turns.unchanged_before(&before.thread.turns) >= common
                || before.thread.turns.range(..common).eq(after.thread.turns.range(..common)))
            && (after.thread.tool_results.unchanged_before(&before.thread.tool_results) >= common
                || before.thread.tool_results.range(..common).eq(after.thread.tool_results.range(..common)))
        {
            let mut from = common.saturating_sub(1).min(self.groups.len());
            if let Some(Some(start)) = self.groups.get(from) {
                from = *start;
            }
            // A trailing run of standalone notes can turn into a group on append.
            while from > 0 && self.groups[from - 1].is_none() && before.thread.tool_results.contains(&(from - 1)) {
                from -= 1;
            }
            self.groups.truncate(from);
            self.block_heights.truncate(from / TRANSCRIPT_BLOCK);
            self.heights.truncate(from);
            self.markdown.retain(|index, _| *index < from);
            return;
        }
        if tool_results_changed
            || before.thread.turns.iter().filter(|(_, turn)| turn.has_step()).map(|(index, _)| index)
                .ne(after.thread.turns.iter().filter(|(_, turn)| turn.has_step()).map(|(index, _)| index)) {
            self.groups.clear();
            self.block_heights.clear();
        }
        if changed_length_or_text || controls_changed {
            self.groups.clear();
            self.block_heights.clear();
        }
        let mut speaker_changed = false;
        for (index, height) in self.heights.iter_mut().enumerate() {
            let turn_changed = !before.thread.turns.same_record(&after.thread.turns, index);
            if !speaker_changed && (turn_changed
                || before.thread.tool_results.contains(&index) != after.thread.tool_results.contains(&index))
                && transcript_speaker(before, index) != transcript_speaker(after, index)
            {
                speaker_changed = true;
                self.block_heights.clear();
            }
            if speaker_changed {
                *height = None;
            }
            if turn_changed
                || before.thread.edited_messages.contains(&index) != after.thread.edited_messages.contains(&index)
                || (after.history[index].is_user()
                    && !before.thread.turns.same_record(&after.thread.turns, index + 1)
                    && before.thread.turns.get(&(index + 1)).map(|turn| &turn.pastes)
                        != after.thread.turns.get(&(index + 1)).map(|turn| &turn.pastes))
            {
                *height = None;
                self.block_heights.clear();
                self.markdown.remove(&index);
                if let Some(turn) = after.thread.turns.get(&index) {
                    for file in &turn.files {
                        self.file_images.remove(file);
                    }
                }
            }
        }
    }

    fn open(&mut self, ui: &egui::Ui, state: &crate::state::State) {
        if self.chat != Some(state.chat_id) {
            *self = Self {
                chat: Some(state.chat_id),
                shared: shared_history::Timeline::build(state),
                prefetch_after: ui.input(|input| input.time) + 0.15,
                ..Self::default()
            };
        }
        self.rail.index(state);
    }

    fn begin(&mut self, ui: &egui::Ui, state: &crate::state::State,
        open_steps: &std::collections::HashSet<(u64, usize)>, jump: Option<usize>) {
        self.open(ui, state);
        let geometry = (ui.available_width(), ui.ctx().pixels_per_point(),
            egui::TextStyle::Body.resolve(ui.style()).size, state.preferences.nerd_stats,
            ui.visuals().dark_mode, accent());
        if self.geometry != Some(geometry) {
            self.geometry = Some(geometry);
            self.shared.resize();
            self.heights.clear();
            self.estimates.clear();
            self.prepared_pages.clear();
            self.block_heights.clear();
            self.markdown.clear();
        }
        self.heights.resize(state.history.len(), None);
        if let Some(pending) = &self.file_metadata {
            match pending.try_recv() {
                Ok(files) => {
                    for (name, image) in files {
                        if self.file_images.len() >= 32 {
                            self.file_images.retain(|_, image| image.is_some());
                            if self.file_images.len() >= 32
                                && let Some(old) = self.file_images.keys().next().cloned()
                            {
                                self.file_images.remove(&old);
                            }
                        }
                        self.file_images.insert(name.clone(), image.map(|pixels| {
                            ui.ctx().load_texture(name, pixels, egui::TextureOptions::LINEAR)
                        }));
                    }
                    self.file_metadata = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.file_metadata = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.repeated.resize(state.history.len(), false);
        if self.groups.len() != state.history.len() {
            extend_step_groups(state, &mut self.groups);
        }
        if !open_steps.is_empty() || !self.expanded_groups.is_empty() {
            let expanded = open_steps.iter().filter_map(|&(chat, start)| (chat == state.chat_id).then_some(start)).collect();
            if self.expanded_groups != expanded {
                self.expanded_groups = expanded;
                self.block_heights.clear();
            }
        }
        // Older rows get cheap placeholders until the viewport approaches their page.
        let (width, _, font, ..) = geometry;
        for row in self.estimates.len()..state.history.len() {
            let message = &state.history[row];
            let width = if message.is_user() { width * 0.85 } else { width };
            let columns = ((width - 28.) / (font * 0.54)).max(8.) as usize;
            self.estimates.push(48. + (1 + message.body_len() / columns) as f32 * (font + 4.));
        }
        if let Some(last) = state.history.len().checked_sub(1) {
            let newest = last / TRANSCRIPT_BLOCK;
            self.prepare_page(state, newest, width, font, ui.spacing().item_spacing.y);
            // Resolve the landing page and its leading buffer before computing
            // the jump offset. Prefetching them later would move the target.
            if let Some(row) = jump.filter(|row| *row <= last) {
                let page = row / TRANSCRIPT_BLOCK;
                for p in page.saturating_sub(1)..=page {
                    self.prepare_page(state, p, width, font, ui.spacing().item_spacing.y);
                }
            }
            let next = self.prefetch_page.or_else(|| newest.checked_sub(1));
            if let Some(page) = next.filter(|page| !self.prepared_pages.contains(page)) {
                let delay = self.prefetch_after - ui.input(|input| input.time);
                if delay > 0. {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(delay));
                } else {
                    self.prepare_page(state, page, width, font, ui.spacing().item_spacing.y);
                }
            }
        }
        // The final row may have a Continue goal button. Keep it on the individual row path.
        let blocks = state.history.len().saturating_sub(1) / TRANSCRIPT_BLOCK;
        self.block_heights.truncate(blocks);
        for block in self.block_heights.pages.len()..blocks {
            self.block_heights.push(self.page_height(state, block, ui.spacing().item_spacing.y));
        }
    }

    fn page_height(&self, state: &crate::state::State, page: usize, gap: f32) -> Option<f32> {
        use egui::emath::GuiRounding as _;
        let start = page * TRANSCRIPT_BLOCK;
        let end = start + TRANSCRIPT_BLOCK;
        let thread = &state.thread;
        if thread.compactions.range(start..end).next().is_some()
            || thread.plan_notes.range(start..end).next().is_some()
            // A model divider can sit on the user prompt immediately before its turn.
            || thread.turns.range(start..=end).any(|(_, t)| t.has_divider())
            || thread.tool_results.range(start..end).any(|&i| self.groups[i].is_none())
        {
            return None;
        }
        let mut total = 0.;
        for i in start..end {
            let mut estimate = self.estimates[i];
            if let Some(group) = self.groups[i] {
                if self.expanded_groups.contains(&group) { return None; }
                let progress = visible_folded_progress(state, i);
                if group == i {
                    estimate = folded_height(gap, progress, estimate);
                } else if !progress {
                    continue;
                }
            }
            total += self.heights[i].unwrap_or(estimate).round_ui();
        }
        Some(total)
    }

    fn prepare_page(&mut self, state: &crate::state::State, page: usize, width: f32, font: f32, gap: f32) {
        if !self.prepared_pages.insert(page) { return; }
        let start = page * TRANSCRIPT_BLOCK;
        let end = (start + TRANSCRIPT_BLOCK).min(state.history.len());
        for index in start..end {
            let message = &state.history[index];
            // Bound the work on rows with large tool output or attached text.
            let content = &message.content;
            self.repeated[index] = message.role == "assistant" && (61..=16_384).contains(&content.len())
                && (start.saturating_sub(TRANSCRIPT_BLOCK)..index).any(|row| {
                    let m = &state.history[row];
                    m.body_len() == content.len() && m.progress() && m.content.trim() == content.trim()
                });
            let width = if message.role == "user" { width * 0.85 } else { width };
            let columns = ((width - 28.) / (font * 0.54)).max(8.) as usize;
            let mut prefix = content.len().min(16_384);
            while !content.is_char_boundary(prefix) { prefix -= 1; }
            let lines = if self.repeated[index] { 1 } else {
                (content[..prefix].lines().map(|line| 1 + line.len() / columns).sum::<usize>()
                    + (content.len() - prefix) / columns).max(1)
            };
            self.estimates[index] = 48. + lines as f32 * (font + 4.);
        }
        if page < self.block_heights.pages.len() {
            self.block_heights.set(page, self.page_height(state, page, gap));
        }
    }

    fn prefetch_near(&mut self, ui: &egui::Ui, first: usize) {
        let visible = first / TRANSCRIPT_BLOCK;
        let next = if !self.prepared_pages.contains(&visible) {
            Some(visible)
        } else {
            visible.checked_sub(1).filter(|page| !self.prepared_pages.contains(page))
        };
        if let Some(next) = next {
            self.prefetch_page = Some(next);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    fn load_artifact_thumbnails(&mut self, ui: &egui::Ui, workspace: &Path, state: &crate::state::State,
        names: std::collections::BTreeSet<String>) {
        if names.is_empty() || self.file_metadata.is_some() { return; }
        let (tx, rx) = std::sync::mpsc::channel();
        let workspace = workspace.to_owned();
        let project = state.thread.project.clone();
        let chat = state.chat_id;
        let ctx = ui.ctx().clone();
        let names: Vec<_> = names.into_iter().take(32).map(|name| {
            let attachment = attachments::slot(&name).and_then(|(row, index)| {
                let message = state.history.get(row)?;
                if message.role != "user" || state.thread.tool_results.contains(&row) { return None; }
                let data = message.images.get(index)?;
                (data.len() <= MAX_IMAGE.div_ceil(3)*4).then(|| data.clone())
            });
            (name, attachment)
        }).collect();
        std::thread::spawn(move || {
            let root = crate::threads::files_root(&workspace, project.as_deref());
            let files = names.into_iter().map(|(name, attachment)| {
                let image = if attachments::slot(&name).is_some() {
                    attachment.as_deref().and_then(attachments::reply_image)
                } else {
                    crate::artifacts::existing_file(&root, chat, &name).ok()
                        .and_then(|path| artifact_thumbnail(&path, std::fs::metadata(&path).ok()?.len()))
                };
                (name, image)
            }).collect();
            if tx.send(files).is_ok() { ctx.request_repaint(); }
        });
        self.file_metadata = Some(rx);
    }

    fn skip(ui: &mut egui::Ui, height: f32) -> bool {
        Self::skip_rows(ui, height, 1)
    }

    fn skip_rows(ui: &mut egui::Ui, height: f32, rows: usize) -> bool {
        let top = ui.cursor().top();
        let clip = ui.clip_rect();
        // Keep a buffer in both directions so a scroll gesture has rows ready to paint.
        if top + height < clip.top() - 160. || top > clip.bottom() + 160. {
            ui.add_space(height);
            ui.skip_ahead_auto_ids(rows);
            return true;
        }
        false
    }
}

// Keep the latest update while a run is waiting for a result or its final
// answer. Use the same rule in the paged height index and in the renderer.
fn visible_folded_progress(state: &crate::state::State, index: usize) -> bool {
    let remaining = state.history.len() - index - 1;
    (remaining == 0 || (remaining == 1 && state.thread.tool_results.contains(&(index + 1))))
        && state.history[index].progress()
}

fn folded_height(gap: f32, progress: bool, estimate: f32) -> f32 {
    TOOL_GROUP_TOP_GAP + TOOL_GROUP_HEADER_HEIGHT + TOOL_GROUP_BOTTOM_PADDING + gap
        + if progress { estimate } else { 0. }
}

fn record_row_height(heights: &mut [Option<f32>], blocks: &mut transcript_heights::Heights,
    index: usize, estimate: f32, height: Option<f32>) {
    use egui::emath::GuiRounding as _;
    let page = index / TRANSCRIPT_BLOCK;
    if let Some(&Some(total)) = blocks.pages.get(page) {
        let delta = height.unwrap_or(estimate).round_ui() - heights[index].unwrap_or(estimate).round_ui();
        blocks.set(page, Some(total + delta));
    }
    heights[index] = height;
}

fn extend_step_groups(state: &crate::state::State, groups: &mut Vec<Option<usize>>) {
    let from = groups.len();
    let end = state.history.len();
    groups.resize(end, None);
    let mut turns = state.thread.turns.range(from..).peekable();
    let mut results = state.thread.tool_results.range(from..).peekable();
    let mut start = from;
    let mut has_call = false;
    for i in from..end {
        let turn = turns.next_if(|&(&index, _)| index == i);
        let result = results.next_if(|&&index| index == i);
        if state.history[i].is_user() {
            if result.is_some() { continue; }
        } else if turn.is_some_and(|(_, t)| t.has_step()) {
            has_call = true;
            continue;
        }
        // A run of standalone Spindle notes stays visible until it contains a call.
        if has_call { groups[start..i].fill(Some(start)); }
        start = i + 1;
        has_call = false;
    }
    if has_call { groups[start..end].fill(Some(start)); }
}

/// Draw the box behind a group of tool steps, from `top` down to here.
fn close_group_box(ui: &mut egui::Ui, slot: egui::layers::ShapeIdx, top: f32) {
    ui.add_space(TOOL_GROUP_BOTTOM_PADDING);
    // The cursor includes the gap before the next widget, outside the card.
    let bottom = ui.cursor().top() - ui.spacing().item_spacing.y;
    let x = ui.max_rect().x_range();
    let rect = egui::Rect::from_x_y_ranges(x, top..=bottom);
    ui.painter().set(
        slot,
        egui::epaint::RectShape::new(
            rect,
            10.,
            raised(),
            egui::Stroke::new(1_f32, line()),
            egui::StrokeKind::Inside,
        ),
    );
}

fn find_scrolled_steps(ui: &egui::Ui, group: &mut Option<(usize, f32)>, top: f32, start: usize) {
    let edge = ui.clip_rect().top();
    if top + 32. < edge && ui.cursor().top() > edge + 32. {
        *group = Some((start, top));
    }
}

fn transcript_button(ui: &mut egui::Ui, id: &'static str, top_right: egui::Pos2, label: &str, width: f32) -> bool {
    let rect = egui::Rect::from_min_size(top_right - egui::vec2(width, 0.), egui::vec2(width, 32.));
    let mut button = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    button.add_sized(rect.size(), egui::Button::new(label).fill(raised())).clicked()
}

/// The folded line for a run of tool steps. Returns true when clicked.
fn steps_header(
    ui: &mut egui::Ui,
    state: &crate::state::State,
    groups: &[Option<usize>],
    start: usize,
    open: bool,
    working: bool,
    pending: Option<&str>,
) -> bool {
    let steps: Vec<_> = groups[start..].iter().take_while(|g| **g == Some(start))
        .enumerate()
        .filter_map(|(i, _)| tool_activity::at(state, start + i).map(|turn| (start + i, turn)))
        .collect();
    let failed = steps
        .iter()
        .filter(|(index, turn)| tool_activity::step_failed(state, *index, turn, pending))
        .count();
    let mut names: Vec<&str> = vec![];
    for (_, turn) in &steps {
        let title = tool_activity::title(turn);
        if !names.contains(&title) {
            names.push(title);
        }
    }
    let shown: Vec<String> = names
        .iter()
        .take(3)
        .map(|s| s.chars().take(40).collect())
        .collect();
    let color = if working { accent() } else if failed > 0 { ui.visuals().warn_fg_color } else { muted() };
    let issues = if failed > 0 { format!(" · {failed} failed") } else { String::new() };
    let text = if working {
        let latest = steps.last().map(|(_, turn)| format!("{} · {}", tool_activity::title(turn), tool_activity::status(turn))).unwrap_or_default();
        format!("Working · step {}{issues} · {latest}", steps.len())
    } else {
        let mut text = format!("Worked · {} step{}{issues} · {}", steps.len(),
            if steps.len() == 1 { "" } else { "s" }, shown.join(", "));
        if names.len() > 3 {
            text.push_str(&format!(", +{} more", names.len() - 3));
        }
        text
    };
    let id = ui.make_persistent_id(("work-steps", state.chat_id, start));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TOOL_GROUP_HEADER_HEIGHT), egui::Sense::hover());
    let mut row = ui.new_child(egui::UiBuilder::new()
        .max_rect(rect.shrink2(egui::vec2(10., 0.)))
        .layout(egui::Layout::left_to_right(egui::Align::Center)));
    if working {
        row.add(egui::Spinner::new().size(13.).color(color));
    } else {
        symbol(&mut row, Icon::Tool, color);
    }
    disclosure(&mut row, open, color);
    row.add(egui::Label::new(Text::new(&text).size(13.).color(color)).truncate().selectable(false));
    let action = ui.interact(rect, id, egui::Sense::click());
    action.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
    action
        .on_hover_text(if open { "Hide activity" } else { "Show tools, results and progress updates" })
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// A small open/closed triangle, drawn (some fonts lack ▸ and ▾).
fn disclosure(ui: &mut egui::Ui, open: bool, color: Color) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10., 10.), egui::Sense::hover());
    let c = rect.center();
    let points = if open {
        vec![
            c + egui::vec2(-4., -2.),
            c + egui::vec2(4., -2.),
            c + egui::vec2(0., 3.),
        ]
    } else {
        vec![
            c + egui::vec2(-2., -4.),
            c + egui::vec2(3., 0.),
            c + egui::vec2(-2., 4.),
        ]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        color,
        egui::Stroke::NONE,
    ));
}

/// A line in the conversation where earlier messages were compacted for the model.
fn compaction_divider(ui: &mut egui::Ui, exchanges: usize) {
    ui.add_space(10.);
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 360.).max(40.) / 2.;
        let (r, _) = ui.allocate_exact_size(egui::vec2(w, 1.), egui::Sense::hover());
        ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1_f32, muted()));
        ui.label(
            Text::new(format!(
                "Compacted · the model now sees a summary of the first {exchanges} exchange{}",
                if exchanges == 1 { "" } else { "s" }
            ))
            .size(12.)
            .color(muted()),
        )
        .on_hover_text("To fit the model's context window, earlier messages are sent as a short summary. Everything is still here for you, and the model can be asked about it.");
        let (r, _) = ui.allocate_exact_size(egui::vec2(w, 1.), egui::Sense::hover());
        ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1_f32, muted()));
    });
}

fn message_row(ui: &mut egui::Ui, user: bool, contents: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    let inset = (width * 0.10).clamp(12., 84.);
    let row_width = if user {
        (width - inset).min(680.)
    } else {
        width - inset * 0.55
    };
    let align = if user {
        egui::Align::RIGHT
    } else {
        egui::Align::LEFT
    };
    ui.with_layout(egui::Layout::top_down(align), |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(row_width.max(1.), 0.),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                let frame = if user {
                    egui::Frame::new()
                        .fill(raised())
                        .corner_radius(12)
                        .inner_margin(12)
                } else {
                    egui::Frame::new()
                };
                frame.show(ui, |ui| {
                    ui.set_min_width((row_width - if user { 24. } else { 0. }).max(1.));
                    if !user {
                        ui.spacing_mut().item_spacing.y = 3.;
                    }
                    contents(ui);
                });
            },
        );
    });
    if user {
        ui.add_space(8.);
    }
}

fn pending_user_message(ui: &mut egui::Ui, label: &str, text: &str) {
    message_row(ui, true, |ui| {
        ui.strong(label);
        ui.add(egui::Label::new(text).wrap());
    });
}

fn composer_enter(input: &mut egui::InputState, active: bool, plain: bool, prefs: &crate::state::Preferences) -> Option<bool> {
    if input.modifiers.shift || input.modifiers.alt { return None; }
    let modified = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter);
    if !modified && (!(active || prefs.enter_sends) || !input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
        return None;
    }
    Some(active && plain && modified != prefs.enter_steers)
}

fn typing_into_chat(ui: &egui::Ui, composer: egui::Id) -> bool {
    let typing = ui.input(|i| {
        i.focused
            && i.events.iter().any(|event| match event {
                egui::Event::Text(text) => !text.trim().is_empty(),
                egui::Event::Paste(text) => !text.is_empty(),
                _ => false,
            })
    });
    if !typing {
        return false;
    }
    let focused = ui.memory(|m| m.focused());
    if focused
        .is_some_and(|id| id == composer || egui::TextEdit::load_state(ui.ctx(), id).is_some())
    {
        return false;
    }
    // Typing after using a message action or clicking the transcript starts a follow-up.
    // Let popups, settings, and other editors keep their own keyboard input.
    ui.memory(|m| {
        !m.any_popup_open()
            && !m
                .areas()
                .visible_layer_ids()
                .iter()
                .any(|l| matches!(l.order, egui::Order::Middle | egui::Order::Foreground))
    })
}

impl Desktop {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        root: PathBuf,
        tx: UnboundedSender<String>,
        rx: Receiver<View>,
        preview: tokio::sync::watch::Receiver<crate::ollama::ReplyPreview>,
        initial_accent: Accent,
    ) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        #[cfg(windows)]
        caption(cc, false);
        let heading_font = fonts::install(&cc.egui_ctx);
        apply_style(&cc.egui_ctx, false, 16);
        let mut view = View::default();
        view.state.preferences.accent = initial_accent;
        Self {
            message_editors: Default::default(),
            paste_drafts: Default::default(),
            attachment_picker: Default::default(),
            submissions: Default::default(),
            android_ime: Default::default(),
            threads: Default::default(),
            drafts_by_thread: Default::default(),
            generating: None,
            tasks: Default::default(),
            bobbins: Default::default(),
            reader: Default::default(),
            transcript: Default::default(),
            build_files: Vec::new(),
            build_scan: Default::default(),
            reader_scan: Default::default(),
            images: Default::default(),
            stories: Default::default(),
            voice: Default::default(),
            sync_form: Default::default(),
            drawer: false,
            drawer_at: None,
            settings_return: Page::Chat,
            #[cfg(target_os = "android")]
            handles_system_back: false,
            reported_view: None,
            opening_thread: None,
            main_helper: None,
            helper_quotes: Default::default(),
            analytics: Default::default(),
            usage_page: Default::default(),
            connected: Default::default(),
            ollama_address: None,
            ollama_key: String::new(),
            privacy_form: Default::default(),
            tray: None,
            tray_retry: None,
            shutdown: Default::default(),
            #[cfg(not(target_os = "android"))]
            window_mode: None,
            voice_form: Default::default(),
            projects: Default::default(),
            image_task: None,
            rx,
            preview,
            tx,
            root,
            view,
            supervisor: Default::default(),
            page: Page::Chat,
            draft: String::new(),
            notice: "Connecting to Ollama…".into(),
            focus: !cfg!(target_os = "android"),
            details: false,
            help: false,
            command_index: 0,
            commands_dismissed: String::new(),
            swarm: false,
            swarm_members: ["Analyst", "Reviewer"].into_iter().enumerate().map(|(i, role)| crate::state::MemberSpec {
                role: role.into(), badge: Some(crate::state::HelperBadge::numbered(i)), ..Default::default()
            }).collect(),
            assignment: String::new(),
            heading_font,
            logo: SpindleLogo::new(&cc.egui_ctx, initial_accent),
            applied_light: None,
            search: String::new(),
            favorites_only: false,
            select_focus: false,
            requested_composer_menu: None,
            project_execution: None,
            image_drafts: vec![],
            images_by_thread: Default::default(),
            share_pending: false,
            provider_kind: Default::default(),
            settings_nav: Default::default(),
            factory: Default::default(),
            shortcuts: Default::default(),
            archive: Default::default(),
            browser_setup: Default::default(),
            app_control_manage: false,
            app_control_results: Vec::new(),
            #[cfg(target_os = "linux")]
            app_control_check: None,
            #[cfg(target_os = "linux")]
            app_control_setup: String::new(),
            #[cfg(any(windows, target_os = "linux", target_os = "android"))]
            updates: Default::default(),
            connector_setup: Default::default(),
            plugin_detail: None,
            local_servers: Default::default(),
            browser_path_draft: None,
            web_country_draft: None,
            web_location_probe: None,
            pending_copy: None,
            work_started: None,
            open_steps: Default::default(),
            overview: None,
            worklist_ui: Default::default(),
            draft_ui: Default::default(),
            focus_mode: None,
            transcript_scroll_to: None,
            run_result: None,
            review_approval_in: None,
            toast: None,
            chat_selection: Default::default(),
            zoom_changed: None,
            discarding: false,
            sidebar_sent: None,
            sidebar_tab: sidebar::Tab::default(),
            sidebar_reorder: None,
            collections: Default::default(),
            plan: Default::default(),
            notebook: Default::default(),
            chat_search: Default::default(),
            recovery: None,
            diagnostic_models: false,
            reviewing: None,
            failure_review: None,
            memory: Default::default(),
            git: Default::default(),
            components: Default::default(),
            model_query: String::new(),
            model_provider: None,
            tuning_editor: None,
            provider_setup: Default::default(),
            connection: Connection::default(),
            #[cfg(not(target_os = "android"))]
            keepass: Default::default(),
            #[cfg(not(target_os = "android"))]
            optional_tools: Default::default(),
            remove_provider: None,
            settings_feedback: String::new(),
            builder: false,
            skill_name: String::new(),
            skill_brief: String::new(),
        }
    }

    /// Ctrl+Scroll (and egui's Ctrl+Plus/Minus) zooms the whole window; Ctrl+0 resets. The
    /// level is saved once it settles.
    fn zoom(&mut self, ctx: &egui::Context) {
        let delta = ctx.input(|i| i.zoom_delta());
        let reset = self.take_hotkey(ctx, Hotkey::ZoomReset);
        // egui also implements Ctrl+0. Suppress its fallback when reassigned.
        if !reset {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num0));
        }
        let before = ctx.zoom_factor();
        let after = if reset {
            1.0
        } else {
            (before * delta).clamp(0.6, 2.5)
        };
        if (after - before).abs() > 0.001 {
            ctx.set_zoom_factor(after);
            self.zoom_changed = Some(std::time::Instant::now());
        } else if (ctx.zoom_factor() * 100.).round() as u16 != self.view.state.preferences.zoom {
            self.zoom_changed
                .get_or_insert_with(std::time::Instant::now);
        }
        if let Some(at) = self.zoom_changed {
            if at.elapsed() >= std::time::Duration::from_millis(600) {
                self.zoom_changed = None;
                let percent = (ctx.zoom_factor() * 100.).round() as u16;
                if percent != self.view.state.preferences.zoom {
                    let mut prefs = self.view.state.preferences.clone();
                    prefs.zoom = percent;
                    self.view.state.preferences.zoom = percent;
                    self.send(format!(
                        "/preferences {}",
                        serde_json::to_string(&prefs).expect("Serializable preferences")
                    ));
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(650));
            }
        }
    }

    fn send(&mut self, text: impl Into<String>) {
        let text = text.into();
        if let Some(id) = text.strip_prefix("/open ").and_then(|id| id.parse().ok()) {
            self.opening_thread = Some((id, std::time::Instant::now()));
        }
        self.dispatch(text, None);
    }

    fn report_view(&mut self, chat: Option<u64>) {
        if self.reported_view != chat {
            self.reported_view = chat;
            let _ = self.tx.send(format!("/view-thread {}", serde_json::json!(chat)));
        }
    }

    fn dispatch(&mut self, mut text: String, receipt: Option<u64>) -> submission::Dispatch {
        use submission::Dispatch;
        // Commands are case-insensitive: lower-case the command word, keep its arguments.
        if text.trim_start().starts_with('/') {
            let start = text.len() - text.trim_start().len();
            let end = text[start..]
                .find(char::is_whitespace)
                .map_or(text.len(), |i| start + i);
            let word = text[start..end].to_lowercase();
            text.replace_range(start..end, &word);
        }
        if text.trim() == "/copy" {
            let state = &self.view.state;
            let title = state.thread.label(&state.history);
            self.pending_copy = Some(crate::threads::transcript(&title, &state.history));
            self.notice = "Conversation copied as Markdown".into();
            return Dispatch::Handled;
        }
        if text.trim() == "/import-chat" {
            self.open_import_settings();
            return Dispatch::Handled;
        }
        if text.trim() == "/new"
            || text.trim().starts_with("/new-in ")
            || (!text.trim_start().starts_with('/') && self.view.state.history.is_empty())
        {
            self.threads.archived = false;
            if text.trim() == "/new" {
                self.sidebar_tab = sidebar::Tab::Chats;
            } else if text.trim().starts_with("/new-in ") {
                self.sidebar_tab = sidebar::Tab::Projects;
            }
        }
        if let Some(arg) = text.trim().strip_prefix("/preview ") {
            let chat = self.view.state.chat_id;
            let root = self.view.state.files_root(&self.root, chat);
            let result = crate::state::project_path(&root, arg.trim()).or_else(|_| {
                crate::artifacts::folder(&root, chat).and_then(|folder| crate::state::project_path(&folder, arg.trim()))
            });
            match result {
                Ok(path) if path.is_file() && crate::documents::readable(&path.to_string_lossy()) => {
                    self.reader.load(path);
                    self.page = Page::Chat;
                }
                Ok(_) => {
                    self.notice = "Choose a document or HTML file".into();
                    return Dispatch::Rejected;
                }
                Err(e) => {
                    self.notice = e.to_string();
                    return Dispatch::Rejected;
                }
            }
            return Dispatch::Handled;
        }
        match text.trim() {
            "/run-on" => {
                self.requested_composer_menu = Some(settings::ComposerMenu::RunOn);
                self.page = Page::Chat;
                return Dispatch::Handled;
            }
            "/model" => {
                self.show_models();
                self.page = Page::Chat;
                return Dispatch::Handled;
            }
            "/open" => {
                self.reader.pick(&self.root);
                return Dispatch::Handled;
            }
            "/share" => {
                self.share_pending = true;
                return Dispatch::Handled;
            }
            "/rename" | "/settings" => {
                self.edit_thread(self.view.state.chat_id);
                return Dispatch::Handled;
            }
            "/fork" => {
                let id = self.view.state.chat_id;
                self.page = Page::Chat;
                return self.dispatch_engine(format!(
                    "/thread {id} {}",
                    serde_json::to_string(&crate::threads::Action::Branch)
                        .expect("Serializable thread action")
                ), receipt);
            }
            "/init" => {
                match self.view.state.thread.project.clone() {
                    Some(path) => self.project_menu(&path, project_view::ProjectMenu::Instructions),
                    None => self.projects.start_create(),
                }
                return Dispatch::Handled;
            }
            "/undo" => {
                if let Some(last) = self
                    .view
                    .state
                    .history
                    .iter()
                    .rev()
                    .find(|m| m.role == "user")
                {
                    if !self.view.working_in(self.view.state.chat_id) {
                        self.draft = last.content.clone();
                        self.focus = true;
                    }
                }
            }
            _ => {}
        }
        if text.trim() == "/usage" && self.page == Page::Chat {
            self.requested_composer_menu = Some(settings::ComposerMenu::Usage);
        }
        if matches!(text.trim(), "/automation" | "/runs") {
            self.page = Page::Automations;
            self.tasks.tab = if text.trim() == "/runs" { 3 } else { 0 };
            return Dispatch::Handled;
        }
        if let Some(scene) = text.trim().strip_prefix("/story")
            && (scene.is_empty() || scene.starts_with(char::is_whitespace))
        {
            self.page = Page::Chat;
            self.drawer = false;
            self.stories.open(&self.root, self.view.state.chat_id, scene);
            return Dispatch::Handled;
        }
        if text.trim() == "/bobbins" {
            self.sidebar_tab = sidebar::Tab::Bobbins;
            self.page = Page::Bobbins;
            self.drawer = false;
            return Dispatch::Handled;
        }
        if text.trim() == "/read" {
            self.reader.open = true;
            return Dispatch::Handled;
        }
        if let Some(args) = text.trim().strip_prefix("/read ") {
            match crate::documents::read_request(args).and_then(|(index, path)| {
                Ok((index, crate::state::project_path(&self.root, path)?))
            }) {
                Ok((index, path)) => {
                    self.reader.load(path);
                    self.reader.index = index;
                }
                Err(e) => {
                    self.notice = format!("Reader: {e:#}");
                    return Dispatch::Rejected;
                }
            }
            return Dispatch::Handled;
        }
        self.dispatch_engine(text, receipt)
    }

    fn dispatch_engine(&mut self, text: String, receipt: Option<u64>) -> submission::Dispatch {
        use submission::Dispatch;
        let text = match receipt {
            Some(id) => format!("/ui-submit {id} {} {text}", self.view.state.chat_id),
            None => text,
        };
        if self.tx.send(text).is_err() {
            self.notice = "Session engine stopped. Reopen the workspace.".into();
            Dispatch::Rejected
        } else {
            Dispatch::Sent
        }
    }

    fn compose(&mut self, prefix: &str) {
        self.page = Page::Chat;
        self.draft = prefix.into();
        self.focus = true;
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar_reorder = None;
        let mut prefs = self.view.state.preferences.clone();
        prefs.compact_sidebar = !prefs.compact_sidebar;
        self.send(format!(
            "/preferences {}",
            serde_json::to_string(&prefs).unwrap()
        ));
    }
    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        let drawer = narrow(ctx);
        let compact = self.view.state.preferences.compact_sidebar && !drawer;
        let screen = ctx.screen_rect().width();
        let (min, max) = sidebar_range(screen);
        let saved = self
            .view
            .state
            .preferences
            .sidebar_width
            .map(f32::from)
            .unwrap_or(if screen < 850. { 184. } else { 220. })
            .clamp(min, max);
        let side = if drawer {
            egui::SidePanel::left("workspace-drawer")
                .exact_width(screen)
                .resizable(false)
                .show_separator_line(false)
        } else if compact {
            egui::SidePanel::left("workspace-compact")
                .exact_width(60.)
                .resizable(false)
        } else {
            egui::SidePanel::left("workspace")
                .default_width(saved)
                .width_range(min..=max)
                .resizable(true)
                .show_separator_line(true)
        };
        let shown = side
            .frame(
                egui::Frame::new()
                    .fill(panel())
                    .inner_margin(if compact { 8 } else { 14 }),
            )
            .show(ctx, |ui| {
                self.sidebar_header(ui, compact, drawer);
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    let icon_only = compact || ui.available_width() < 175.;
                    if compact {
                        // Center the sync button in the narrow rail.
                        ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                            self.sync_indicator(ui, true);
                        });
                    }
                    ui.horizontal(|ui| {
                        if control(
                            ui,
                            Icon::Settings,
                            if compact { "" } else { "Settings" },
                            egui::vec2(if compact { 38. } else { 89. }, 32.),
                            self.page == Page::Settings,
                        )
                        .on_hover_text(self.hint(Hotkey::Settings, "Settings"))
                        .clicked()
                        {
                            self.open_settings();
                            self.settings_nav.index = true;
                        }
                        if !compact {
                            // With nerd stats on, the build in use, so it's clear which one is running.
                            // The version and the sync status share the row: with the version
                            // shown, sync is its icon (its status is on hover), so they never overlap.
                            let nerd = self.view.state.preferences.nerd_stats;
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                self.sync_indicator(ui, icon_only || nerd);
                                if nerd {
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.add(egui::Label::new(Text::new(build_label()).size(11.).color(muted())).selectable(false).truncate())
                                            .on_hover_text(format!("Spindle {}", crate::version()));
                                    });
                                }
                            });
                        }
                    });
                    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
                    self.sidebar_update(ui, compact);
                    ui.separator();
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        self.sidebar_navigation(ui, compact);
                    });
                });
            });
        if !compact && !drawer {
            let rect = shown.response.rect;
            let width = rect.width().round();
            let divider = egui::Id::new("workspace").with("__resize");
            let grip = egui::Rect::from_center_size(egui::pos2(rect.right() - 2., rect.center().y), egui::vec2(3., 28.));
            let response = ctx.read_response(divider).map(|response| response.on_hover_text("Drag to resize the sidebar"));
            let color = if response.as_ref().is_some_and(|r| r.hovered() || r.dragged()) { accent() } else { muted() };
            ctx.layer_painter(shown.response.layer_id).rect_filled(grip, 2., color);
            if self.sidebar_sent == self.view.state.preferences.sidebar_width {
                self.sidebar_sent = None;
            }
            let desired = self.sidebar_sent.map(f32::from).unwrap_or(saved);
            let settled = response.is_some_and(|r| r.drag_stopped()) && self.zoom_changed.is_none();
            if settled && (width - desired).abs() >= 1. {
                self.sidebar_sent = Some(width as u16);
                let mut prefs = self.view.state.preferences.clone();
                prefs.sidebar_width = Some(width as u16);
                self.send(format!(
                    "/preferences {}",
                    serde_json::to_string(&prefs).expect("Serializable preferences")
                ));
            }
        }
    }

    fn header(&mut self, ctx: &egui::Context) {
        let phone = narrow(ctx);
        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(surface())
                    .inner_margin(if phone { 8 } else { 16 }),
            )
            .show(ctx, |ui| {
                ui.set_max_height(34.);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let compact = phone || ui.available_width() < 760.;
                    let title = match self.page {
                        Page::Chat => self.view.state.thread.label(&self.view.state.history),
                        Page::Subagent => "Subagent conversation",
                        Page::Queue => "Work queue",
                        Page::Automations => "Automations",
                        Page::Usage => "Usage details",
                        Page::Connected => "Connected chats",
                        Page::Notes => "Notes",
                        Page::Bobbins => "Bobbins",
                        Page::ChatSearch => "Search chats",
                        Page::Archive => "Archive",
                        Page::Attention => "Needs attention",
                        Page::Settings => "Settings",
                        Page::Projects => "Projects",
                        Page::Project => self.projects.home_title(),
                    }.to_owned();
                    let label = |s: &'static str| if compact { "" } else { s };
                    if self.page == Page::Chat && small(ui,Icon::Shield,"Trust and activity · Supervise this task") {
                        self.supervisor.open(&self.view.state,&self.draft);
                    }
                    if self.page == Page::Chat
                        && self.connected.source_button(ui, &self.view.state, &self.tx, compact)
                    {
                        self.navigate_to(Page::Connected);
                    }
                        if (!mobile_navigation(ctx) || self.page != Page::Settings) && control(
                            ui,
                            Icon::Reader,
                            label("Panel"),
                            egui::vec2(if compact { 34. } else { 84. }, 30.),
                            self.reader.open,
                        )
                        .on_hover_text("Show the side panel: viewer, files, library, browser and plan")
                        .clicked()
                        {
                            if self.reader.showing_plan() {
                                chat_layout::dismiss_plan(ctx, self.view.state.chat_id);
                            }
                            self.reader.open = !self.reader.open;
                        }
                        if self.page == Page::Chat && small(ui, Icon::More, "Conversation settings")
                        {
                            self.edit_thread(self.view.state.chat_id);
                        }
                        if self.page != Page::Chat && small(ui, Icon::Clock, "Session details") {
                            self.details = true;
                        }
                    if phone {
                        let waiting = crate::attention::waiting(&self.view).len() + self.bobbin_alerts().len();
                        if waiting > 0 && small(ui, Icon::Shield, &format!("Needs attention · {waiting}")) {
                            self.navigate_to(Page::Attention);
                        }
                    }
                    // Give the title exactly the space left over after the actions.
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if mobile_navigation(ctx) && self.page != Page::Chat && !self.has_detail_panel()
                            && small(ui, Icon::Back, "Back to workspace")
                        {
                            self.go_back(ctx);
                        }
                        if phone {
                            if control(ui, Icon::Sidebar, "", egui::vec2(40., 34.), false)
                                .on_hover_text("Chats, projects and settings")
                                .clicked()
                            {
                                self.drawer = true;
                            }
                        } else if ui.available_width() >= 220. {
                            symbol(ui, Icon::Folder, muted());
                            let folder = self.root.file_name().unwrap_or_default().to_string_lossy();
                            ui.add_sized(
                                [ui.available_width().min(120.) * 0.9, 30.],
                                egui::Label::new(Text::new(folder).size(14.).color(muted()))
                                    .truncate(),
                            )
                            .on_hover_text(self.root.display().to_string());
                            ui.label(Text::new("/").color(line()));
                        }
                        ui.add_sized(
                            [ui.available_width().max(0.), 30.],
                            egui::Label::new(Text::new(&title).size(14.))
                                .halign(egui::Align::LEFT)
                                .truncate(),
                        )
                        .on_hover_text(&title);
                    });
                });
            });
    }

    fn composer(&mut self, ctx: &egui::Context, lane: egui::Rangef) {
        let compact = self.compact_composer(lane.span());
        egui::TopBottomPanel::bottom("composer")
            .min_height(0.)
            .frame(egui::Frame::new().fill(surface()).inner_margin(egui::Margin::symmetric(chat_layout::margin(ctx), if compact { 8 } else { 16 })))
            .show(ctx, |ui| chat_layout::column(ui, lane, |ui| self.composer_contents(ui)));
    }

    fn composer_contents(&mut self, ui: &mut egui::Ui) {
                use submission::Intent;
                let context = ui.ctx().clone();
                let ctx = &context;
                let chat = self.view.state.chat_id;
                let usage_wait = self.view.state.queue.iter()
                    .find(|task| task.origin.unwrap_or(chat) == chat)
                    .filter(|task| crate::automation::usage_wait(task))
                    .map(|task| (task.id, task.hold_reason.clone().unwrap_or_default()));
                let token_wait = self.view.state.queue.iter()
                    .find(|t| t.origin.unwrap_or(chat) == chat && crate::engine::run_limits::held(t))
                    .map(|t| (t.id, t.hold_reason.clone().unwrap_or_default()));
                if let Some((task, reason)) = &token_wait {
                    let cap = self.view.state.preferences.run_limits.tokens;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(reason);
                        let label = if cap == 0 { "Continue".into() } else { format!("Continue · +{cap} tokens") };
                        if ui.button(label).on_hover_text("Extend this run only. Account budgets, reserves, time and call limits still apply.").clicked() {
                            self.send(format!("/extend-run {task} {cap}"));
                        }
                        if ui.button("Cancel").clicked() { self.send(format!("/queue remove {task}")); }
                    });
                } else if crate::engine::run_limits::legacy_stop(&self.view.state)
                    && ui.button("Continue interrupted request").on_hover_text("Start a new run using the saved conversation.").clicked() {
                    self.send("/resume");
                }
                if let Some((task, reason)) = &usage_wait {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(reason);
                        if ui.button("Resume now").on_hover_text("Check again now. Known reset times, budgets and reserves still apply.").clicked() {
                            self.send(format!("/quota retry {task}"));
                        }
                        if ui.button("Cancel").on_hover_text("Stop this waiting task").clicked() {
                            self.send(format!("/quota cancel {task}"));
                        }
                    });
                }
                let paused_step=self.view.state.thread.turns.values().next_back().filter(|t|t.stopped_at_tool_limit);
                if let Some(t)=paused_step
                    && !self.view.state.queue.iter().any(|t| t.origin.unwrap_or(chat) == chat) {
                    let name=t.call.as_deref().and_then(|c|crate::tools::extract(c).1?.ok()).map(|e|e.call.name()).unwrap_or("check");
                    if ui.button(format!("Tool step limit · Resume {name}")).on_hover_text("This step has not run. Resume from the saved results. Applying edits does not resume a check.").clicked() {
                        self.send("/resume");
                    }
                }
                if let Some(snapshot) = self.view.prompt_context.as_deref()
                    && snapshot.model == self.view.state.model
                    && self.view.context.is_none_or(|window| snapshot.window == Some(window))
                    && let Some(guidance) = snapshot.guidance.filter(|g| g.offer_larger)
                    && let Some(window) = snapshot.window.filter(|w| *w > guidance.window)
                    && self.view.state.source_size_policy(chat).is_none_or(|p| p == crate::compaction::SourceSizePolicy::Automatic)
                {
                    use crate::compaction::{SourceSizePolicy, source_size_label};
                    let thread = &self.view.state.thread;
                    let project = thread.project.is_some() && thread.source_size_policy.is_none();
                    let location = if project { "this project" } else { "this conversation" };
                    ui.label(format!("You’ve been using a larger model. Raise the suggested source file size from about {} to {} for {location}?",
                        source_size_label(guidance.window), source_size_label(window)));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Use active model").clicked() {
                            self.send(prompt_context::source_size_command(chat, project, Some(SourceSizePolicy::ActiveModel)));
                        }
                        if ui.button("Keep smaller").clicked() {
                            self.send(prompt_context::source_size_command(chat, project, Some(SourceSizePolicy::KeepWithin(guidance.window))));
                        }
                    });
                }
                if let Some(warning) = self.view.prompt_context.as_ref().and_then(|p| p.files.warning.as_deref()) {
                    if ui.link(Text::new("Compaction may shorten this task’s history").color(Color::from_rgb(204, 144, 48)))
                        .on_hover_text(warning).clicked() {
                        self.reader.open = true;
                        self.reader.tab = side_tabs::Tab::Context;
                    }
                }
                if let Some(file) = &self.view.state.pending {
                    let label = format!(
                        "Attach {} · {} bytes to {}?",
                        file.path,
                        file.text.len(),
                        self.provider_name(route(&self.view.state.model).0)
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label);
                        if ui.button("Preview").clicked() {
                            self.send("/permissions");
                            self.details = true;
                        }
                        if ui.button("Approve").clicked() {
                            self.send("/approve");
                        }
                        if ui.button("Deny").clicked() {
                            self.send("/deny");
                        }
                    });
                } else if let Some(file) = &self.view.state.attachment {
                    ui.label(format!("Attached for next task: {}", file.path));
                }
                let id = ui.make_persistent_id("prompt");
                let menu_open = self.shortcuts.active() || settings::ComposerMenu::current(ctx).is_some() || self.requested_composer_menu.is_some()
                    || ctx.memory(|mem| mem.any_popup_open());
                if !menu_open && (std::mem::take(&mut self.focus) || typing_into_chat(ui, id)) {
                    ui.memory_mut(|m| m.request_focus(id));
                }
                self.paste_chips(ui,id);
                self.image_chips(ui);
                self.helper_quote_chip(ui);
                let quoting = self.helper_quotes.contains_key(&chat);
                if !menu_open {
                    self.note_mentions(ui);
                }
                let has_pastes=self.paste_drafts.files.contains_key(&self.view.state.chat_id);
                let commands = if !quoting && !menu_open && ui.memory(|m| m.has_focus(id)) && self.draft != self.commands_dismissed {
                    command_matches(&self.draft, &self.view.state.skills)
                } else {
                    vec![]
                };
                let mut chosen_command = None;
                if !commands.is_empty() {
                    self.command_index = self.command_index.min(commands.len() - 1);
                    ui.input_mut(|i| {
                        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                            self.command_index = (self.command_index + 1) % commands.len();
                        }
                        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                            self.command_index = (self.command_index + commands.len() - 1) % commands.len();
                        }
                        let pick = &commands[self.command_index].0;
                        // Enter on a complete command sends it; otherwise it fills in the selection.
                        let complete = self.draft.trim() == pick.trim();
                        if i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                            || (!complete && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
                        {
                            chosen_command = Some(pick.clone());
                        }
                        if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                            self.commands_dismissed = self.draft.clone();
                        }
                    });
                } else {
                    self.command_index = 0;
                }
                if !has_pastes && self.image_drafts.len() == 1
                    && ui.small_button("Edit image").on_hover_text("Edit, paint a mask, or extend the canvas").clicked()
                {
                    self.open_attached_image_editor(ctx);
                }
                let active = self.view.can_steer;
                let prefs = &self.view.state.preferences;
                let plain = !has_pastes && self.image_drafts.is_empty() && (quoting || !self.draft.trim_start().starts_with('/'))
                    && !self.followup_needs_attachments();
                let key_submission = (!menu_open && ui.memory(|memory| memory.has_focus(id)))
                    .then(|| ui.input_mut(|input| composer_enter(input, active, plain, prefs))).flatten();
                let mut intent = key_submission.map(|steer| {
                    if steer { Intent::Steer } else if active && plain { Intent::Queue } else { Intent::Send }
                });
                let automatic = plain && self.automatic_followups();
                let enter_sends = prefs.enter_sends;
                let enter_steers = prefs.enter_steers;
                let queue_hint = if prefs.enter_steers { "Queue · Ctrl+Enter" } else { "Queue · Enter" };
                let steer_hint = if prefs.enter_steers { "Steer · Enter" } else { "Steer · Ctrl+Enter" };
                let follow_hint = if prefs.enter_steers { "Send follow-up · Enter" } else { "Send follow-up · Ctrl+Enter" };
                let compact = self.compact_composer(ui.available_width());
                let hint = if quoting { "Reply to the parent chat…" } else if ui.available_width() < 380. { "Message Spindle…" } else { "Message Spindle…   / for commands" };
                let rows = if compact { 1 } else { 2 };
                let composer = egui::Frame::new()
                    .fill(raised())
                    .stroke(egui::Stroke::new(1.0_f32, line()))
                    .corner_radius(14)
                    .inner_margin(if compact { 10 } else { 12 })
                    .show(ui, |ui| {
                        #[cfg(not(target_os = "android"))]
                        let response = ui.add(
                            egui::TextEdit::multiline(&mut self.draft)
                                .id(id)
                                .desired_rows(rows)
                                .desired_width(f32::INFINITY)
                                .frame(false)
                                .hint_text(hint),
                        );
                        #[cfg(target_os = "android")]
                        let response = self.android_ime.edit(
                            ui, id, id.with(self.view.state.chat_id), &mut self.draft,
                            hint, rows,
                        );
                        if response.clicked() && self.reader.open {
                            if self.reader.tab == side_tabs::Tab::Browser {
                                self.reader.browser.focus_chat();
                            } else {
                                self.reader.preview.focus_chat();
                            }
                        }
                        if self.voice.dictation_chat==Some(self.view.state.chat_id) {
                            self.voice.preview(ui);
                        }
                        // Allocate the message controls before optional toolbar items can take their space.
                        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), if compact { 38. } else { 34. }),
                            egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 5.;
                            let answer = plain && matches!(self.composer_choice(), Ok(Some(_)));
                            let label = if answer {
                                "Answer question"
                            } else if automatic {
                                "Send follow-up"
                            } else if active && plain {
                                "Steer"
                            } else if !quoting && !has_pastes && self.image_drafts.is_empty() && self.draft.trim_start().starts_with('/') {
                                "Send command"
                            } else if active || self.view.state.held {
                                "Queue"
                            } else {
                                "Send"
                            };
                            let (r, res) = ui.allocate_exact_size(
                                egui::vec2(39., if compact { 38. } else { 33. }),
                                egui::Sense::click(),
                            );
                            let ready = !self.awaiting_submission()
                                && (!self.draft.trim().is_empty() || has_pastes || !self.image_drafts.is_empty());
                            ui.painter().rect_filled(
                                r,
                                10,
                                if ready {
                                    accent()
                                } else {
                                    accent().gamma_multiply(0.45)
                                },
                            );
                            draw(
                                ui,
                                Icon::Arrow,
                                egui::Rect::from_center_size(
                                    r.center(),
                                    egui::vec2(19., 19.),
                                ),
                                surface(),
                            );
                            let mark = shared_history::Mark::for_chat(&self.view.state, crate::automation::now());
                            if let Some(mark) = mark { mark.paint(ui, r); }
                            res.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    ready,
                                    mark.map_or_else(|| label.to_owned(), |m| format!("{label}. {}", m.description())),
                                )
                            });
                            let hint = match label {
                                "Send follow-up" => follow_hint,
                                "Steer" => steer_hint,
                                "Answer question" if active && !enter_steers => "Answer question · Ctrl+Enter",
                                "Answer question" if active || enter_sends => "Answer question · Enter",
                                "Send" if !enter_sends => "Send · Ctrl+Enter",
                                "Send" => "Send · Enter",
                                "Queue" if active => "Queue · Enter",
                                _ => label,
                            };
                            let contact=self.view.state.space.as_ref().and_then(|s|
                                s.confirmed_contact(&self.view.state,self.view.state.chat_id,crate::automation::now()))
                                .map(|c|format!("{} · {}",c.name,crate::automation::local_time(c.at)));
                            let res = res.on_hover_ui(|ui| {
                                ui.label(hint);
                                if let Some(mark) = mark {
                                    ui.label(mark.description());
                                    if let Some(last) = &contact { ui.small(last); }
                                }
                            });
                            if res.long_touched() && let Some(mark)=mark {
                                self.notice=format!("{} {}",mark.description(),contact.unwrap_or_default());
                            } else if ready && res.clicked() {
                                intent = Some(if active && plain { Intent::Steer } else { Intent::Send });
                            }
                            if let Some(target) = self.view.stop {
                                if small(ui, Icon::Stop, "Stop the running task") {
                                    self.send(target.command());
                                }
                            } else if token_wait.is_none() && usage_wait.is_none() && (self.view.state.held || self.view.state.queue.iter().any(|t| t.origin == Some(self.view.state.chat_id) && !crate::engine::preflight::held(t) && (crate::automation::manual_hold(t) || t.retry_at.is_some()))) && ui.button("Resume").clicked() {
                                self.send("/resume");
                            }
                            if active && plain && ui.add_enabled_ui(ready, |ui| small(ui, Icon::Queue, queue_hint)).inner {
                                intent = Some(Intent::Queue);
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                self.composer_tools(ui, compact);
                            });
                            if cfg!(target_os = "android") { label } else { hint }
                        }).inner
                    });
                // Touch users cannot hover the arrow. Keep its action and target visible.
                if !self.awaiting_submission() && (active || has_pastes || !self.image_drafts.is_empty()
                    || !self.draft.is_empty()) {
                    let destination = if matches!(self.draft.trim(), "/run-on" | "/settings" | "/new" | "/model" | "/copy") {
                        crate::sync::placement::LOCAL_DEVICE
                    } else {
                        self.composer_destination()
                    };
                    let caption = if active && plain && !cfg!(target_os = "android") {
                        format!("{}  ·  {destination}    {queue_hint}", composer.inner)
                    } else {
                        format!("{}  ·  {destination}", composer.inner)
                    };
                    ui.add(egui::Label::new(Text::new(&caption).size(12.).color(muted())).truncate())
                        .on_hover_text(caption);
                }
                if !commands.is_empty() {
                    let rows = commands.len().min(8);
                    ui.horizontal(|ui| {
                        ui.strong("Commands");
                        if crate::widgets::close_button(ui, "Close status").clicked() {
                            self.commands_dismissed = self.draft.clone();
                        }
                    });
                    egui::ScrollArea::vertical()
                        .id_salt(id.with("slash-commands"))
                        .max_height((ctx.screen_rect().height() * 0.25).clamp(50., 200.))
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .fill(panel())
                                .stroke(egui::Stroke::new(1.0_f32, line()))
                                .corner_radius(10)
                                .inner_margin(6)
                                .show(ui, |ui| {
                                    ui.set_width(composer.response.rect.width().min(520.));
                                    ui.with_layout(
                                        egui::Layout::top_down_justified(egui::Align::LEFT),
                                        |ui| {
                                            for (i, (cmd, about)) in commands.iter().take(rows).enumerate() {
                                                let selected = i == self.command_index;
                                                let mut job = egui::text::LayoutJob::default();
                                                job.append(
                                                    cmd.trim_end(),
                                                    0.,
                                                    egui::TextFormat {
                                                        font_id: egui::FontId::monospace(14.),
                                                        color: if selected { accent() } else { ink() },
                                                        ..Default::default()
                                                    },
                                                );
                                                job.append(
                                                    about,
                                                    14.,
                                                    egui::TextFormat {
                                                        font_id: egui::FontId::proportional(13.),
                                                        color: muted(),
                                                        ..Default::default()
                                                    },
                                                );
                                                let row = ui.add(egui::SelectableLabel::new(selected, job));
                                                let keys = Hotkey::slash(&self.view.state.preferences, cmd.trim_end());
                                                if !keys.is_empty() {
                                                    ui.painter().text(
                                                        row.rect.right_center() - egui::vec2(8., 0.),
                                                        egui::Align2::RIGHT_CENTER,
                                                        keys,
                                                        egui::FontId::proportional(12.),
                                                        muted(),
                                                    );
                                                }
                                                if row.hovered() {
                                                    self.command_index = i;
                                                }
                                                // On press: by the release the message box may have
                                                // lost focus and this list closed.
                                                if row.clicked() || (row.hovered() && ui.input(|i| i.pointer.primary_pressed())) {
                                                    chosen_command = Some(cmd.clone());
                                                }
                                            }
                                        },
                                    );
                                });
                        });
                }
                if let Some(cmd) = chosen_command {
                    self.draft = cmd;
                    let end = egui::text::CCursor::new(self.draft.chars().count());
                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                        st.store(ui.ctx(), id);
                    }
                    ui.memory_mut(|m| m.request_focus(id));
                    self.command_index = 0;
                }
                if let Some(intent) = intent && (!self.draft.trim().is_empty() || has_pastes || !self.image_drafts.is_empty()) {
                    self.submit_chat(intent);
                }
                if let Some(message) = self.submissions.remote_notice.get(&self.view.state.chat_id) {
                    ui.label(message);
                }
                if self.view.state.preferences.nerd_stats {
                    ui.add_space(5.);
                    ui.horizontal_wrapped(|ui| {
                    let first = self.notice.lines().next().unwrap_or("Ready");
                    if self.view.working_in(self.view.state.chat_id) {
                        ui.spinner();
                    }
                    let state=&self.view.state;
                    let last=state.thread.turns.values().rev().find(|t|t.model==state.model);
                    let cap=self.view.context.or_else(||last.and_then(|t|t.window));
                    let usage=last.filter(|t|t.input>0).map(|t|(t.input+t.output).to_string()).unwrap_or_else(||"—".into());
                    let window=cap.map(|n|n.to_string()).unwrap_or_else(||"unreported".into());
                    let compaction=state.thread.compaction.unwrap_or(state.default_compaction(state.chat_id));
                    let threshold=compaction.effective(state.automation.pressure(&state.model))
                        .threshold(cap.unwrap_or(crate::compaction::UNKNOWN_WINDOW));
                    let used=last.filter(|t|t.input>0).map(|t|t.input+t.output);
                    // Green with room, amber past 60% of the compaction point, red past 85%.
                    let tone=used.map(|u|u as f64/threshold.max(1) as f64).map(|r|if r>=0.85 {Color::from_rgb(230,92,92)} else if r>=0.6 {Color::from_rgb(232,178,64)} else {Color::from_rgb(98,190,128)});
                    if ui.link(Text::new(format!("Context {usage} / {window}")).color(tone.unwrap_or(muted()))).on_hover_text(format!("Inspect the latest model request. Last completed request’s token usage. Compaction: {}. Next prompt threshold: about {threshold} input tokens{}.",compaction.label(),if cap.is_none(){" using the fallback context estimate"}else{""})).clicked() {
                        self.reader.open = true;
                        self.reader.tab = side_tabs::Tab::Context;
                    }
                    let history = self.transcript.context_estimate.get_or_insert_with(|| {
                        crate::compaction::estimate_history(&state.thread, &state.history)
                    });
                    ui.weak(format!("Full history ≈{}", history.full))
                        .on_hover_text("Estimated tokens for the saved conversation, including tool calls.");
                    if let Some(tokens) = history.with_summary {
                        ui.weak(format!("With summary ≈{tokens}"))
                            .on_hover_text("Estimated tokens for the saved summary and messages after it. The next request also includes instructions, attachments, and the new prompt.");
                    }
                    if let Some((_,start,base))=self.generating {
                        let count=self.view.preview_for(state.chat_id, &self.view.preview_stream(self.view.state.chat_id, &self.preview).borrow()).chars().count().saturating_sub(base);
                        if count>0 {ui.weak(format!("≈{:.1} tok/s",count as f64/4./start.elapsed().as_secs_f64().max(0.1))).on_hover_text("Streaming estimate from visible characters");}
                    } else if let Some(rate)=last.and_then(|t|t.tokens_per_second) {ui.weak(format!("{rate:.1} tok/s")).on_hover_text("Provider generation timing when available, otherwise output tokens per elapsed request second");}
                    else {ui.weak("— tok/s");}
                    ui.separator();
                    ui.add(egui::Label::new(Text::new(first).color(muted()).size(12.)).truncate());
                    });
                }
    }

    fn model_divider(&self, ui: &mut egui::Ui, from: &str, to: &str, fallback: bool) {
        let width = ui.available_width();
        let height = 32.;
        if TranscriptRows::skip(ui, height + ui.spacing().item_spacing.y) { return; }
        let (old_provider, old_name) = route(from);
        let (new_provider, new_name) = route(to);
        let (old, new) = if old_name == new_name {
            (self.provider_name(old_provider), self.provider_name(new_provider))
        } else {
            (old_name, new_name)
        };
        let galley = conversation_ui::model_label(ui, old, new, fallback, (width - 42.).max(1.));
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
        let left = rect.center().x - (galley.size().x + 20.) * 0.5;
        let right = left + galley.size().x + 20.;
        let y = rect.center().y;
        let stroke = egui::Stroke::new(1_f32, line());
        let painter = ui.painter();
        if left > rect.left() + 6. {
            painter.hline(rect.left()..=(left - 6.), y, stroke);
            painter.hline((right + 6.)..=rect.right(), y, stroke);
        }
        draw(ui, Icon::Chip, egui::Rect::from_center_size(egui::pos2(left + 7., y), egui::vec2(14., 14.)), muted());
        painter.galley(egui::pos2(left + 20., y - galley.size().y * 0.5), galley, muted());
        let title = if fallback { "Fallback model" } else { "Model changed" };
        let detail = format!("{title}\n{from}\n→ {to}");
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &detail));
        let id = response.id.with(("model-change", from, to));
        if response.clicked() { ui.memory_mut(|mem| mem.toggle_popup(id)); }
        conversation_ui::popup(ui, id, &response, width - 20., |ui| {
            ui.strong(title);
            ui.label(format!("From  {from}"));
            ui.label(format!("To  {to}"));
        });
        response.on_hover_text(detail).on_hover_cursor(egui::CursorIcon::PointingHand);
    }


    fn conversation(&mut self, ui: &mut egui::Ui, left_edge: f32) {
        if let Some(error) = self.view.state.storage_error.message() {
            ui.colored_label(ui.visuals().error_fg_color, error);
            return;
        }
        self.conversation_overview(ui);
        self.worklist_panel(ui);
        self.background_draft_panel(ui.ctx());
        let copy_selection = self.chat_selection.touch_copy_visible().then(|| ui.horizontal(|ui| {
            let copy = ui.small_button("Copy selection");
            let add = ui.small_button("Add to Note");
            if add.clicked() { self.chat_selection.capture(); }
            copy.union(add)
        }).inner);
        let mut chat_text = chat_selection::ChatText::collecting();
        let chat = self.view.state.chat_id;
        self.transcript.open(ui, &self.view.state);
        let gutter = if self.focus_mode.is_some() { 0 } else { self.transcript.rail.gutter(ui) };
        // A chat switch is asynchronous. Resolve the run in the destination
        // transcript after it opens so that earlier edits cannot shift the target.
        if let Some((destination, run)) = self.run_result && destination == chat {
            self.run_result = None;
            self.transcript.rail.jump = self.view.state.thread.turns.iter().rev()
                .find(|(_, turn)| turn.run_id == Some(run)).map(|(&index, _)| index);
        }
        let jump = self.chat_search.take_jump(chat).or_else(||self.transcript.rail.jump.take());
        if let Some(index) = jump {
            extend_step_groups(&self.view.state, &mut self.transcript.groups);
            if let Some(&Some(start)) = self.transcript.groups.get(index) {
                self.open_steps.insert((chat, start));
            }
        }
        let mut visible_position = None;
        let review_approval = self.review_approval_in == Some(chat);
        if review_approval { self.review_approval_in = None; }
        let scroll_to = self.transcript_scroll_to.take().filter(|(id, _)| *id == chat);
        let mut scroll = egui::ScrollArea::vertical().id_salt(("conversation-history", chat))
            .animated(jump.is_none())
            .stick_to_bottom(scroll_to.is_none() && jump.is_none() && !self.chat_selection.dragging());
        if let Some((_, offset)) = scroll_to { scroll = scroll.vertical_scroll_offset(offset); }
        let mut scrolled_steps = None;
        let history = egui::Frame::new().inner_margin(egui::Margin { left: gutter, ..egui::Margin::ZERO })
            .show(ui, |ui| scroll.show(ui, |ui| {
                ui.set_width(ui.available_width());
                if self.view.state.history.is_empty()
                    && !self.view.state.queue.iter().any(|task| task.origin.unwrap_or(chat) == chat)
                    && !self.view.working_in(chat)
                    && !self.awaiting_submission()
                    && self.view.state.thread.questions.is_empty()
                    && !self.view.state.requests.iter().any(|request| request.chat == chat)
                {
                    if self.browser_access_card(ui) || self.focus_mode.is_some() {
                        return;
                    }
                    ui.add_space((ui.available_height() * 0.15).clamp(12., 85.));
                    ui.vertical_centered(|ui| {
                        ui.image((self.logo.texture.id(), egui::vec2(86., 86.)));
                        ui.add_space(10.);
                        ui.add(egui::Label::new(
                            Text::new("What shall we work on?")
                                .family(self.heading_font.clone())
                                .size(if ui.available_width() < 560. {
                                    28.
                                } else {
                                    38.
                                })
                                .color(ink()),
                        ).wrap());
                    });
                    ui.add_space(26.);
                    if ui.available_width() < 475. {
                        ui.vertical_centered(|ui| {
                            if ui.button("Plan a task").clicked() {
                                self.compose("/plan ");
                            }
                            if ui.button("Ask a swarm").clicked() {
                                self.show_swarm();
                            }
                            if ui.button("Build a skill").clicked() {
                                self.builder = true;
                            }
                        });
                        return;
                    }
                    let width = ((ui.available_width() - 22.) / 3.).min(205.);
                    let offset = ((ui.available_width() - 3. * width - 18.) / 2.).max(0.);
                    ui.horizontal(|ui| {
                        ui.add_space(offset);
                        if starter(
                            ui,
                            Icon::Plan,
                            "Plan a task",
                            "Draft steps and checks",
                            width,
                        )
                        .clicked()
                        {
                            self.compose("/plan ");
                        }
                        if starter(
                            ui,
                            Icon::Swarm,
                            "Ask a swarm",
                            "Compare model findings",
                            width,
                        )
                        .clicked()
                        {
                            self.show_swarm();
                        }
                        if starter(
                            ui,
                            Icon::Skill,
                            "Build a skill",
                            "Make a reusable command",
                            width,
                        )
                        .clicked()
                        {
                            self.builder = true;
                        }
                    });
                }
                let mut action=None;
                let mut file_click = None;
                let mut build_download=None;
                let state=&self.view.state;
                let pending_result = state.queue.iter().find(|task| task.origin.unwrap_or(state.chat_id) == state.chat_id).filter(|task| task.tool_result).map(|task| task.text.as_str());
                let pending_result_is_paired = pending_result.is_some_and(tool_activity::is_result)
                    && state.history.len().checked_sub(1).and_then(|i| tool_activity::at(state, i)).is_some();
                if let Some(work)=state.sync.as_ref().and_then(|p|p.remote_work.get(&state.chat_id)) {
                    ui.weak(format!("Last activity on another device · {work}"));
                    if let Some(text)=work.strip_prefix("Draft · ") {
                        if ui.add_enabled(self.draft.is_empty(),egui::Button::new("Use draft in composer")).clicked(){self.draft=text.to_owned();self.focus=true;}
                    }
                }
                if let Some(row) = jump {
                    self.transcript.prefetch_page = Some(row / TRANSCRIPT_BLOCK);
                    self.transcript.prefetch_after = ui.input(|input| input.time);
                }
                self.transcript.begin(ui, state, &self.open_steps, jump);
                let mut jump_position = None;
                let copy_rows = self.chat_selection.copy_rows(ui, copy_selection.as_ref());
                let mut missing_thumbnails = std::collections::BTreeSet::new();
                let mut visible_row = None;
                let mut first_visible_row = None;
                let editing_row = self.message_editors.editing_row(state.chat_id);
                let mut note=None;
                let mut undo_at=None;
                let working = self.view.working_in(state.chat_id);
                let can_undo_edits = !working
                    && !state.queue.iter().any(|task| task.origin.unwrap_or(state.chat_id) == state.chat_id)
                    && !state.requests.iter().any(|request| request.chat == state.chat_id);
                let mut listen:Option<((u64,usize),String)>=None;
                // Runs of tool calls and their results fold into one line, closed by default.
                let groups=&self.transcript.groups;
                let mut toggle_steps=None;
                // The box drawn behind the current group of steps: its shape slot, top and start.
                let mut group_box: Option<(egui::layers::ShapeIdx,f32,usize)>=None;
                let mut next_row = 0;
                while next_row < state.history.len() {
                    let index = next_row;
                    if index % TRANSCRIPT_BLOCK == 0 && group_box.is_none() {
                        // Move the egui cursor and auto-ID sequence once per offscreen run.
                        let top = ui.cursor().top();
                        let clip = ui.clip_rect();
                        let (pages, height) = self.transcript.block_heights.skip(index / TRANSCRIPT_BLOCK,
                            |first, past, height| {
                                let start = first * TRANSCRIPT_BLOCK;
                                let end = past * TRANSCRIPT_BLOCK;
                                (top > clip.bottom() + 160. || top + height < clip.top() - 160.)
                                    && !editing_row.is_some_and(|row| (start..end).contains(&row))
                                    && !jump.is_some_and(|row| (start..end).contains(&row))
                                    && !copy_rows.as_ref().is_some_and(|rows| *rows.start() < end && *rows.end() >= start)
                            });
                        if pages > 0 {
                            next_row += pages * TRANSCRIPT_BLOCK;
                            ui.add_space(height);
                            ui.skip_ahead_auto_ids(next_row - index);
                            continue;
                        }
                    }
                    next_row += 1;
                    if visible_position.is_none() || ui.cursor().top() <= ui.clip_rect().top() {
                        visible_position = Some(index);
                    }
                    if jump == Some(index) {
                        jump_position = Some(ui.cursor().min);
                    }
                    let message = &state.history[index];
                    let copy_row = copy_rows.as_ref().is_some_and(|rows| rows.contains(&index));
                    let mut folded_header_top = None;
                    let mut estimate = self.transcript.estimates[index];
                    let mut folded_progress = false;
                    chat_text.message(index);
                    if let Some((slot,top,s))=group_box && groups[index]!=Some(s) {
                        find_scrolled_steps(ui, &mut scrolled_steps, top, s);
                        close_group_box(ui,slot,top);
                        group_box=None;
                    }
                    if let Some(n)=state.thread.compactions.get(&index) { compaction_divider(ui,*n); }
                    let turn = state.thread.turns.get(&index);
                    let user = message.role == "user";
                    let result = user && state.thread.tool_results.contains(&index);
                    if result && tool_activity::is_result(&message.content)
                        && index.checked_sub(1).and_then(|i| tool_activity::at(state, i)).is_some()
                    {
                        continue;
                    }
                    if let Some(change) = message_model_change(state, index) {
                        self.model_divider(ui, &change.from, &change.to, false);
                    }
                    if let Some(turn) = turn && let Some(from) = &turn.fallback_from {
                        self.model_divider(ui, from, &turn.model, true);
                    }
                    let action_row = turn.filter(|turn| !user && tool_activity::is_step(turn));
                    let mut expanded_step = None;
                    if let Some(start)=groups[index] {
                        let open=self.open_steps.contains(&(state.chat_id,start));
                        let has_progress = if open { message.progress() } else { visible_folded_progress(state, index) };
                        if start==index {
                            estimate = folded_height(ui.spacing().item_spacing.y, has_progress, estimate);
                            if !open && !copy_row && index + 1 < state.history.len()
                                && TranscriptRows::skip(ui, self.transcript.heights[index].unwrap_or(estimate)) { continue; }
                            let top=ui.cursor().top();
                            let working=working && groups.last().copied().flatten()==Some(start);
                            ui.add_space(TOOL_GROUP_TOP_GAP);
                            let slot=ui.painter().add(egui::Shape::Noop);
                            group_box=Some((slot,ui.cursor().top(),start));
                            if steps_header(ui,state,groups,start,open,working,pending_result) {
                                toggle_steps=Some((state.chat_id,start));
                            }
                            let end = start + groups[start..].iter().take_while(|g| **g == Some(start)).count();
                            let turns = state.thread.turns.range(start..end);
                            if turns.clone().any(|(_, turn)| !turn.permissions.is_empty()) {
                                ui.push_id(("tool-permissions", start), |ui| {
                                    notes::permission_history(ui, turns.clone().flat_map(|(_, turn)| &turn.permissions));
                                });
                            }
                            // A completed tool run shares the file summary below its final reply.
                            if !state.history.get(end).is_some_and(|message| message.role == "assistant") {
                                let mut files = reply_files::Summary::default();
                                for (&at, turn) in turns {
                                    files.add_turn(at, turn);
                                }
                                if !files.is_empty() {
                                    let (click, undo) = ui.push_id(("run-files", start), |ui| {
                                        let image_click = show_reply_images(ui, &mut files, &self.transcript.file_images, Some(&mut missing_thumbnails), None);
                                        let (click, undo) = notes::file_summary(ui, &files, can_undo_edits);
                                        (image_click.or(click), undo)
                                    }).inner;
                                    file_click = click.or(file_click.take());
                                    undo_at = undo.or(undo_at);
                                }
                            }
                            if !open {
                                close_group_box(ui,slot,group_box.take().unwrap().1);
                                if has_progress {
                                    folded_header_top = Some(top);
                                } else {
                                    record_row_height(&mut self.transcript.heights, &mut self.transcript.block_heights,
                                        index, estimate, Some(ui.cursor().top()-top));
                                }
                            }
                        }
                        if !open {
                            if !has_progress { continue; }
                            folded_progress = true;
                        } else {
                            expanded_step = action_row;
                            if let Some(turn) = expanded_step && !has_progress && message.images.is_empty()
                                && turn.files.is_empty() && turn.artifacts.is_empty() && turn.html_previews.is_empty() && turn.model_previews.is_empty() && turn.file_previews.is_empty()
                                && turn.plan.is_none() && turn.remembered.is_empty()
                            {
                                note = tool_activity::step(ui, state, index, turn, pending_result).or(note);
                                continue;
                            }
                        }
                    }
                    let cache_row = (folded_progress || ordinary_transcript_row(state, groups, index))
                        && editing_row != Some(index) && !(index + 1 == state.history.len()
                            && state.can_continue_stopped_goal());
                    if cache_row && folded_header_top.is_none() && !copy_row && TranscriptRows::skip(ui,
                        self.transcript.heights[index].unwrap_or(self.transcript.estimates[index])) { continue; }
                    let top = ui.cursor().top();
                    if !copy_row && ui.clip_rect().y_range().contains(top) {
                        visible_row = Some(index);
                        first_visible_row.get_or_insert(index);
                    }
                    self.transcript.shared.show(ui, state, index);
                    if user && let Some(update)=state.thread.plan_notes.get(&index) {
                        ui.push_id(("plan-note",index),|ui| if let Some(a)=notes::user_plan_note(ui,update) {note=Some(a);});
                    }
                    if result {
                        ui.push_id(("tool-result", state.chat_id, index), |ui| tool_activity::standalone_result(ui, &message.content));
                        continue;
                    }
                    ui.push_id(("history-row", state.chat_id, index), |ui| {
                    if user { ui.add_space(12.); }
                    let inset = if group_box.is_some() { 11 } else { 0 };
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(inset,0)).show(ui,|ui| {
                    let imported_claude=state.thread.imported_from.as_deref()
                        .and_then(|v|v.split_once(':')).is_some_and(|(source,_)|
                            matches!(source,"claude"|"claude-code"|"branch-claude-code"));
                    let display=if imported_claude && user && !result
                        && self.message_editors.editing_row(state.chat_id)!=Some(index){
                        connected::claude::classify(&message.content)
                    }else{connected::claude::Content::Plain};
                    if let connected::claude::Content::Notice(name)=&display {
                        egui::CollapsingHeader::new(*name).id_salt(("import-notice",index)).show(ui,|ui|{
                            ui.add(egui::Label::new(&message.content).wrap().selectable(true));
                        });
                        return;
                    }
                    message_row(ui,user,|ui|{
                    let failed=turn.is_some_and(|turn|turn.failed);
                    let previous = index.checked_sub(1).and_then(|i| groups[i])
                        .filter(|&start| !self.open_steps.contains(&(state.chat_id, start)))
                        .unwrap_or(index);
                    let speaker = transcript_speaker(state, index)
                        .filter(|&speaker| Some(speaker) != previous_transcript_speaker(state, previous));
                    if user {
                        ui.horizontal_wrapped(|ui| {
                            if let Some(speaker) = speaker { ui.label(Text::new(speaker.label()).strong().color(muted())); }
                            message_edit::versions(ui, state, index, &self.tx);
                            if state.thread.edited_messages.contains(&index) { ui.weak("Edited"); }
                            if let Some(message_edit::MessageAction::Copied) =
                                self.message_editors.actions(ui, state, index, &self.tx, false, false) {
                                self.notice = "Message text copied".into();
                            }
                        });
                    } else if let Some(speaker) = speaker {
                        let color = if matches!(speaker, TranscriptSpeaker::Model(_)) { accent() } else { muted() };
                        ui.label(Text::new(speaker.label()).strong().color(color));
                    }
                    let mut files = reply_files::Summary::default();
                    if user {
                        if let Some(turn) = state.thread.turns.get(&(index + 1)) {
                            files.add_attachments(&turn.pastes);
                        }
                    } else {
                        let start = if groups[index].is_none() {
                            index.checked_sub(1).and_then(|prior| groups[prior]).unwrap_or(index)
                        } else {
                            index
                        };
                        for (&at, turn) in state.thread.turns.range(start..=index) {
                            files.add_turn(at, turn);
                        }
                    }
                    let names: Vec<_> = files.files.keys().map(|name| (*name).to_owned()).collect();
                    let clicked = ui.push_id((state.chat_id, index), |ui| {
                        if self.message_editors.field(ui, state.chat_id, index, &message.content, &self.tx, &mut self.android_ime) {
                            None
                        } else if let connected::claude::Content::Request(request)=&display {
                            ui.add(egui::Label::new(request).wrap().selectable(true));
                            ui.collapsing("Original message",|ui|{
                                ui.add(egui::Label::new(&message.content).wrap().selectable(true));
                            });
                            None
                        } else if !failed && self.transcript.repeated[index] {
                            ui.label(Text::new("Repeated an earlier reply word for word").size(13.).italics().color(muted()));
                            None
                        } else if !user && let Some(local) = turn.and_then(|t| state.preferences.privacy.local_display(&t.privacy_aliases,&message.content)) {
                            ui.add(egui::Label::new(local).wrap().selectable(true));
                            ui.collapsing("Model reply with aliases", |ui| {
                                ui.add(egui::Label::new(&message.content).wrap().selectable(true));
                            });
                            None
                        } else if copy_row {
                            reader::markdown_with_files(ui, &message.content, !user, &names, &mut chat_text, &mut |_, _| {})
                        } else {
                            let markdown = self.transcript.markdown.entry(index)
                                .or_insert_with(|| reader::Markdown::reply(ui, &message.content, &names, state, index));
                            markdown.show_reply(ui, !user, &mut chat_text, &self.transcript.file_images, &mut missing_thumbnails)
                        }
                    }).inner;
                    if let Some(turn) = turn.filter(|_| !user) {
                        note = notes::reply_notes(ui, turn, &state.memories).or(note.take());
                        if groups[index].is_none() {
                            notes::permission_history(ui, turn.permissions.iter());
                        }
                    }
                    if !message.images.is_empty() {
                        self.transcript.sent_images.show(ui, attachments::Key::Message(index), &message.images);
                    }
                    if groups[index].is_none() && !files.is_empty() {
                        let (click, undo) = ui.push_id(("reply-files", index), |ui| {
                            let image_click = if user {
                                None
                            } else {
                                show_reply_images(ui, &mut files, &self.transcript.file_images, (!copy_row).then_some(&mut missing_thumbnails),
                                    self.transcript.markdown.get(&index).map(|md| &md.inline))
                            };
                            let (click, undo) = notes::file_summary(ui, &files, can_undo_edits);
                            (image_click.or(click), undo)
                        }).inner;
                        file_click = click.or(file_click.take());
                        undo_at = undo.or(undo_at);
                    }
                    if !user {
                        ui.spacing_mut().item_spacing.x = 4.;
                        ui.horizontal_wrapped(|ui| {
                            let at = (state.chat_id, index);
                            let playing = self.voice.playing == Some(at);
                            let making = self.voice.busy_with(at);
                            match self.message_editors.actions(ui, state, index, &self.tx, can_undo_edits, !playing && !making) {
                                Some(message_edit::MessageAction::Copied) => self.notice = "Message text copied".into(),
                                Some(message_edit::MessageAction::Read) => listen = Some((at, message.content.clone())),
                                None => {}
                            }
                            if !message.content.trim().is_empty() {
                                if (playing || making) && audio::listen_button(ui, playing, making) {
                                    listen = Some((at, message.content.clone()));
                                }
                                if let Some(passed) = turn.and_then(|turn| turn.repair_checked) {
                                    ui.weak(if passed { "Repair check passed" } else { "Repair open · no passing check" });
                                }
                            }
                            if failed && index + 1 == state.history.len() && state.can_continue_stopped_goal()
                                && ui.small_button("Continue goal").on_hover_text("Use the selected model and the saved plan").clicked() {
                                let _ = self.tx.send("/goal continue".into());
                            }
                            if state.thread.edited_messages.contains(&index) { ui.weak("Edited"); }
                            if let Some(turn) = turn.filter(|_| state.preferences.nerd_stats) {
                                if let Some(first) = &turn.empty_retry {
                                    ui.weak(Text::new("Retried empty reply").small())
                                        .on_hover_text(format!("{} · {}", first.model, first.detail));
                                }
                                if let Some(rate) = turn.tokens_per_second {
                                    ui.weak(Text::new(format!("{rate:.1} tok/s")).small());
                                }
                                let output = turn.output.saturating_add(turn.earlier_output);
                                if output > 0 {
                                    let count = ui.weak(Text::new(format!("{output} output tokens")).small());
                                    if let Some(info) = turn.prompt_resources.iter().find(|s| s.starts_with(crate::generation::capacity::PREFIX)) {
                                        count.on_hover_text(info.replace(" · ", "\n"));
                                    } else if let Some(n) = turn.output_budget {
                                        count.on_hover_text(format!("Output allowance for the final request: {n} tokens"));
                                    }
                                }
                            }
                        });
                    }
                    match clicked {
                        Some(reader::CodeAction::OpenFile(name)) => {
                            file_click = Some(files.files.get(name.as_str()).map_or_else(
                                || reply_files::Click::unlisted(name.clone()),
                                |file| file.click(&name, reader::FileAction::Open),
                            ));
                        }
                        Some(reader::CodeAction::DownloadBuild(name)) => build_download = Some(name),
                        Some(cmd) => action = Some((cmd, state.history.get(index.saturating_sub(1))
                            .map(|m| m.content.clone()).unwrap_or_default())),
                        None => {}
                    }
                    });
                    });
                    });
                    if let Some(turn) = expanded_step {
                        note = tool_activity::step(ui, state, index, turn, pending_result).or(note);
                    }
                    let height = cache_row.then(|| ui.cursor().top() - folded_header_top.unwrap_or(top));
                    record_row_height(&mut self.transcript.heights, &mut self.transcript.block_heights,
                        index, estimate, height);
                }
                if let Some((slot,top,start))=group_box {
                    find_scrolled_steps(ui, &mut scrolled_steps, top, start);
                    close_group_box(ui,slot,top);
                }
                self.transcript.shared.show(ui, state, state.history.len());
                if let Some(index) = visible_row && self.transcript.markdown.len() > 96 {
                    self.transcript.markdown.retain(|row, _| row.abs_diff(index) <= 48);
                }
                if jump.is_none() && let Some(first) = first_visible_row {
                    self.transcript.prefetch_near(ui, first);
                }
                self.transcript.load_artifact_thumbnails(ui, &self.root, state, missing_thumbnails);
                if let Some(update)=state.thread.plan_notes.get(&state.history.len()) {
                    if let Some(a)=notes::user_plan_note(ui,update) {note=Some(a);}
                }
                if let Some(n)=state.thread.compactions.get(&state.history.len()) { compaction_divider(ui,*n); }
                let mut decision=None;
                if let Some(c)=trust_settings::switch_bar(ui,state) {decision=Some(c);}
                let approval_start = ui.cursor().min;
                for task in state.queue.iter().filter(|q| q.origin.unwrap_or(state.chat_id) == state.chat_id && crate::engine::preflight::held(q)) {
                    ui.push_id(("history-check",task.id), |ui| {
                        ui.label(task.hold_reason.as_deref().unwrap_or_default());
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Check again").clicked() { decision = Some(format!("/sync-message {} retry",task.id)); }
                            if ui.button("Send with local history").clicked() { decision = Some(format!("/sync-message {} local",task.id)); }
                        });
                    });
                }
                for q in &state.thread.questions {
                    if let Some(c) = notes::question_card(ui, &mut self.android_ime, state, q) { decision = Some(c); }
                }
                for req in state.requests.iter().filter(|r|r.chat==state.chat_id && !r.approved) {
                    ui.push_id(("approval",req.id),|ui| if let Some(c)=notes::approval_card(ui,req,&state.preferences.approvals,&state.preferences.trust_levels) {decision=Some(c);});
                }
                let applying=state.requests.iter().any(|r|r.chat==state.chat_id && matches!(r.call.call,crate::tools::Call::Apply{}));
                // A merge review belongs to the completed batch of work.
                let live=self.view.working_in(state.chat_id)
                    || state.requests.iter().any(|request| request.chat == state.chat_id)
                    || state.browser_reads.contains_key(&state.chat_id)
                    || state.queue.iter().any(|t|t.origin.unwrap_or(state.chat_id)==state.chat_id);
                let changes: &[String]=if live {
                    let n = state.thread.sandbox_changes.len();
                    if n > 0 && !applying { ui.weak(format!("{n} pending sandbox edits · Review after work finishes")).on_hover_text(state.thread.sandbox_changes.join("\n")); }
                    &[]
                } else {
                    if !applying && !state.thread.sandbox_changes.is_empty() {
                        if state.thread.turns.values().next_back().is_some_and(|t| t.stopped_at_tool_limit) {
                            ui.weak("Checks paused. Resume to continue in the sandbox before applying edits.");
                        } else if state.preferences.approvals.manual(crate::policy::Risk::Write) {
                            ui.weak("Your approval settings require a review of project writes.");
                        } else if !state.preferences.auto_apply {
                            ui.weak("Automatic apply is off. Review this batch or grant access for future edits.");
                        }
                    }
                    &state.thread.sandbox_changes
                };
                let image_progress = self.view.image_progress.as_ref()
                    .filter(|_| self.view.job_chat == Some(state.chat_id)).map(|progress| progress.borrow().clone());
                if let Some(c)=notes::sandbox_bar(ui,changes,self.view.job_in(state.chat_id),image_progress.as_ref(),state.chat_id,applying,&mut self.discarding) {decision=Some(c);}
                self.browser_access_card(ui);
                if review_approval {
                    ui.scroll_to_rect(egui::Rect::from_min_size(approval_start, egui::vec2(1., 1.)), Some(egui::Align::Min));
                }
                if let Some(a)=note {self.note_action(a);}
                if let Some(c)=decision {self.send(c);}
                if let Some(i)=undo_at {self.begin_recovery(Some(i));}
                if let Some((at,text))=listen {
                    if self.voice.playing==Some(at) { self.voice.stop_playing(); }
                    else { let settings=self.speech_settings(); self.voice.speak(ui.ctx(),settings,text,at); }
                }
                if let Some(key)=toggle_steps { if !self.open_steps.remove(&key) {self.open_steps.insert(key);} }
                if let Some(click) = file_click { self.open_reply_file(ui.ctx(), click); }
                if let Some(name) = build_download {
                    let project = self.view.state.thread.project.as_deref();
                    if let Some(notice) = download_build(&self.root, self.view.state.chat_id, project, &name) {
                        self.notice = notice;
                    }
                }
                if let Some((cmd,prompt))=action {
                    match cmd {
                        reader::CodeAction::OpenFile(_) | reader::CodeAction::DownloadBuild(_)=>{}
                        reader::CodeAction::Preview(info,body)=>{
                            let name=crate::artifacts::name(&info,&prompt).unwrap_or_else(||"index.html".into());
                            self.reader.open_html(name, body, None);
                            self.page=Page::Chat;
                        }
                        reader::CodeAction::Save(info,body)=>{
                            if let Some(name)=crate::artifacts::name(&info,&prompt) {
                                self.notice=match crate::artifacts::save(&self.view.state.files_root(&self.root,self.view.state.chat_id),self.view.state.chat_id,&name,&body){Ok(p)=>format!("Saved {}",crate::projects::display_path(&p)),Err(e)=>e.to_string()};
                            }
                        }
                    }
                }
                let pending_selection = self.view.state.thread.model_selection.as_ref();
                let active_task = self.view.state.queue.iter().find(|t|t.origin.unwrap_or(self.view.state.chat_id)==self.view.state.chat_id);
                if let Some(s)=&self.view.state.space
                    && let Some((id,p))=s.delivery.status(&crate::sync::thread_live::gid(s,self.view.state.chat_id))
                {
                    ui.horizontal_wrapped(|ui|{
                        if p.needs_attention() {
                            ui.weak("Delivery unconfirmed · check the original device before resending.");
                            if ui.small_button("Check again").clicked() {
                                crate::sync::thread_live::RESUME.notify_one();
                            }
                            if !p.prompt().is_empty() && ui.small_button("Copy prompt").clicked(){
                                ui.ctx().copy_text(p.prompt().to_owned());
                            }
                            if ui.small_button("Dismiss").on_hover_text("Clear this local receipt. Any remote work continues.").clicked(){
                                let _=self.tx.send(format!("/dismiss-delivery {id}"));
                            }
                        } else {
                            ui.weak(if p.exposed {"Checking delivery…"} else {"Sending attachment…"});
                        }
                    });
                }
                if let Some(remote)=self.view.remote_threads.get(&self.view.state.chat_id) {
                    let w=&remote.work;
                    if remote.same_branch && !w.prompt.is_empty() && self.view.state.history.last().is_none_or(|m|m.role!="user" || m.content!=w.prompt) {
                        pending_user_message(ui,"You",&w.prompt);
                    }
                    if remote.same_branch {
                        for text in &w.steered {pending_user_message(ui,"You · Steered",text);}
                        for text in &w.queued {pending_user_message(ui,"You · Queued",text);}
                    }
                    message_row(ui,false,|ui| {
                        if remote.reconnecting {
                            ui.label(format!("Waiting to reconnect to {}",remote.name));
                            ui.weak("Work may still be running there.");
                            if !w.preview.is_empty(){ ui.weak(&w.preview); }
                            if ui.button("Continue on this device").clicked() {
                                let _=self.tx.send(format!("/continue-here {}",serde_json::json!([self.view.state.chat_id,remote.host,w.run])));
                            }
                            return;
                        }
                        if remote.ambiguous {ui.label("Multiple devices are working on this chat. Open a running device to send input.");return;}
                        if !remote.same_branch {
                            ui.label(format!("{} is working on another branch. Messages go to that branch.",remote.name));
                            return;
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spinner();
                            ui.colored_label(accent(),&w.model);
                            ui.label(format!("{} · {}",w.status,remote.name));
                            if ui.small_button("Stop").clicked() {
                                let _=self.tx.send(format!("/on-host {}",serde_json::json!([self.view.state.chat_id,remote.host,w.run,crate::sync::thread_live::Action::Stop])));
                            }
                        });
                        if !w.preview.is_empty(){reader::markdown(ui,&w.preview,true);}
                        let send_host=|action| {
                            let _=self.tx.send(format!("/on-host {}",serde_json::json!([self.view.state.chat_id,remote.host,w.run,action])));
                        };
                        for q in &w.questions {
                            if let Some(value)=notes::question_reply(ui,&self.view.state,q) {
                                send_host(crate::sync::thread_live::Action::Answer(q.id,value));
                            }
                        }
                        if let Some((id,details))=&w.permission {
                            ui.collapsing("Permission request",|ui| {
                                ui.label(details);
                                if w.can_decide {
                                    ui.horizontal(|ui| {
                                        for (label,allow) in [("Allow once",true),("Deny",false)] {
                                            if ui.button(label).clicked(){send_host(crate::sync::thread_live::Action::Decide(*id,allow));}
                                        }
                                    });
                                } else { ui.weak(format!("Answer on {}, or enable permission decisions for this device in its sync settings.",remote.name)); }
                            });
                        }
                    });
                }
                if let Some(change) = pending_selection.filter(|c| active_task.is_none_or(|t| t.model == c.to)) {
                    self.model_divider(ui, &change.from, &change.to, false);
                }
                if let Some(t) = active_task {
                    let replying = self.view.reply_in(self.view.state.chat_id) == Some(t.id);
                    let partial = self.view.preview_for(self.view.state.chat_id, &self.view.preview_stream(self.view.state.chat_id, &self.preview).borrow()).to_owned();
                    ui.add_space(12.);
                    if t.tool_result {
                        // A tool result or Spindle note on its way to the model, not the user's words.
                        if !pending_result_is_paired {
                            ui.push_id(("pending-result", t.id), |ui| tool_activity::standalone_result(ui, &t.text));
                        }
                    } else {
                        message_row(ui,true,|ui|{
                            ui.horizontal_wrapped(|ui| {
                                ui.label(Text::new(format!("You · #{}",t.id)).strong().color(muted()));
                                let current = &self.view.state;
                                message_edit::versions(ui, current, current.history.len(), &self.tx);
                            });
                            chat_text.message(self.view.state.history.len());
                            chat_text.label(ui, t.text.as_str(), false);
                            if !t.images.is_empty() { self.transcript.sent_images.show(ui, attachments::Key::Pending(t.id), &t.images); }
                        });
                    }
                    if let Some(actual) = t.actual.as_deref() && let Some(from) = t.fallback_from(actual) {
                        self.model_divider(ui, from, actual, true);
                    }
                    for correction in &t.steering {
                        pending_user_message(ui, "You · Steered", correction);
                    }
                    let state = &self.view.state;
                    let speaker = TranscriptSpeaker::Model(t.actual.as_deref().unwrap_or(&t.model));
                    let show_model = !t.tool_result || !t.steering.is_empty()
                        || Some(speaker) != previous_transcript_speaker(state, state.history.len());
                    let streaming = !partial.is_empty();
                    let saved = !replying && !t.continuation.text.is_empty();
                    chat_text.message(self.view.state.history.len()+1);
                    message_row(ui,false,|ui|{
                    if show_model && (streaming || saved) {
                        ui.label(Text::new(speaker.label()).strong().color(accent()));
                    }
                    if streaming {
                        ui.push_id((self.view.state.chat_id,self.view.state.history.len()+1),|ui|reader::markdown_with_files(ui,&crate::artifacts::streaming_text(&t.text,&crate::tools::streaming_view(partial.split("\n<!-- spindle-title:").next().unwrap_or(""))),false,&[],&mut chat_text,&mut |_,_|{}));
                    }
                    if saved {
                        ui.weak("Saved reply so far");
                        ui.push_id(("saved-partial",t.id), |ui| reader::markdown_with_files(ui,&crate::artifacts::streaming_text(&t.text,&crate::tools::streaming_view(&t.continuation.text)),false,&[],&mut chat_text,&mut |_,_|{}));
                    }
                    ui.horizontal(|ui| {
                        if replying {
                            ui.spinner();
                        }
                        if show_model && !(streaming || saved) {
                            ui.label(Text::new(speaker.label()).strong().color(accent()));
                        }
                        let started = match self.work_started {
                            Some((id, at)) if id == t.id => at,
                            _ => {
                                let now = std::time::Instant::now();
                                self.work_started = Some((t.id, now));
                                now
                            }
                        };
                        let secs = started.elapsed().as_secs();
                        ui.label(
                            Text::new(if self.view.sync_waiting.contains(&t.id) {
                                "Checking for newer history…".into()
                            } else if crate::engine::preflight::held(t) {
                                "Waiting for your choice".into()
                            } else if self.view.state.held || t.hold_reason.is_some() {
                                t.hold_reason.clone().unwrap_or("On hold · Resume when ready".into())
                            } else if let Some(phase) = self.view.enhancement_phase.get(&t.id) {
                                format!("{phase} · {secs}s")
                            } else if replying && t.continuation.pending() {
                                format!("Continuing reply · {secs}s")
                            } else if replying && t.tool_result && !streaming {
                                format!("Reading the result · {secs}s")
                            } else if streaming {
                                format!("Writing · {secs}s")
                            } else if replying {
                                format!("Thinking · {secs}s")
                            } else {
                                self.view.follow_up_status.get(&t.id).copied().unwrap_or("Queued").into()
                            })
                            .color(accent()),
                        );
                        if replying {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                        }
                    });
                    });
                }
                if let Some(change) = pending_selection.filter(|c| active_task.is_some_and(|t| t.model != c.to)) {
                    self.model_divider(ui, &change.from, &change.to, false);
                }
                for correction in &self.view.state.thread.pending_steering {
                    pending_user_message(ui, "You · Steering the next step", correction);
                }
                let chat = self.view.state.chat_id;
                for task in self.view.state.queue.iter().filter(|task| {
                    task.origin.unwrap_or(chat) == chat && active_task.is_none_or(|active| active.id != task.id)
                }) {
                    if !task.tool_result {
                        let status = self.view.follow_up_status.get(&task.id).copied().unwrap_or("Queued");
                        pending_user_message(ui, &format!("You · {status}"), &task.text);
                    }
                }
                if let Some(text) = self.chat_selection.update(ui, chat_text, copy_selection) {
                    self.notebook.capture(text);
                    self.page = Page::Notes;
                }
                if let Some(pos) = jump_position {
                    ui.scroll_to_rect(egui::Rect::from_min_size(pos, egui::vec2(1., 1.)), Some(egui::Align::Min));
                }
            })).inner;
        if self.chat_selection.dragging() { return; }
        let remaining = history.content_size.y - history.inner_rect.height() - history.state.offset.y;
        if gutter != 0 {
            let state = &self.view.state;
            let row = if remaining <= 1. { state.history.len().saturating_sub(1) } else { visible_position.unwrap_or(0) };
            let mut rail = ui.new_child(egui::UiBuilder::new().id_salt("prompt-navigation"));
            let edge = left_edge.min(history.inner_rect.left() - f32::from(gutter));
            let mut track = history.inner_rect;
            track.set_left(edge);
            track.set_right(edge + f32::from(gutter));
            rail.set_clip_rect(track);
            self.transcript.rail.show(&rail, state, track, row);
        }
        if let Some((start, group_top)) = scrolled_steps {
            let corner = history.inner_rect.right_top() + egui::vec2(-12., 8.);
            if transcript_button(ui, "collapse-history-steps", corner, "Collapse steps", 114.) {
                self.open_steps.remove(&(chat, start));
                let target = history.state.offset.y + group_top - history.inner_rect.top() - 8.;
                self.transcript_scroll_to = Some((chat, target.max(0.)));
                ui.ctx().request_repaint();
            }
        }
        if remaining > 32. {
            let corner = history.inner_rect.right_bottom() + egui::vec2(-12., -42.);
            if transcript_button(ui, "jump-to-latest", corner, "Scroll to latest", 120.) {
                self.transcript_scroll_to = Some((chat, history.content_size.y));
                ui.ctx().request_repaint();
            }
        }
    }

    fn build_outputs(&mut self, ui: &mut egui::Ui) {
        if !crate::native::supported() {
            return;
        }
        let chat = self.view.state.chat_id;
        if let Some(files) = self.build_scan.poll(ui.ctx(), || {
            let root = self.root.clone();
            move || crate::native::outputs(&root, chat)
        }) { self.build_files = files; }
        let files = &self.build_files;
        if files.is_empty() {
            return;
        }
        let mut save = None;
        egui::CollapsingHeader::new(format!("Build outputs · {}", files.len()))
            .id_salt(("native-outputs", chat))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(150.).show(ui, |ui| {
                    let label = if cfg!(windows) { "Export…" } else { "Export to Downloads" };
                    for name in files {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(name);
                            if self.view.state.thread.project.is_some() && ui.small_button("Save to project").clicked() {
                                save = Some(name.clone());
                                return;
                            }
                            if !ui.small_button(label).clicked() {
                                return;
                            }
                            if let Some(notice) = download_build(&self.root, chat, None, name) {
                                self.notice = notice;
                            }
                        });
                    }
                });
            });
        if let Some(name) = save { self.send(format!("/save-build {}", serde_json::json!(name))); }
    }

    fn queue(&mut self, ui: &mut egui::Ui) {
        if self.view.state.queue.is_empty() {
            ui.label("No outstanding tasks.");
        }
        // Keep large file and image payloads borrowed while drawing the queue.
        let mut action = None;
        for t in &self.view.state.queue {
            let chat = t.origin.unwrap_or(self.view.state.chat_id);
            let running = self.view.reply_in(chat) == Some(t.id);
            let status = if running { "Running" } else {
                self.view.follow_up_status.get(&t.id).copied().or(t.hold_reason.as_deref()).unwrap_or("Queued")
            };
            ui.group(|ui| {
                ui.label(
                    Text::new(format!("#{} · {} · {} · {}", t.id, self.view.state.thread_data(chat).map(|(thread, _)| thread.title.as_str()).filter(|s| !s.is_empty()).unwrap_or("New chat"), status, t.model))
                        .strong()
                        .color(accent()),
                );
                ui.label(&t.text);
                if !t.pastes.is_empty() || !t.images.is_empty() {
                    ui.weak(format!("Attached files · {}    Images · {}", t.pastes.len(), t.images.len()));
                }
                if let Mode::Swarm(workers) | Mode::Council(workers) = &t.mode {
                    for w in workers {
                        ui.label(format!(
                            "{} · {} · {}",
                            w.role,
                            w.model,
                            if w.answer.is_some() {
                                "finished"
                            } else {
                                "pending"
                            }
                        ));
                    }
                }
                ui.horizontal(|ui| {
                    if running {
                        if small(ui, Icon::Stop, "Stop the running task") {
                            action = Some(format!("/queue stop {}", t.id));
                        }
                    } else {
                        if ui.button("Remove").clicked() {
                            action = Some(format!("/queue remove {}", t.id));
                        }
                        if chat == self.view.state.chat_id && self.view.reply_in(chat).is_some()
                            && t.can_steer_as_text()
                            && small(
                                ui,
                                Icon::Steer,
                                "Use this queued message to steer the running task",
                            )
                        {
                            action = Some(format!("/queue steer {}", t.id));
                        }
                    }
                });
            });
        }
        if let Some(command) = action {
            self.send(command);
        }
        self.remote_jobs(ui);
    }

    fn attention_page(&mut self, ui: &mut egui::Ui) {
        let waiting = crate::attention::waiting(&self.view);
        let bobbins = self.bobbin_alerts();
        if waiting.is_empty() && bobbins.is_empty() {
            ui.label("No conversations are waiting for you.");
            return;
        }
        egui::ScrollArea::vertical().id_salt("approval-inbox").show(ui, |ui| {
            for (key,label) in bobbins {
                if ui.add(egui::Button::new(label).wrap()).clicked() {
                    self.open_bobbin_alert(&key);
                }
            }
            for (chat, decisions) in waiting.into_iter().rev() {
                let Some((thread, history)) = self.view.state.thread_data(chat) else { continue };
                let title: String = thread.label(history).chars().take(140).collect();
                let reasons: std::collections::BTreeSet<_> = decisions.iter().map(|decision| decision.label()).collect();
                let details = if decisions.len() == 1 {
                    reasons.into_iter().next().unwrap_or_default().to_owned()
                } else {
                    format!("{} decisions · {}", decisions.len(), reasons.into_iter().collect::<Vec<_>>().join(", "))
                };
                let open = ui.push_id(chat, |ui| {
                    ui.group(|ui| {
                        ui.set_width(ui.available_width());
                        ui.strong(title);
                        ui.weak(details);
                        ui.button("Review in conversation").clicked()
                    }).inner
                }).inner;
                if open {
                    self.page = Page::Chat;
                    self.drawer = false;
                    self.close_reader();
                    self.focus = false;
                    self.review_approval_in = Some(chat);
                    self.send(format!("/open {chat}"));
                }
                ui.add_space(6.);
            }
        });
    }

    fn skills(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Create skill").clicked() {
                self.builder = true;
            }
            if ui.button("Review workspace skill…").clicked() {
                #[cfg(windows)]
                if let Some(path) = rfd::FileDialog::new()
                    .set_directory(&self.root)
                    .add_filter("Skill definition", &["md"])
                    .pick_file()
                {
                    self.send(format!("/skills review {}", path.display()));
                }
                #[cfg(not(windows))]
                self.compose("/skills review ");
            }
        });
        ui.label("Use /name or mention $name to attach a skill directly. New or changed skills need review on each device.");
        if let Some(review) = self.view.state.skill_review.clone() {
            ui.group(|ui| {
                ui.strong(format!("Review /{}", review.name));
                ui.label(&review.source);
                ui.label("Only the Markdown below will be available to models. It may be sent to your model provider. Existing tool permissions still apply.");
                ui.label("Static checks can miss hazards. Check the instructions and references before enabling.");
                for reason in &review.blocked {
                    ui.colored_label(ui.visuals().error_fg_color, format!("Blocked · {reason}"));
                }
                for warning in &review.warnings {
                    ui.colored_label(ui.visuals().warn_fg_color, warning);
                }
                ui.push_id(&review.id, |ui| {
                    for (name, text) in std::iter::once(("SKILL.md", &review.text))
                        .chain(review.notes.iter().map(|(k, v)| (k.as_str(), v))) {
                        ui.collapsing(name, |ui| {
                            egui::ScrollArea::vertical().max_height(260.).show(ui, |ui| { ui.label(text); });
                        });
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if review.blocked.is_empty() && ui.button("Enable reviewed text on this device").clicked() {
                        self.send(format!("/skills approve {}", review.id));
                    }
                    if ui.button("Dismiss").clicked() {
                        self.send("/skills dismiss");
                    }
                });
            });
        }
        ui.add_space(12.);
        ui.heading("Built-in");
        ui.group(|ui| {
            ui.label(Text::new("/council").strong().color(accent()));
            ui.label("Independent, read-only feedback from your saved review panel.");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Ask council").clicked() {
                    self.compose("/council ");
                }
                if ui.button("Configure roster").clicked() {
                    self.open_section(settings::Section::Council);
                }
            });
        });
        for (name, definition) in crate::state::BUILTIN_SKILLS {
            if self.view.state.skills.contains_key(name) {
                continue;
            }
            egui::CollapsingHeader::new(format!("/{name}"))
                .id_salt(("built-in-skill", name))
                .show(ui, |ui| {
                    ui.label(definition);
                    if ui.button("Use skill").clicked() {
                        self.compose(&format!("/{name} "));
                    }
                });
        }
        ui.add_space(12.);
        for (title, skills) in [
            ("Drafts", self.view.state.drafts.clone()),
            ("Installed", self.view.state.skills.clone()),
        ] {
            ui.heading(title);
            if skills.is_empty() {
                ui.label(Text::new("None yet").color(muted()));
            }
            for (name, body) in skills {
                let enabled = title == "Installed" && crate::skill_safety::approved(&self.view.state, &name);
                let label = if enabled { format!("/{name}") } else { format!("/{name} · Review required") };
                egui::CollapsingHeader::new(label)
                    .id_salt((title, &name))
                    .show(ui, |ui| {
                        ui.label(&body);
                        ui.horizontal_wrapped(|ui| {
                            if !enabled && ui.button("Review…").clicked() {
                                let action = if title == "Drafts" { "review" } else { "review-installed" };
                                self.send(format!("/skills {action} {name}"));
                            }
                            if enabled && ui.button("Use skill").clicked() {
                                self.compose(&format!("/{name} "));
                            }
                            if enabled && ui.button("Disable on this device").clicked() {
                                self.send(format!("/skills disable {name}"));
                            }
                            if ui.button("Copy Markdown").clicked() {
                                ui.ctx().copy_text(body.clone());
                            }
                            #[cfg(windows)]
                            if ui.button("Export…").clicked() {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_directory(&self.root)
                                    .set_file_name("SKILL.md")
                                    .save_file()
                                {
                                    self.notice = match export_skill(&path, &body) {
                                        Ok(()) => format!("Saved {}", path.display()),
                                        Err(err) => format!("Export failed: {err:#}"),
                                    };
                                }
                            }
                        });
                    });
            }
            ui.add_space(14.);
        }
    }

    fn show_swarm(&mut self) {
        for member in &mut self.swarm_members {
            if !self.view.models.contains(&member.model) {
                member.model.clone_from(&self.view.state.model);
            }
        }
        self.swarm = true;
    }

    fn builder_panel(&mut self, ui: &mut egui::Ui) {
        let mut create = false;
        detail_panel(ui, "Build a skill", "Back", &mut self.builder, |ui| {
            ui.label("Command name");
            self.android_ime.field(
                ui,
                "skill-name",
                &mut self.skill_name,
                Default::default(),
                |field| field.hint_text("release-notes"),
            );
            ui.label("What should the skill do?");
            self.android_ime
                .multiline(ui, "skill-brief", &mut self.skill_brief, |field| {
                    field
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("Describe its inputs, steps and expected result.")
                });
            create = ui
                .add_enabled(
                    crate::state::skill_name(self.skill_name.trim()).is_ok()
                        && !self.skill_brief.trim().is_empty(),
                    egui::Button::new("Generate draft"),
                )
                .clicked();
        });
        if create {
            self.send(format!(
                "/skills create {} {}",
                self.skill_name.trim(),
                self.skill_brief.trim()
            ));
            self.builder = false;
            self.page = Page::Chat;
        }
    }

    fn swarm_panel(&mut self, ui: &mut egui::Ui) {
        use crate::state::{HelperBadge, MAX_SWARM_MEMBERS, MemberSpec};
        let mut run = false;
        detail_panel(ui, "Ask a swarm", "Back", &mut self.swarm, |ui| {
            ui.label("Shared assignment");
            self.android_ime.multiline(ui, "swarm-brief", &mut self.assignment, |field|
                field.desired_rows(3).desired_width(f32::INFINITY));
            ui.weak(format!("Coordinator · {}", self.view.state.model_label(&self.view.state.model)));
            let mut remove = None;
            let count = self.swarm_members.len();
            for (i, member) in self.swarm_members.iter_mut().enumerate() {
                ui.push_id(("swarm-member", i), |ui| ui.group(|ui| {
                    ui.horizontal(|ui| {
                        helper_badges::picker(ui, member.badge.get_or_insert_with(|| HelperBadge::numbered(i)));
                        let width = (ui.available_width() - 37.).clamp(42., 350.);
                        self.android_ime.field(ui, ("swarm-role", i), &mut member.role, Default::default(),
                            |f| f.desired_width(width).hint_text("Role"));
                        if count > 1 && small(ui, Icon::Trash, "Remove helper") { remove = Some(i); }
                    });
                    let width = ui.available_width().min(480.);
                    self.android_ime.multiline(ui, ("swarm-assignment", i), &mut member.assignment,
                        |f| f.desired_width(width).desired_rows(2).hint_text("What should this helper deliver?"));
                    crate::widgets::InlineChoice::from_id_salt("worker-model").width(width)
                        .selected_text(self.view.state.model_label(&member.model)).show_ui(ui, |ui| {
                            for model in &self.view.models {
                                if !self.view.state.hidden_models.contains(model) {
                                    ui.selectable_value(&mut member.model, model.clone(), self.view.state.model_label(model));
                                }
                            }
                        });
                }));
            }
            if let Some(i) = remove { self.swarm_members.remove(i); }
            if self.swarm_members.len() < MAX_SWARM_MEMBERS && ui.button("+ Add helper").clicked() {
                let i = (1..).find(|i| !self.swarm_members.iter().any(|m| m.role == format!("Helper {i}"))).unwrap();
                let badge = (0..).map(HelperBadge::numbered).find(|b| !self.swarm_members.iter().any(|m| m.badge == Some(*b))).unwrap();
                self.swarm_members.push(MemberSpec { role: format!("Helper {i}"), model: self.view.state.model.clone(), badge: Some(badge), ..Default::default() });
            }
            let mut roles = std::collections::HashSet::new();
            let ready = self.swarm_members.iter().all(|m| !m.role.trim().is_empty() && m.role.trim().len() <= 96
                && roles.insert(m.role.trim().to_lowercase()) && self.view.models.contains(&m.model));
            if !ready { ui.weak("Choose a connected model and a distinct role for each helper."); }
            run = ui.add_enabled(ready && !self.assignment.trim().is_empty(), egui::Button::new("Run swarm")).clicked();
        });
        if run {
            let spec = serde_json::json!({"brief":self.assignment,"workers":self.swarm_members});
            self.send(format!("/swarm --roster {spec}"));
            self.swarm = false;
            self.page = Page::Chat;
        }
    }

    fn has_detail_panel(&self) -> bool {
        #[cfg(target_os = "android")]
        if crate::scan::state() != crate::scan::State::Off {
            return true;
        }
        self.help
            || self.recovery.is_some()
            || self.details
            || self.builder
            || self.swarm
            || self.project_execution.is_some()
            || self.tuning_editor.is_some()
            || self.threads.has_editor()
            || self.projects.has_dialog()
            || self.image_task.is_some()
            || self.sync_form.browse.is_some()
            || self.needs_projects_folder()
    }

    // Details occupy the whole content area, independently of the selected page.
    // Dismiss them on an explicit destination pick, never on an incoming snapshot.
    fn dismiss_details(&mut self) {
        #[cfg(target_os = "android")]
        if crate::scan::state() != crate::scan::State::Off {
            crate::scan::end();
        }
        self.threads.leave_panel();
        self.projects.dismiss_dialogs();
        self.recovery = None;
        self.sync_form.browse = None;
        self.image_task = None;
        self.project_execution = None;
        self.tuning_editor = None;
        self.builder = false;
        self.swarm = false;
        self.details = false;
        self.help = false;
        self.drawer = false;
        self.drawer_at = None;
    }

    fn navigate_to(&mut self, page: Page) {
        self.projects.claude = None;
        self.projects.outline = None;
        if self.page == Page::Archive && page != Page::Archive {
            self.archive = Default::default();
        }
        if self.page == Page::Settings {
            self.leave_settings();
        } else if self.drawer && self.reader.open {
            // On a phone the reader would still cover the destination.
            self.close_reader();
        }
        self.dismiss_details();
        self.main_helper = None;
        self.sidebar_reorder = None;
        self.page = page;
        self.defer_projects_folder();
    }

    fn open_conversation(&mut self, id: u64) {
        self.navigate_to(Page::Chat);
        self.send(format!("/open {id}"));
    }

    fn new_conversation(&mut self) {
        self.navigate_to(Page::Chat);
        self.send("/new");
    }

    fn open_settings(&mut self) {
        self.dismiss_details();
        self.dismiss_settings_forms();
        self.settings_nav.leave();
        if self.page != Page::Settings {
            self.settings_return = self.page;
        }
        self.page = Page::Settings;
        self.defer_projects_folder();
    }

    fn close_reader(&mut self) {
        self.reader.open = false;
        self.reader.history = None;
        self.reader.preview.hide();
        self.reader.browser.hide();
    }

    fn leave_settings(&mut self) {
        self.settings_nav.leave();
        self.page = self.settings_return;
        self.settings_return = Page::Chat;
        self.dismiss_settings_forms();
        self.close_reader();
        self.focus = false;
    }

    fn go_back(&mut self, ctx: &egui::Context) {
        if self.shortcuts.dismiss() { ctx.request_repaint(); return; }
        if ctx.memory(|mem| mem.any_popup_open()) {
            ctx.memory_mut(|mem| mem.close_popup());
            return;
        }
        if self.page == Page::Project && !self.drawer && !self.has_detail_panel()
            && let Some(preview) = &mut self.projects.claude {
            if !preview.back() { self.projects.claude = None; }
            ctx.request_repaint();
            return;
        }
        if self.sidebar_reorder.take().is_some() {
            ctx.request_repaint();
        } else if self.drawer {
            self.drawer = false;
            self.drawer_at = None;
        } else if self.has_detail_panel() {
            ctx.data_mut(|data| data.insert_temp(egui::Id::new(PANEL_BACK), true));
        } else if self.page == Page::Connected && self.connected.back(&self.tx) {
            ctx.request_repaint();
        } else if self.page == Page::Chat && self.draft_ui.open {
            self.draft_ui.open=false;
        } else if self.page == Page::Chat && self.focus_mode.is_some() {
            self.exit_focus_mode();
        } else if self.page == Page::Chat && self.worklist_ui.open {
            self.worklist_ui.open = false;
        } else if self.page == Page::Chat && self.overview.take().is_some() {
            ctx.request_repaint();
        } else if self.page == Page::Settings {
            if !self.settings_nav.back() { self.leave_settings(); }
        } else if self.reader.open {
            self.close_reader();
        } else {
            self.main_helper = None;
            self.page = Page::Chat;
            self.focus = false;
        }
    }

    #[cfg(target_os = "android")]
    fn update_system_back(&mut self, ctx: &egui::Context) {
        let enabled = self.shortcuts.active() || self.drawer || self.reader.open || self.has_detail_panel() || self.page != Page::Chat
            || self.focus_mode.is_some() || self.overview.is_some() || self.worklist_ui.open || ctx.memory(|mem| mem.any_popup_open());
        if enabled != self.handles_system_back {
            crate::android::set_back_navigation(enabled);
            self.handles_system_back = enabled;
        }
    }

    fn render_detail_panel(&mut self, ui: &mut egui::Ui) {
        #[cfg(target_os = "android")]
        if crate::scan::state() != crate::scan::State::Off {
            self.scanner_panel(ui);
            return;
        }
        if self.recovery.is_some() {
            self.recovery_panel(ui);
        } else if self.sync_form.browse.is_some() {
            self.folder_browser_panel(ui);
        } else if self.projects.has_dialog() {
            self.project_dialogs(ui);
        } else if self.image_task.is_some() {
            self.image_task_panel(ui);
        } else if self.threads.has_editor() {
            self.thread_windows(ui);
        } else if let Some(project) = self.project_execution.clone() {
            self.project_execution_panel(ui, project);
        } else if self.tuning_editor.is_some() {
            self.tuning_panel(ui);
        } else if self.builder {
            self.builder_panel(ui);
        } else if self.swarm {
            self.swarm_panel(ui);
        } else if self.details {
            detail_panel(ui, "Session details", "Close", &mut self.details, |ui| {
                ui.label(&self.notice);
            });
        } else if self.help {
            detail_panel(ui, "Commands", "Close", &mut self.help, |ui| {
                ui.monospace(HELP);
            });
        } else {
            self.projects_folder_panel(ui);
        }
    }
}

impl eframe::App for Desktop {
    /// Android draws under the status bar and the gesture bar (or keyboard). Tell egui its
    /// screen is only the part in between, so pages, menus and dialogs all stay usable.
    #[cfg(target_os = "android")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let Some(screen) = raw_input.screen_rect else {
            return;
        };
        let ppp = ctx.pixels_per_point();
        let (top, bottom) = crate::android::insets(screen.height() * ppp);
        let (top, bottom) = (top / ppp, bottom / ppp);
        if top + bottom > 0. && top + bottom < screen.height() - 100. {
            raw_input.screen_rect = Some(egui::Rect::from_min_max(
                egui::pos2(screen.min.x, screen.min.y + top),
                egui::pos2(screen.max.x, screen.max.y - bottom),
            ));
        }
    }

    #[cfg(not(target_os = "android"))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(window) = &self.window_mode
            && let Err(err) = window.save()
        {
            eprintln!("Could not save Spindle window mode: {err}");
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.privacy_form.tick();
        crate::privacy::review_ui(ctx);
        #[cfg(not(target_os = "android"))]
        self.connected.companion.poll(ctx);
        let _time = crate::diagnostics::Timing::start("UI frame");
        if ctx.input(|input| input.key_pressed(egui::Key::Escape))
            && (crate::computer_use::current().is_some()
                || self.view.state.requests.iter().any(|p| matches!(p.call.call, crate::tools::Call::DesktopControl(_))))
        {
            crate::computer_use::stop(None);
            self.send("/desktop-release");
        }
        self.keyboard_input(ctx);
        if self.closing(ctx) { return; }
        #[cfg(not(target_os = "android"))]
        if let Some(window) = &mut self.window_mode {
            ctx.input(|input| window.observe(input.viewport()));
        }
        if ctx.input(|i| i.focused && (i.unstable_dt>5.0 || i.events.iter().any(|e|
            matches!(e,egui::Event::WindowFocused(true))))) {
            crate::sync::thread_live::RESUME.notify_one();
            crate::reporting::FOREGROUND.notify_one();
        }
        // Return to the native message loop between bursts of snapshots. Keep
        // every receipt in order, including when a reply is streaming.
        let started_views = std::time::Instant::now();
        while let Ok(v) = self.rx.try_recv() {
            if let Some((id, started)) = self.opening_thread && id == v.state.chat_id {
                crate::diagnostics::Timing::since("Chat switch acknowledgment", started);
                self.opening_thread = None;
            }
            self.transcript.observe(&self.view.state, &v.state);
            if v.job != self.view.job || v.job_chat != self.view.job_chat || v.state.chat_id != self.view.state.chat_id {
                self.build_scan.invalidate();
                self.build_files.clear();
            }
            let switched_version = v.notice == "Prompt version opened"
                && !self.view.state.history.shares_storage(&v.state.history);
            if v.state.chat_id != self.view.state.chat_id || switched_version || v.job != self.view.job
                || v.state.history.len() != self.view.state.history.len() {
                self.reader_scan.invalidate();
                self.reader.chat_files.clear();
            }
            self.observe_submission(&v);
            if let Some(source) = &v.import_panel {
                self.threads.open_import_request(source);
                self.open_import_settings();
            }
            if let Some((chat, _)) = self.view.browser_pairing
                && v.browser_pairing.map(|pair| pair.0) != Some(chat)
            {
                self.reader.browser.disconnected(chat);
            }
            if let Some(page) = v.browser_panel.clone() {
                let foreground = self.page == Page::Chat && page.chat == v.state.chat_id;
                if self.reader.browser.present(page, foreground) {
                    self.reader.open = true;
                    self.reader.tab = side_tabs::Tab::Browser;
                }
            }
            if self.plan.submitted && v.notice == "Plan revision queued" && v.state.chat_id == self.view.state.chat_id {
                self.plan.revision_accepted();
            }
            if let (Some(before), Some(after)) = (&self.view.state.space, &v.state.space)
                && (!before.projects.keys().eq(after.projects.keys())
                    || before.project_aliases != after.project_aliases)
            {
                if self.projects.home.as_ref().is_some_and(|p| {
                    before.projects.contains_key(&p.path) && !after.projects.contains_key(&p.path)
                        && crate::projects::existing(&p.path).ok().flatten().is_none()
                }) {
                    self.projects.home = None;
                    self.page = Page::Chat;
                }
                self.projects.refresh(self.root.clone());
            }
            if !cfg!(target_os = "android")
                && self.page == Page::Chat
                && self.view.reply_in(v.state.chat_id).is_some()
                && v.reply_in(v.state.chat_id).is_none()
                && self.view.state.chat_id == v.state.chat_id
                && v.state.history.len() > self.view.state.history.len()
                && ctx.memory(|m| m.focused().is_none() && !m.any_popup_open())
            {
                self.focus = true;
            }
            if v.notice.starts_with("Scheduled #") && v.notice != self.view.notice {
                self.tasks.clear_saved_form();
            }
            self.notice = if v.notice.starts_with("ext:") {
                // A reply to another program (CLI, MCP), not for this window.
                self.notice.clone()
            } else if v.notice_chat.is_some_and(|owner| owner != v.state.chat_id) {
                if v.state.chat_id == self.view.state.chat_id {
                    self.notice.clone()
                } else {
                    "Conversation opened".into()
                }
            } else if v
                .state
                .history
                .last()
                .is_some_and(|m| m.content == v.notice)
            {
                "Response saved".into()
            } else {
                v.notice.clone()
            };
            if v.notice_chat.is_none() && (v.notice.starts_with("Connection failed")
                || v.notice.contains(" connected · ")
                || v.notice.contains("disconnected")
                || v.notice.contains("refreshed")
                || v.notice.starts_with("Error:"))
            {
                self.settings_feedback = v.notice.clone();
            }
            if v.notice_chat.is_none() && v.notice.contains(" connected · ") {
                self.provider_setup = Default::default();
                self.connection.key.clear();
            }
            if v.state.preferences.zoom != self.view.state.preferences.zoom
                && self.zoom_changed.is_none()
            {
                ctx.set_zoom_factor(f32::from(v.state.preferences.zoom.clamp(60, 250)) / 100.);
            }
            if v.state.preferences.text_size != self.view.state.preferences.text_size {
                ctx.style_mut(|style| {
                    style.text_styles.insert(
                        egui::TextStyle::Body,
                        egui::FontId::proportional(v.state.preferences.text_size as f32),
                    );
                });
            }
            if v.state.chat_id != self.view.state.chat_id || v.state.model != self.view.state.model {
                settings::ComposerMenu::dismiss(ctx);
            }
            if switched_version || v.state.chat_id != self.view.state.chat_id {
                self.reader.helper = None;
                self.reader.clear_reviews();
            }
            if switched_version {
                self.chat_selection = Default::default();
                self.reader.history = None;
                self.plan = Default::default();
                self.sync_form.reading = None;
            }
            if v.state.chat_id != self.view.state.chat_id {
                if self.page==Page::Connected && v.state.libraries.branched.as_ref().is_some_and(|(_,id)|*id==v.state.chat_id) {
                    self.page=Page::Chat;
                    self.drawer=false;
                    self.focus=true;
                }
                self.reader.history = None;
                self.requested_composer_menu = None;
                self.chat_selection = Default::default();
                self.plan = Default::default();
                if self.reader.preview.active() {
                    self.reader.preview.hide();
                    self.reader.preview = Default::default();
                    self.reader.open = false;
                }
                if self.reader.tab == side_tabs::Tab::Browser && self.reader.browser.showing_html() {
                    self.close_reader();
                }
                self.reader.browser.close_html_tabs();

                self.drafts_by_thread
                    .insert(self.view.state.chat_id, std::mem::take(&mut self.draft));
                self.draft = self
                    .drafts_by_thread
                    .remove(&v.state.chat_id)
                    .unwrap_or_default();
                self.images_by_thread.insert(
                    self.view.state.chat_id,
                    std::mem::take(&mut self.image_drafts),
                );
                self.image_drafts = self
                    .images_by_thread
                    .remove(&v.state.chat_id)
                    .unwrap_or_default();
            }
            self.paste_drafts
                .files
                .retain(|id, _| v.state.thread_data(*id).is_some());
            self.helper_quotes.retain(|id, q| v.state.thread_data(*id)
                .is_some_and(|(thread, _)| thread.helper_runs.iter().any(|r| r.id == q.run)));
            self.images_by_thread
                .retain(|id, _| v.state.thread_data(*id).is_some());
            self.message_editors.observe(&v);
            self.threads.observe(&v);
            if v.notice.starts_with("Imported ") && v.notice.contains(" conversation")
                && v.notice.contains(" into ") && v.notice != self.view.notice {
                self.projects.refresh(self.root.clone());
            }
            self.drafts_by_thread
                .retain(|id, _| v.state.thread_data(*id).is_some());
            // Session stats scan the turn log. Compute them only when a summary is shown.
            self.plan.session = None;
            self.reader.invalidate_recorded_diffs();
            self.chat_search.refresh(&v.state);
            #[cfg(any(windows, target_os = "linux", target_os = "android"))]
            self.updates.initialize();
            self.view = v;
            self.collections = Default::default();
            self.analytics = Default::default();
            if started_views.elapsed() >= std::time::Duration::from_millis(8) {
                ctx.request_repaint();
                break;
            }
        }
        #[cfg(any(windows, target_os = "linux", target_os = "android"))]
        self.tick_updates(ctx);
        #[cfg(any(windows, target_os = "linux"))]
        if self.shutdown.restarting() && self.closing(ctx) { return; }
        if self.page != Page::Settings || self.settings_nav.index || self.settings_nav.section != settings::Section::Reset { self.factory.cancel(); }
        let light = match self.view.state.preferences.theme {
            Theme::Light => true,
            Theme::Dark => false,
            Theme::System => ctx.input(|i| i.raw.system_theme) == Some(egui::Theme::Light),
        };
        if self.applied_light != Some(light) {
            apply_style(ctx, light, self.view.state.preferences.text_size);
            #[cfg(windows)]
            caption(&*frame, light);
            self.applied_light = Some(light);
        }
        self.background(ctx, frame);
        let selected = self.view.state.preferences.accent;
        if self.any_submission_pending() && self.tx.is_closed() {
            self.reject_all_submissions();
            self.notice = "Session engine stopped. Your draft was kept.".into();
        }
        crate::widgets::set_accent(selected);
        if self.logo.accent != selected {
            self.logo = SpindleLogo::new(ctx, selected);
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(self.logo.window.clone())));
        }
        if cfg!(target_os = "android") {
            // Android intent and IME callbacks are also polled by the app window.
            ctx.request_repaint_after(Duration::from_millis(120));
        } else if self.page == Page::Settings || self.reader.open {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        let chat = self.view.state.chat_id;
        let preview = self.view.preview_stream(chat, &self.preview).borrow();
        let partial = self.view.preview_for(chat, &preview);
        if let Some(task) = self.view.reply_in(chat)
            && self.view.state.preferences.nerd_stats && !partial.is_empty()
        {
            if self.generating.is_none_or(|(id, _, _)| id != task) {
                self.generating = Some((task, std::time::Instant::now(), partial.chars().count()));
            }
        } else {
            self.generating = None;
        }
        drop(preview);
        if std::mem::take(&mut self.share_pending) {
            let state = &self.view.state;
            ctx.copy_text(crate::threads::transcript(
                state.thread.label(&state.history),
                &state.history,
            ));
            self.notice = "Conversation copied as Markdown".into();
        }
        for path in ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect::<Vec<_>>()
        }) {
            if image_file(&path) && self.page == Page::Chat {
                self.attach_image_file(ctx, &path);
            } else if self.page == Page::Chat {
                // Files dropped on the chat go with the next message.
                self.attach_file(&path);
            } else {
                self.reader.load(path);
                break;
            }
        }
        // Ctrl+V with only an image on the clipboard produces no paste event; the key release
        // still arrives, so check the clipboard for an image then.
        if self.page == Page::Chat
            && ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key: egui::Key::V, pressed: false, modifiers, .. } if modifiers.command)
                })
            })
        {
            if let Some(png) = clipboard_image() {
                self.add_image(ctx, "Pasted image.png".into(), png);
            }
        }
        if let Some(text) = self.pending_copy.take() {
            ctx.copy_text(text);
        }
        self.zoom(ctx);
        self.poll_projects(ctx);
        self.poll_voice(ctx);
        // Android: the screen Spindle draws in already leaves out the status bar and the
        // gesture bar or keyboard (see raw_input_hook).
        #[cfg(target_os = "android")]
        {
            self.poll_attachment_file(ctx);
            if let Some(chosen) = crate::android::take_conversation_file() {
                match chosen {
                    Ok(path) if self.threads.migration.picking_project => self.threads.migration.android_project(&path),
                    Ok(path) => self.send(format!("/import-chat-android {}", serde_json::json!(path))),
                    Err(error) => { self.threads.migration.picking_project = false; self.show_import_picker_error(error); }
                }
            }
            // Opened by scanning the pairing QR code: join straight away.
            if let Some(link) = crate::android::take_link() {
                self.open_section(settings::Section::Sync);
                if self.view.state.space.is_some() {
                    self.notice = "This phone already syncs. To pair it again, leave sync first (Settings › Sync).".into();
                } else {
                    self.send(format!(
                        "/sync join {link} {}",
                        crate::sync::live::hostname()
                    ));
                }
            }
            if crate::android::take_back() {
                self.go_back(ctx);
            }
            if let Some(chat) = crate::android_background::take_reply_chat() {
                self.open_conversation(chat);
                self.close_reader();
                self.focus = false;
            }
        }
        self.update_conversation_mode(ctx);
        let focused_chat = self.focus_mode.is_some();
        if focused_chat {
            self.drawer = false;
        } else if narrow(ctx) {
            if self.drawer {
                settings::ComposerMenu::dismiss(ctx);
                self.requested_composer_menu = None;
                // Only a new destination closes the drawer. A panel underneath it
                // must not prevent the user from browsing the lists.
                let now = (std::mem::discriminant(&self.page), self.view.state.chat_id);
                let at = *self.drawer_at.get_or_insert(now);
                self.show_notice(ctx);
                self.sidebar(ctx);
                egui::CentralPanel::default().show(ctx, |_| {});
                let after = (std::mem::discriminant(&self.page), self.view.state.chat_id);
                if after != at {
                    self.drawer = false;
                }
                if !self.drawer {
                    self.drawer_at = None;
                }
                self.report_view(None);
                #[cfg(target_os = "android")]
                {
                    self.update_system_back(ctx);
                    self.android_ime.finish_frame(ctx);
                }
                return;
            }
        } else {
            self.drawer = false;
            self.sidebar(ctx);
        }
        if !focused_chat { self.header(ctx); }
        self.supervision(ctx);
        self.show_notice(ctx);
        if self.page == Page::Settings && self.reader.open && mobile_navigation(ctx) {
            self.close_reader();
        }
        let detail = self.has_detail_panel();
        if detail || self.page != Page::Chat || (narrow(ctx) && self.reader.open) {
            settings::ComposerMenu::dismiss(ctx);
            self.requested_composer_menu = None;
        }
        if detail {
            self.reader.preview.hide();
            self.reader.browser.hide();
        }
        let chat_visible = self.page == Page::Chat && !detail;
        let mut attachment = None;
        self.reader.prompt_context = self.view.prompt_context.clone();
        if self.reader.open && !detail {
            let state = &self.view.state;
            if let Some(files) = self.reader_scan.poll(ctx, || Self::chat_file_scan(state, &self.root)) {
                self.reader.replace_chat_files(files);
            }
            self.reader.library_root = state.thread.project.clone().map(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Project".into());
                (p, name)
            });
        }
        if self.reader.preview.active() && (self.page != Page::Chat || detail) {
            self.reader.preview.hide();
            self.reader.browser.hide();
        } else if !detail {
            let plan = (self.page == Page::Chat).then_some((&mut self.plan, &self.view, &mut self.android_ime));
            let prefs = &self.view.state.preferences;
            let fallbacks = if prefs.web_access.mode == crate::public_web::Mode::PublicOnly {
                self.view.browser_fallbacks.as_slice()
            } else { &[] };
            let browser_chat = (self.view.state.chat_id, fallbacks,
                self.view.reply_in(self.view.state.chat_id).is_none() && self.view.job.is_none() && !self.view.searches.contains_key(&self.view.state.chat_id) && !prefs.block_web);
            let was_showing_plan = self.reader.showing_plan();
            self.reader.show(ctx, frame, &self.root, &mut attachment, plan,
                &self.view.state, browser_chat,
                self.view.reply_in(self.view.state.chat_id).is_none() && self.view.job.is_none() && !self.view.searches.contains_key(&self.view.state.chat_id) && self.view.state.requests.is_empty());
            if was_showing_plan && !self.reader.open {
                chat_layout::dismiss_plan(ctx, self.view.state.chat_id);
            }
        }
        let active_plan = self.view.state.thread.started || !self.view.state.thread.steps.is_empty()
            || !self.view.state.goal.trim().is_empty() || !self.view.state.thread.turns.is_empty();
        let show_plan = !focused_chat && chat_visible && active_plan && !self.reader.showing_plan()
            && !chat_layout::plan_dismissed(ctx, self.view.state.chat_id);
        let layout = chat_layout::Layout::new(ctx, show_plan);
        let plan_pick = layout.plan.and_then(|rect| self.floating_plan(ctx, rect));
        let picks = self.reader.picked.take().into_iter().chain(plan_pick);
        picks.for_each(|picked| match picked {
            #[cfg(windows)]
            side_tabs::Pick::PanelResult { id, snapshot, error } => {
                let _ = self.tx.send(format!("/browser-panel-result {}", serde_json::json!([id, snapshot, error])));
            }
            side_tabs::Pick::DisconnectBrowser(chat) => self.send(format!("/browser-link stop {chat}")),
            #[cfg(windows)]
            side_tabs::Pick::ShareBrowserPage { id, snapshot } => {
                let _ = self.tx.send(format!("/browser-preview-read [{id},{snapshot}]"));
            }
            side_tabs::Pick::Helper(id) => self.reader.open_helper(self.view.state.chat_id, id),
            side_tabs::Pick::ReplyToHelper { owner, run } => self.reply_to_helper(ctx, owner, &run),
            side_tabs::Pick::HelperGlyph { id, badge } => self.send(format!("/helper-glyph {} {id} {} {}", self.view.state.chat_id, badge.shape, badge.color)),
            side_tabs::Pick::PlanSteps(steps) => self.set_steps(steps),
            side_tabs::Pick::RevisePlan { change, replace_goal } => {
                let command = if replace_goal { "/goal replace" } else { "/plan revise" };
                self.send(format!("{command} {change}"));
            }
            side_tabs::Pick::ChatFile { name, disk, text, .. } => {
                let html = crate::html_preview::is_html(Path::new(&name));
                let source = || {
                    disk.as_ref()
                        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= 2 * 1024 * 1024))
                        .and_then(|p| std::fs::read_to_string(p).ok())
                        .unwrap_or_else(|| text.clone())
                };
                if html {
                    let body = source();
                    self.reader.open_html(name, body, disk);
                    self.page = Page::Chat;
                } else if crate::documents::readable(&name) {
                    match disk {
                        Some(path) => self.reader.load(path),
                        None => self.reader.load_snapshot(name, text),
                    }
                } else {
                    let body = source();
                    self.reader.open_output(name, body);
                    self.reader.preview.set_disk(disk);
                    self.reader.preview.show_source();
                }
            }
            side_tabs::Pick::Path(path) => {
                let name = path.to_string_lossy().into_owned();
                if crate::documents::readable(&name) {
                    let html = crate::html_preview::is_html(&path);
                    self.reader.load(path);
                    if html {
                        self.page = Page::Chat;
                    }
                } else {
                    match std::fs::metadata(&path) {
                        Ok(m) if m.len() <= 2 * 1024 * 1024 => match std::fs::read_to_string(&path)
                        {
                            Ok(body) => {
                                let title = path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or(name);
                                self.reader.open_output(title, body);
                                self.reader.preview.set_disk(Some(path));
                                self.reader.preview.show_source();
                            }
                            Err(_) => self.notice = "That file isn't text Spindle can show".into(),
                        },
                        _ => self.notice = "That file is too large to show here".into(),
                    }
                }
            }
            side_tabs::Pick::Reveal(path) => {
                if let Err(e) = reveal(&path) {
                    self.notice = format!("Could not open the folder: {e}");
                }
            }
            side_tabs::Pick::History(path) => self.open_file_history(path),
        });
        if std::mem::take(&mut self.reader.preview_requested) {
            self.reader.load(self.reader.file.clone());
            self.page = Page::Chat;
        }
        if let Some(cmd) = attachment {
            self.page = Page::Chat;
            self.send(cmd);
        }
        if self.page == Page::Chat && !detail {
            if self.view.state.bobbins.runs.contains_key(&self.view.state.chat_id) {
                self.bobbin_run_footer(ctx, layout.column);
            } else if let Some((key,m)) = crate::sync::bobbin::owner(&self.view.state,self.view.state.chat_id) {
                let back=egui::TopBottomPanel::bottom("remote-bobbin").show(ctx, |ui| {
                    chat_layout::column(ui,layout.column,|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(format!("{} · Run on {}",m.card.name,m.device));
                            ui.button("Return to Bobbin").clicked()
                        }).inner
                    })
                }).inner;
                if back {self.open_bobbin_alert(&key.to_owned());}
            } else {
                self.composer(ctx, layout.column);
            }
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(surface())
                    .inner_margin(chat_layout::margin(ctx)),
            )
            .show(ctx, |ui| {
                if detail {
                    self.render_detail_panel(ui);
                    return;
                }
                match self.page {
                    Page::Chat => {
                        let left = ui.available_rect_before_wrap().left();
                        chat_layout::column(ui, layout.column, |ui| self.conversation(ui, left));
                    }
                    Page::Subagent => chat_layout::column(ui, layout.column, |ui| self.subagent_page(ui)),
                    Page::Notes => self.notes_page(ui),
                    Page::Bobbins => self.bobbins_page(ui),
                    Page::ChatSearch => self.search_chats(ui),
                    Page::Archive => self.archive_page(ui),
                    Page::Connected => {
                        #[cfg(not(target_os = "android"))]
                        self.connected.companion.set_root(&self.root);
                        self.connected.show(ui,&self.view,&self.tx,&self.projects.recent);
                        if let Some(id)=self.connected.reopen.take() {
                            self.open_conversation(id);
                            self.focus=true;
                        }
                    }
                    Page::Attention => self.attention_page(ui),
                    Page::Queue => {
                        egui::ScrollArea::vertical().show(ui, |ui| self.queue(ui));
                    }
                    Page::Usage => {
                        egui::ScrollArea::vertical().id_salt("usage-page").show(ui, |ui| self.usage_dashboard(ui));
                    }
                    Page::Automations => {
                        egui::ScrollArea::vertical()
                            .id_salt("automations")
                            .show(ui, |ui| self.automations_page(ui));
                    }
                    Page::Settings => {
                        self.settings_page(ui);
                    }
                    Page::Projects => {
                        egui::ScrollArea::vertical().show(ui, |ui| self.projects_page(ui));
                    }
                    Page::Project if self.projects.claude.is_some() => self.preview_claude_project(ui),
                    Page::Project => {
                        egui::ScrollArea::vertical().show(ui, |ui| self.project_home(ui));
                    }
                }
            });
        conversation_ui::dismiss_hidden_popup(ctx);
        if self.page == Page::Chat {
            self.stories.show(ctx, &self.root, self.view.state.chat_id, &self.view.state.preferences.comfyui);
        }
        if !focused_chat { self.nearby_bobbins(ctx); }
        let panel_dismissed = ctx.data_mut(|data| {
            data.remove::<bool>(egui::Id::new(PANEL_BACK));
            data.remove_temp::<bool>(egui::Id::new(PANEL_DISMISSED)).unwrap_or(false)
        });
        if panel_dismissed && self.page == Page::Settings {
            self.leave_settings();
        }
        if self.page != Page::Settings || self.settings_nav.section != settings::Section::Imports {
            self.close_import_request();
        }
        let viewing = self.page == Page::Chat
            && self.view.state.thread.started
            && !self.has_detail_panel()
            && (!narrow(ctx) || !self.reader.open)
            && ctx.input(|i| i.focused);
        self.report_view(viewing.then_some(self.view.state.chat_id));
        #[cfg(target_os = "android")]
        {
            self.update_system_back(ctx);
            self.android_ime.finish_frame(ctx);
        }
    }
}

/// Save a generated file to a location the user picks. Off Windows, copy it to Downloads.
fn download_build(workspace: &Path, chat: u64, project: Option<&Path>, name: &str) -> Option<String> {
    let download = || -> anyhow::Result<Option<PathBuf>> {
        let bytes = crate::native::download_bytes(&crate::runtime::data_dir(), workspace, chat, project, name)?;
        #[cfg(target_os = "android")]
        return crate::android::download_file(name, &bytes).map(|path| Some(path.into()));
        #[cfg(not(target_os = "android"))]
        {
            let Some(target) = download_target(name) else { return Ok(None); };
            crate::native::write_executable(&target, &bytes)?;
            Ok(Some(target))
        }
    };
    match download() {
        Ok(path) => path.map(|p| format!("Downloaded to {}", crate::projects::display_path(&p))),
        Err(error) => Some(format!("Download failed: {error:#}")),
    }
}

fn download_target(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut dialog = rfd::FileDialog::new().set_file_name(name);
        if let Some(dir) = std::env::var_os("USERPROFILE")
            .map(|home| PathBuf::from(home).join("Downloads"))
            .filter(|d| d.is_dir())
        {
            dialog = dialog.set_directory(dir);
        }
        dialog.save_file()
    }
    #[cfg(not(windows))]
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Downloads").join(name))
}

fn super_download(
    name: &str,
    disk: Option<&std::path::Path>,
    snapshot: &str,
) -> anyhow::Result<Option<PathBuf>> {
    #[cfg(target_os = "android")]
    if name.ends_with(".apk") || name.ends_with(".diff") {
        let bytes = match disk {
            Some(path) => std::fs::read(path)?,
            None if name.ends_with(".diff") => snapshot.as_bytes().to_vec(),
            None => anyhow::bail!("This APK is unavailable on this device"),
        };
        return crate::android::download_file(name, &bytes).map(|path| Some(path.into()));
    }
    let bytes = match disk {
        Some(path) => std::fs::read(path)?,
        None => snapshot.as_bytes().to_vec(),
    };
    let Some(target) = download_target(name) else {
        return Ok(None);
    };
    #[cfg(target_os = "linux")]
    if name.ends_with(".diff") {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::tools::write_generated(&target, &bytes, false)?;
        return Ok(Some(target));
    }
    std::fs::write(&target, bytes)?;
    Ok(Some(target))
}

/// Open a folder in the system file manager.
impl Desktop {
    fn open_reply_file(&mut self, ctx: &egui::Context, click: reply_files::Click) {
        use reader::FileAction::*;
        if click.action == Open && click.name.ends_with('/') {
            self.reader.open_chat_folder(&click.name);
            return;
        }
        if let Some((_, index)) = attachments::slot(&click.name)
            && let Some(Some(image)) = self.transcript.file_images.get(&click.name) {
            self.reader.open_image(format!("Attached image {}", index.saturating_add(1)), image.clone(), None);
            return;
        }
        let disk = click.disk(&self.view.state, &self.root);
        let reply_files::Click { name, snapshot, action, models, .. } = click;
        if disk.is_none() && snapshot.is_none() {
            if action == Download && let Some(build) = crate::native::download_name(&name) {
                let state = &self.view.state;
                if let Some(notice) = download_build(&self.root, state.chat_id, state.thread.project.as_deref(), build) {
                    self.notice = notice;
                }
            } else {
                self.notice = format!("File is unavailable in this chat or workspace: {name}");
            }
            return;
        }
        let basename = name.rsplit(['/', '\\']).next().unwrap_or(&name);
        match action {
            Open if crate::model_preview::is_model(Path::new(&name))
                || crate::model_preview::source_hint(&crate::documents::extension(Path::new(&name))).is_some()
                || matches!(crate::documents::extension(Path::new(&name)).as_str(),
                "log" | "cfg" | "ini" | "gd" | "gdshader" | "gdshaderinc"
                | "godot" | "tscn" | "scn" | "ctex" | "res" | "tres" | "import") => {
                self.reader.review_output(name, disk, snapshot.unwrap_or_default(),models);
            }
            Open if image_artifact(&name) => {
                let image = self.transcript.file_images.get(&name).cloned().flatten().or_else(|| {
                    let path = disk.as_ref()?;
                    let pixels = artifact_thumbnail(path, std::fs::metadata(path).ok()?.len())?;
                    Some(ctx.load_texture(&name, pixels, egui::TextureOptions::LINEAR))
                });
                if let Some(image) = image {
                    self.reader.open_image(name, image, disk);
                } else {
                    self.notice = format!("Could not preview {name}");
                }
            }
            Open if crate::html_preview::is_html(Path::new(&name)) => match disk {
                Some(path) => self.reader.load(path),
                None => self.reader.open_html(name, snapshot.unwrap_or_default(), None),
            },
            Open if crate::documents::readable(&name) => match disk {
                Some(path) => self.reader.load(path),
                None => self.reader.load_snapshot(name, snapshot.unwrap_or_default()),
            },
            Open | Source => {
                let text = disk.as_ref().and_then(|path| {
                    let metadata = std::fs::metadata(path).ok()?;
                    (metadata.len() <= 2 * 1024 * 1024).then(|| std::fs::read_to_string(path).ok()).flatten()
                }).or(snapshot);
                if let Some(text) = text {
                    self.reader.open_output(name, text);
                    self.reader.preview.set_disk(disk);
                    self.reader.preview.show_source();
                } else {
                    self.notice = format!("Source preview is unavailable for {name}. Use Download to save the file.");
                }
            }
            Edit => {
                match disk {
                    Some(path) => self.reader.load_document(path),
                    None => self.reader.load_snapshot(name, snapshot.unwrap_or_default()),
                }
                self.reader.edit_when_loaded = true;
            }
            History => match disk {
                Some(path) => self.open_file_history(path),
                None => self.notice = "Save this chat snapshot as a file to track its versions.".into(),
            },
            Download => {
                self.notice = match super_download(basename, disk.as_deref(), snapshot.as_deref().unwrap_or("")) {
                    Ok(Some(path)) => format!("Downloaded to {}", crate::projects::display_path(&path)),
                    Ok(None) => String::new(),
                    Err(error) => format!("Download failed: {error:#}"),
                };
            }
            Reveal => {
                self.notice = match disk {
                    Some(path) => reveal(&path).map(|()| String::new()).unwrap_or_else(|e| format!("Could not open the folder: {e}")),
                    None => "Save a copy of this chat snapshot to open its containing folder.".into(),
                };
            }
            CopyPath => {
                if let Some(path) = disk {
                    ctx.copy_text(crate::projects::display_path(&path));
                    self.notice = "Path copied".into();
                } else {
                    self.notice = "Save a copy of this chat snapshot to copy a workspace path.".into();
                }
            }
            ImageTask(task) => match (image_tasks::quick_command(task, &name), disk) {
                (Some(command), _) => {
                    self.send(command);
                    self.notice = format!("{}…", task.label());
                }
                (None, Some(path)) => self.open_image_editor(ctx, task, name, crate::comfy::Source::read(&path)),
                (None, None) => self.notice = format!("{name} isn't saved in this chat or workspace"),
            },
            SaveCopy => {
                let state = &self.view.state;
                let files_root = state.files_root(&self.root, state.chat_id);
                self.notice = match crate::artifacts::save(&files_root, state.chat_id, basename, snapshot.as_deref().unwrap_or("")) {
                    Ok(path) => {
                        ctx.copy_text(crate::projects::display_path(&path));
                        format!("Saved {} · path copied", path.display())
                    }
                    Err(error) => error.to_string(),
                };
            }
        }
    }

    fn open_file_history(&mut self, path: PathBuf) {
        if let Err(error) = self.reader.open_history(path, &self.view.state, &self.root) {
            self.notice = format!("{error:#}");
        }
    }

    /// Speech settings, with models picked from what Ollama reports.
    fn speech_settings(&self) -> crate::speech::Settings {
        let local = |set: &std::collections::BTreeSet<String>| -> Vec<String> {
            set.iter()
                .filter(|m| route(m).0 == "ollama")
                .cloned()
                .collect()
        };
        crate::speech::Settings::from(
            &self.view.state.preferences,
            &local(&self.view.speech),
            &local(&self.view.audio),
        )
    }

    fn poll_voice(&mut self, ctx: &egui::Context) {
        let target=self.voice.dictation_chat.unwrap_or(self.view.state.chat_id);
        let here=target==self.view.state.chat_id;
        if !here && self.voice.recording().is_some() {
            self.voice.stop_recording(ctx);
        }
        let polled = self.voice.poll(ctx);
        if let Some(text) = polled.dictated {
            if text.is_empty() {
                self.notice = "No speech was heard in the recording".into();
            } else if here || self.view.state.thread_data(target).is_some() {
                let draft=if here {&mut self.draft} else {self.drafts_by_thread.entry(target).or_default()};
                if !draft.is_empty() && !draft.ends_with([' ', '\n']) {
                    draft.push(' ');
                }
                draft.push_str(&text);
                if here {self.focus = true;}
            }
        }
        for (chat, name, text) in polled.attached {
            let files = self.paste_drafts.files.entry(chat).or_default();
            let title = format!("{name} (transcript)");
            files.retain(|f| f.name != title);
            files.push(paste::Draft {
                name: title,
                body: if text.is_empty() {
                    "(No speech was heard in this recording.)".into()
                } else {
                    text
                },
            });
            self.notice =
                format!("Transcribed {name}. The transcript goes with your next message.");
        }
        if let Some(e) = polled.error {
            self.notice = e;
        }
        let state = &self.view.state;
        if state.preferences.read_aloud && self.voice.recording().is_none()
            && let Some(i) = self
                .voice
                .should_read(state.chat_id, &state.history, self.view.reply_in(state.chat_id).is_some())
        {
            let text = state.history[i].content.clone();
            let at = (state.chat_id, i);
            let settings = self.speech_settings();
            if !settings.tts_model.is_empty() {
                self.voice.speak(ctx, settings, text, at);
            }
        }
    }

    /// Files attached to and made in the current chat, for the side panel's Files tab.
    fn chat_file_scan(state: &crate::state::State, workspace: &Path) -> impl FnOnce() -> Vec<side_tabs::ChatFile> + use<> {
        let chat = state.chat_id;
        let project = state.thread.project.clone();
        let bobbin = state.bobbins.runs.contains_key(&chat);
        let workspace = workspace.to_owned();
        let mut seen = std::collections::BTreeSet::new();
        let mut rows = vec![];
        let mut add = |name: &str, input: bool, text: &str, preview: bool| {
            if seen.insert((input, name.to_owned())) {
                rows.push((name.to_owned(), input, text.to_owned(), preview));
            }
        };
        for (index, message) in state.history.iter().enumerate() {
            if message.role == "user" {
                if let Some(t) = state.thread.turns.get(&(index + 1)) {
                    for p in &t.pastes {
                        add(&p.path, true, &p.text, false);
                    }
                }
            } else if let Some(t) = state.thread.turns.get(&index) {
                for a in &t.artifacts {
                    add(&a.path, false, &a.text, false);
                }
                for name in t.model_previews.iter().chain(&t.file_previews) {
                    add(name,false,"",true);
                }
                for a in &t.html_previews {
                    add(&a.path, false, &a.text, true);
                }
                for name in &t.files {
                    if name != "_spindle_run.py" {
                        add(name, false, "", false);
                    }
                }
            }
        }
        move || {
            if rows.is_empty() { return vec![]; }
            let root = crate::threads::files_root(&workspace, project.as_deref().filter(|_| !bobbin));
            let preview_root = if rows.iter().any(|(_, _, _, preview)| *preview) {
                match &project {
                    Some(p) => Some(crate::engine::sandbox_copy(chat, p).unwrap_or_else(|| p.clone())),
                    None => crate::artifacts::folder(&root, chat).ok(),
                }
            } else { None };
            rows.into_iter().map(|(name, input, text, preview)| {
                let disk = if preview { preview_root.as_ref().and_then(|p| resolve_preview(p, &name)) }
                    else { crate::artifacts::existing_file(&root, chat, &name).ok() };
                let size = if text.is_empty() { disk.as_ref().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len() as usize) }
                    else { text.len() };
                let changed = crate::file_history::is_patch(Path::new(&name)) || disk.as_ref().is_some_and(|p|
                    crate::file_history::History::for_path(p).is_ok_and(|history| history.has_versions()));
                side_tabs::ChatFile { name, input, text, disk, size, changed }
            }).collect()
        }
    }
}

fn preview_disk(state: &crate::state::State, workspace: &Path, name: &str) -> Option<PathBuf> {
    let (root, project) = crate::engine::tool_folder(state, state.chat_id, Some(workspace))?;
    if project && let Some(copy) = crate::engine::sandbox_copy(state.chat_id, &root) {
        return resolve_preview(&copy, name);
    }
    resolve_preview(&root, name)
}

fn resolve_preview(root: &Path, name: &str) -> Option<PathBuf> {
    if crate::model_preview::reader_file(Path::new(name)) {
        let path = crate::model_preview::validate(root, name).ok()?;
        return (crate::model_preview::reader_file(&path) && path.is_file()).then_some(path);
    }
    if crate::model_preview::is_model(Path::new(name)){
        let path=crate::model_preview::validate(root,name).ok()?;
        return (crate::model_preview::is_model(&path) && path.is_file()).then_some(path);
    }
    let (path, inside) = crate::tools::resolve(root, name).ok()?;
    (inside && path.is_file() && crate::html_preview::is_html(&path)).then_some(path)
}

fn reveal_folder(path: &std::path::Path) -> std::io::Result<()> {
    let path = path.canonicalize()?;
    if !path.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotADirectory, "Choose a folder"));
    }
    #[cfg(windows)]
    return shell_open_target(&crate::projects::display_path(&path));
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
        Ok(())
    }
}

#[cfg(windows)]
fn shell_open_target(target: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::RPC_E_CHANGED_MODE,
            System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
            UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        };
        let wide: Vec<u16> = target
            .encode_utf16()
            .chain([0])
            .collect();
        let apartment = unsafe { CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
        if apartment < 0 && apartment != RPC_E_CHANGED_MODE {
            return Err(std::io::Error::from_raw_os_error(apartment));
        }
        let result = unsafe {
            let null = std::ptr::null();
            let result = ShellExecuteW(std::ptr::null_mut(), null, wide.as_ptr(), null, null, SW_SHOWNORMAL);
            if apartment >= 0 {
                CoUninitialize();
            }
            result as isize
        };
        if result <= 32 {
            return Err(std::io::Error::other(format!("Windows could not open this location (error {result})")));
        }
    }
    Ok(())
}

/// Open the file's containing folder in the system file manager.
fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    let folder = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "The file has no containing folder")
    })?;
    reveal_folder(folder)
}

#[cfg(test)]
mod transcript_tests {
    use super::*;
    mod performance;
    mod cached_pages;

    pub(super) fn fixture(dir: &Path, messages: usize) -> (egui::Context, Desktop) {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.into(), tx, rx, preview, Accent::Blue);
        for index in 0..messages {
            let role = if index % 2 == 0 { "user" } else { "assistant" };
            let body = format!("## Message {index}\n\n{}\n\n- First step\n- Second step\n\n```rust\nfn main() {{}}\n```",
                "A paragraph with **bold text**, a [link](https://example.com), and `a code span`. ".repeat(8));
            app.view.state.history.push(crate::ollama::Message::new(role, body));
        }
        (ctx, app)
    }

    fn draw(ctx: &egui::Context, app: &mut Desktop, frame: usize, events: Vec<egui::Event>) -> egui::FullOutput {
        draw_at_width(ctx, app, frame, events, 1150.)
    }

    fn draw_at_width(ctx: &egui::Context, app: &mut Desktop, frame: usize, events: Vec<egui::Event>, width: f32) -> egui::FullOutput {
        draw_at_size(ctx, app, frame, events, egui::vec2(width, 760.))
    }

    fn draw_at_size(ctx: &egui::Context, app: &mut Desktop, frame: usize, events: Vec<egui::Event>, size: egui::Vec2) -> egui::FullOutput {
        ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(frame as f64 / 30.),
            events,
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.conversation(ui, ui.max_rect().left()));
        })
    }

    #[test]
    fn run_dashboard_shows_one_record_across_tool_steps_and_renders_at_phone_width() {
        let tmp = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(tmp.path(), 4);
        let s = &mut app.view.state;
        let now = crate::automation::now();
        s.run_usage.insert(42, crate::state::RunUsage { started_at: now, calls: 2, ..Default::default() });
        for row in [1, 3] {
            s.thread.turns.insert(row, crate::state::Turn {
                run_id: Some(42), reply_at: Some(now), model: "one".into(), ..Default::default()
            });
        }
        s.automation.runs.insert(42, crate::automation::ScheduleRun {
            id: 42, schedule: 6, chat: s.chat_id, title: "Daily check".into(), model: "one".into(),
            due: now - 5, started: now, finished: Some(now), status: crate::automation::RunStatus::Done,
            detail: "Saved the answer".into(),
        });
        app.tasks.tab = 3;
        assert_eq!(runs::record_count(&app.view), 1);
        for width in [390., 1100.] {
            let output = ctx.run(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 790.))),
                ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.automations_page(ui);
                    assert!(ui.min_rect().width() <= width);
                });
            });
            for label in ["Runs", "Health", "Daily check", "Timeline", "View result in chat"] {
                assert!(visible_text(&output, label).is_some(), "missing {label} at {width}");
            }
        }
    }

    pub(super) fn visible_text(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        visible_text_rect(output, label).map(|rect| rect.center())
    }

    fn visible_text_rect(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        fn find(shape: &egui::Shape, clip: egui::Rect, label: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    let visible = text.galley.rect.translate(text.pos.to_vec2()).intersect(clip);
                    visible.is_positive().then_some(visible)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, clip, label)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|shape| find(&shape.shape, shape.clip_rect, label))
    }

    #[test]
    fn narrow_empty_remote_chat_shows_progress_and_stop_instead_of_starters() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        app.view.remote_threads.insert(app.view.state.chat_id, submission::tests::watched_chat());
        draw_at_width(&ctx, &mut app, 0, vec![], 390.);
        let output = draw_at_width(&ctx, &mut app, 1, vec![], 390.);
        assert!(visible_text(&output, "Responding · Office PC").is_some());
        assert!(visible_text(&output, "Stop").is_some());
        assert!(visible_text(&output, "Plan a task").is_none());
    }

    #[test]
    fn mobile_sidebar_tabs_keep_their_scroll_position_and_open_the_last_chat() {
        use egui::{Event, PointerButton, TouchPhase};

        for size in [egui::vec2(360., 640.), egui::vec2(600., 320.)] {
            let dir = tempfile::tempdir().unwrap();
            let (ctx, mut app) = fixture(dir.path(), 0);
            let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
            app.tx = tx;
            for id in 10..50 {
                let mut chat = crate::state::Conversation::default();
                chat.thread.title = format!("Chat {id}");
                if id >= 30 {
                    chat.thread.project = Some(dir.path().join("Drawings"));
                }
                app.view.state.chats.insert(id, chat);
            }
            let mut draw = |events| ctx.run(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            }, |ctx| app.sidebar(ctx));
            let touch = |phase, pos| {
                let mut events = vec![Event::Touch {
                    device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None,
                }, Event::PointerMoved(pos)];
                if matches!(phase, TouchPhase::Start | TouchPhase::End) {
                    events.push(Event::PointerButton {
                        pos, button: PointerButton::Primary, pressed: phase == TouchPhase::Start,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                if phase == TouchPhase::End { events.push(Event::PointerGone); }
                events
            };
            draw(vec![]);
            let before = draw(vec![]);
            let chats = sidebar::target(&ctx, "Chats").center();
            let projects = sidebar::target(&ctx, "Projects").center();
            let footer = visible_text(&before, "Settings").unwrap();
            assert!(visible_text(&before, "Chat 49").is_none());
            if size.y >= 640. {
                assert!(visible_text(&before, "Chat 29").is_some(), "show chats without a swipe");
            }
            assert!(visible_text(&before, "Chat 10").is_none());

            let mut frame = before;
            for _ in 0..20 {
                let from = egui::pos2(chats.x, footer.y - 45.);
                let to = egui::pos2(from.x, chats.y + 29.);
                draw(touch(TouchPhase::Start, from));
                draw(touch(TouchPhase::Move, from.lerp(to, 0.5)));
                draw(touch(TouchPhase::Move, to));
                draw(touch(TouchPhase::End, to));
                frame = draw(vec![]);
                if visible_text(&frame, "Chat 10").is_some() { break; }
            }
            assert_eq!(sidebar::target(&ctx, "Chats").center(), chats);
            assert_eq!(visible_text(&frame, "Settings"), Some(footer));
            let last = visible_text(&frame, "Chat 10").expect("oldest chat above the footer");
            assert!(last.y < footer.y);
            // Let touch momentum settle before tapping the row.
            for _ in 0..45 { draw(vec![]); }
            draw(touch(TouchPhase::Start, projects));
            draw(touch(TouchPhase::End, projects));
            frame = draw(vec![]);
            assert!(visible_text(&frame, "Drawings  ·  20").is_some(), "project at {size:?}");
            assert!(visible_text(&frame, "Chat 10").is_none());
            if size.y >= 640. {assert!(visible_text(&frame, "Chat 49").is_some());}
            draw(touch(TouchPhase::Start, chats));
            draw(touch(TouchPhase::End, chats));
            frame = draw(vec![]);
            let last = visible_text(&frame, "Chat 10").unwrap();
            draw(touch(TouchPhase::Start, last));
            draw(touch(TouchPhase::End, last));
            assert_eq!(commands.try_recv().unwrap(), "/open 10");
        }
    }

    #[test]
    fn late_synced_exchange_appears_in_place_without_rewriting_the_active_chat() {
        use crate::ollama::Message;
        use crate::sync::{adapter::{BranchInfo, SyncState}, space::Space};
        for width in [390., 1150.] {
            let dir = tempfile::tempdir().unwrap();
            let (ctx, mut app) = fixture(dir.path(), 0);
            let state = &mut app.view.state;
            state.history.extend([Message::new("user", "Local question"), Message::new("assistant", "Local answer")]);
            state.thread.turns.entry(1).or_default().request_at = Some(200);
            state.space = Some(SyncState::new(Space::create("Desktop", None).unwrap().id));
            draw_at_width(&ctx, &mut app, 0, vec![], width);
            let before = app.view.state.clone();
            let chat = before.chat_id;
            app.view.state.space.as_mut().unwrap().branches.insert(chat, vec![BranchInfo {
                id: "other".into(),
                device_name: "Phone".into(),
                messages: vec![Message::new("user", "Earlier question"), Message::new("assistant", "Late answer")],
                info: [(1, serde_json::json!({"request_at":100, "reply_at":300}))].into(),
                ..Default::default()
            }]);
            app.transcript.observe(&before, &app.view.state);
            let output = draw_at_width(&ctx, &mut app, 1, vec![], width);
            let y = |text| visible_text(&output, text).unwrap_or_else(|| panic!("missing {text} at {width}")).y;
            assert!(y("Earlier question") < y("Late answer"));
            assert!(y("Late answer") < y("Local question"));
            assert_eq!(app.view.state.history, before.history);
            app.transcript.observe(&app.view.state, &before);
            app.view.state = before;
            let output = draw_at_width(&ctx, &mut app, 2, vec![], width);
            assert!(visible_text(&output, "Late answer").is_none());
        }
    }

    #[test]
    fn synced_prompt_conflicts_use_the_inline_version_picker() {
        use crate::ollama::Message;
        use crate::sync::{adapter::{BranchInfo, SyncState}, space::Space};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        let chat = app.view.state.chat_id;
        app.view.state.history.extend([
            Message::new("user", "Original prompt"),
            Message::new("assistant", "Original reply"),
        ]);
        let mut sync = SyncState::new(Space::create("Desktop", None).unwrap().id);
        sync.branches.insert(chat, vec![BranchInfo {
            id: "ffff".into(),
            device_name: "Phone".into(),
            messages: vec![Message::new("user", "Another prompt"), Message::new("assistant", "Another reply")],
            ..Default::default()
        }]);
        app.view.state.space = Some(sync);
        draw_at_width(&ctx, &mut app, 0, vec![], 400.);
        let output = draw_at_width(&ctx, &mut app, 1, vec![], 400.);
        assert!(visible_text(&output, "1/2").is_some());
        assert!(visible_text(&output, "Branch from Phone").is_none());
        let pos = visible_text(&output, "›").unwrap();
        for (i, pressed) in [true, false].into_iter().enumerate() {
            draw_at_width(&ctx, &mut app, i + 2, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }], 400.);
        }
        assert_eq!(commands.try_recv().unwrap(), format!("/branch version {chat} ffff"));
    }

    #[test]
    fn a_build_link_in_the_transcript_dispatches_a_download() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        app.view.state.history.extend([
            crate::ollama::Message::new("user", "Build this"),
            crate::ollama::Message::new(
                "assistant",
                "[Download the executable](sandbox:/mnt/data/artifacts/builds/example.exe)",
            ),
        ]);
        draw(&ctx, &mut app, 0, vec![]);
        let output = draw(&ctx, &mut app, 1, vec![]);
        let pos = visible_text(&output, "Download the executable").unwrap();
        for (index, pressed) in [true, false].into_iter().enumerate() {
            draw(&ctx, &mut app, index + 2, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }]);
        }
        assert!(app.notice.starts_with("Download failed: Build output is unavailable"), "{}", app.notice);
    }

    #[test]
    fn long_tool_run_can_collapse_in_place_and_jump_to_the_latest_message() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 70);
        let chat = app.view.state.chat_id;
        for row in 1..=32 {
            app.view.state.history[row].role = "assistant".into();
            app.view.state.history[row].content.clear();
            app.view.state.thread.turns.entry(row).or_default().tool = Some(crate::state::ToolNote {
                summary: format!("Tool step {row}"), status: "Done".into(),
            });
        }
        app.open_steps.insert((chat, 1));
        draw(&ctx, &mut app, 0, vec![]);
        app.transcript_scroll_to = Some((chat, 600.));
        let out = draw(&ctx, &mut app, 1, vec![]);
        let collapse = visible_text(&out, "Collapse steps").expect("The open run should be collapsible from the middle");
        let click = |app: &mut Desktop, frame, pos| {
            for (offset, pressed) in [true, false].into_iter().enumerate() {
                draw(&ctx, app, frame + offset, vec![Event::PointerMoved(pos), Event::PointerButton {
                    pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                }]);
            }
        };
        click(&mut app, 2, collapse);
        assert!(!app.open_steps.contains(&(chat, 1)));
        let out = draw(&ctx, &mut app, 4, vec![]);
        let latest = visible_text(&out, "Scroll to latest").expect("The conversation is scrolled up");
        click(&mut app, 5, latest);
        draw(&ctx, &mut app, 7, vec![]);
        let bottom = draw(&ctx, &mut app, 8, vec![]);
        assert!(visible_text(&bottom, "Message 69").is_some());
        assert!(visible_text(&bottom, "Scroll to latest").is_none());
    }

    #[test]
    fn conversation_marks_jump_to_an_older_prompt_through_virtual_rows() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 150);
        app.view.state.thread.tool_results.insert(0);
        let marks = |output: &egui::FullOutput| {
            output.shapes.iter().filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(shape) if shape.rect.center().x < 28. && shape.rect.width() == 6.
                    && shape.rect.height() == 2. => Some(shape.rect.center()),
                _ => None,
            }).collect::<Vec<_>>()
        };
        draw(&ctx, &mut app, 0, vec![]);
        let latest = draw(&ctx, &mut app, 1, vec![]);
        assert!(visible_text(&latest, "Message 149").is_some());
        assert!(visible_text(&latest, "Message 2").is_none());
        let pos = marks(&latest).into_iter().min_by(|a, b| a.y.total_cmp(&b.y)).expect("Conversation marks");
        for (i, pressed) in [true, false].into_iter().enumerate() {
            draw(&ctx, &mut app, 2 + i, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }]);
        }
        assert_eq!(app.transcript.rail.jump, Some(2), "Tool results are excluded from the rail");
        draw(&ctx, &mut app, 4, vec![]);
        let earlier = draw(&ctx, &mut app, 5, vec![]);
        assert!(visible_text(&earlier, "Message 2").is_some());
        assert!(visible_text(&earlier, "Message 149").is_none());
        assert!(marks(&draw_at_width(&ctx, &mut app, 6, vec![], 500.)).is_empty());
    }

    #[test]
    fn activity_folds_intermediate_progress_but_keeps_approval_and_answer_visible() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        for (role, text) in [
            ("user", "Check the project"),
            ("assistant", "I’ll check the source first."),
            ("user", "Tool result · Scan source\nContents of the source"),
            ("assistant", ""),
            ("user", "Tool result · List tests\nTest file names"),
            ("assistant", "I found the bug in the tail-growth logic."),
            ("user", "Tool result · Fix source\nPatch applied"),
            ("assistant", "The fix is ready."),
        ] {
            app.view.state.history.push(crate::ollama::Message::new(role, text));
        }
        let thread = &mut app.view.state.thread;
        thread.tool_results.extend([2, 4, 6]);
        for (index, summary) in [(1, "Scan source"), (3, "List tests"), (5, "Fix source")] {
            thread.turns.entry(index).or_default().tool = Some(crate::state::ToolNote {
                summary: summary.into(),
                status: "Done".into(),
            });
        }
        thread.turns.get_mut(&1).unwrap().call = Some(r#"{"name":"read","args":{"path":"source.rs"}}"#.into());
        thread.turns.get_mut(&3).unwrap().permissions.push(crate::state::PermissionEvent { trust: None,
            time: 123, request: Some(9), tool: "setup".into(),
            decision: crate::state::PermissionDecision::Approved(crate::policy::Level::Once),
            sandbox_prerequisite: None,
        });
        draw(&ctx, &mut app, 0, vec![]);
        let closed = draw(&ctx, &mut app, 1, vec![]);
        assert!(visible_text(&closed, "I’ll check the source first.").is_none());
        assert!(visible_text(&closed, "I found the bug in the tail-growth logic.").is_none());
        assert!(visible_text(&closed, "The fix is ready.").is_some());
        assert!(visible_text(&closed, "Result · Scan source").is_none());
        assert!(visible_text(&closed, "List tests · Done").is_none());
        assert!(visible_text(&closed, "Approved once · Set up the sandbox").is_some());

        let chat = app.view.state.chat_id;
        app.open_steps.insert((chat, 1));
        let expanded = draw_at_width(&ctx, &mut app, 2, vec![], 400.);
        let step = visible_text(&expanded, "Scan source · Done").unwrap();
        assert!(visible_text(&expanded, "List tests · Done").is_some());
        assert!(visible_text(&expanded, "Response").is_none());
        let first = visible_text(&expanded, "I’ll check the source first.").unwrap();
        let second = visible_text(&expanded, "I found the bug in the tail-growth logic.").unwrap();
        assert!(first.y < step.y && step.y < second.y);
        let pos = egui::pos2(366., step.y);
        for (frame, pressed) in [(3, true), (4, false)] {
            draw_at_width(&ctx, &mut app, frame, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }], 400.);
        }
        let details = draw_at_width(&ctx, &mut app, 5, vec![], 400.);
        for text in ["Request", "Tool", "read", "Arguments", "Response", "Tool result · Scan source\nContents of the source"] {
            assert!(visible_text(&details, text).is_some(), "Missing {text}");
        }
        assert!(visible_text(&details, "Tool result · List tests\nTest file names").is_none());
        assert!(visible_text(&details, "Result · Scan source").is_none());
    }

    #[test]
    fn a_folded_tool_run_shows_edit_totals_and_opens_the_diff() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        for (role, body) in [("user", "Update these files"), ("assistant", "Applying the updates"),
            ("user", "Tool result"), ("assistant", "The updates are ready")] {
            app.view.state.history.push(crate::ollama::Message::new(role, body));
        }
        app.view.state.thread.tool_results.insert(2);
        let turn = app.view.state.thread.turns.entry(1).or_default();
        turn.tool = Some(crate::state::ToolNote { summary: "Apply edits".into(), status: "Done".into() });
        turn.edits = (1..=4).map(|n| crate::edit_summary::Edit::between(&format!("file-{n}.txt"), b"before\n", b"after\nadded\n")).collect();
        let patch = turn.edits[0].patch.as_deref().unwrap().lines().map(|line| format!("{line}\n")).collect::<String>();
        draw(&ctx, &mut app, 0, vec![]);
        let out = draw(&ctx, &mut app, 1, vec![]);
        for label in ["Edited 4 files", "+8", "−4", "Show 1 more file"] {
            assert!(visible_text(&out, label).is_some(), "Missing {label}");
        }
        let removed = visible_text_rect(&out, "−4").unwrap();
        let pos = egui::pos2(removed.right() + ctx.style().spacing.item_spacing.x + 16., removed.center().y);
        let click = |app: &mut Desktop, frame| {
            for (offset, pressed) in [true, false].into_iter().enumerate() {
                draw(&ctx, app, frame + offset, vec![Event::PointerMoved(pos), Event::PointerButton {
                    pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                }]);
            }
        };
        click(&mut app, 2);
        let out = draw(&ctx, &mut app, 4, vec![]);
        assert!(visible_text(&out, &patch).is_some());
        click(&mut app, 5);
        let out = draw(&ctx, &mut app, 7, vec![]);
        assert!(visible_text(&out, &patch).is_none());
    }

    #[test]
    fn model_tool_card_opens_in_the_reader() {
        use egui::{Event,Modifiers,PointerButton};
        let tmp=tempfile::tempdir().unwrap();
        let project=tmp.path().canonicalize().unwrap();
        let (ctx, mut app)=fixture(&project,0);
        app.view.state.thread.project=Some(project.clone());
        std::fs::write(project.join("wheel.obj"),"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3").unwrap();
        for (role,text) in [("user","Show me the model"),("assistant","Here it is.")] {
            app.view.state.history.push(crate::ollama::Message::new(role,text));
        }
        app.view.state.thread.turns.entry(1).or_default().model_previews.push("wheel.obj".into());
        draw_at_width(&ctx,&mut app,0,vec![],420.);
        let out=draw_at_width(&ctx,&mut app,1,vec![],420.);
        let pos=visible_text_rect(&out,"View 3D").unwrap().center();
        for (frame,pressed) in [(2,true),(3,false)]{
            draw_at_width(&ctx,&mut app,frame,vec![Event::PointerMoved(pos),Event::PointerButton{
                pos,button:PointerButton::Primary,pressed,modifiers:Modifiers::NONE,
            }],420.);
        }
        assert!(app.reader.reviewing());
    }

    #[test]
    fn an_edited_html_row_keeps_actions_on_the_right_and_opens_the_project_file() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().canonicalize().unwrap();
        let (ctx, mut app) = fixture(&project, 0);
        let name = "site/index.html";
        let body = "<title>Latest project version</title>";
        std::fs::create_dir(project.join("site")).unwrap();
        std::fs::write(project.join(name), body).unwrap();
        app.view.state.thread.project = Some(project.clone());
        for (role, text) in [
            ("user", "Update the page"), ("assistant", "Editing"),
            ("user", "Tool result"), ("assistant", "It’s ready.\n\nSaved file: site/index.html"),
        ] {
            app.view.state.history.push(crate::ollama::Message::new(role, text));
        }
        app.view.state.thread.tool_results.insert(2);
        let turn = app.view.state.thread.turns.entry(1).or_default();
        turn.tool = Some(crate::state::ToolNote { summary: "Edit index.html".into(), status: "Done".into() });
        turn.edits.push(crate::edit_summary::Edit::between(name, b"old\n", body.as_bytes()));
        app.view.state.thread.turns.entry(3).or_default().html_previews.push(crate::state::Attachment {
            path: name.into(), text: "<title>Old snapshot</title>".into(),
        });
        let width = 400.;
        draw_at_width(&ctx, &mut app, 0, vec![], width);
        let out = draw_at_width(&ctx, &mut app, 1, vec![], width);
        let filename = visible_text_rect(&out, name).unwrap();
        let preview = visible_text_rect(&out, "Preview").unwrap();
        let more = visible_text_rect(&out, "More").unwrap();
        assert!(filename.right() < preview.left() && preview.right() < more.left());
        assert!((filename.center().y - more.center().y).abs() < 3.);
        assert!(visible_text(&out, "Download…").is_none());
        assert!(visible_text(&out, "It’s ready.").unwrap().y < filename.center().y);
        let pos = preview.center();
        for (frame, pressed) in [(2, true), (3, false)] {
            draw_at_width(&ctx, &mut app, frame, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }], width);
        }
        assert!(app.reader.open && app.reader.browser.showing_html());
    }

    #[test]
    fn gallery_thumbnails_stack_in_a_column_beside_the_preview() {
        let ctx = egui::Context::default();
        apply_style(&ctx, false, 18);
        let textures: Vec<_> = (0..4).map(|i| ctx.load_texture(format!("t{i}"), egui::ColorImage::new([200, 200], egui::Color32::GRAY), Default::default())).collect();
        let names = ["a.png", "b.png", "c.png", "d.png"];
        let images: Vec<(&str, &egui::TextureHandle)> = names.iter().copied().zip(textures.iter()).collect();
        let output = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 900.))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                artifact_gallery(ui, egui::Id::new("g"), &images);
            });
        });
        // Every drawn image: the preview, then the four thumbnails.
        let mut rects: Vec<egui::Rect> = output.shapes.iter().filter_map(|c| match &c.shape {
            egui::Shape::Rect(rect) if rect.fill_texture_id() != egui::TextureId::default() => Some(rect.rect),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds()),
            _ => None,
        }).collect();
        rects.sort_by(|a, b| a.width().total_cmp(&b.width()));
        let thumbs = &rects[..4];
        let x = thumbs[0].center().x;
        assert!(thumbs.iter().all(|r| (r.center().x - x).abs() < 1.), "{thumbs:?}");
        let mut ys: Vec<f32> = thumbs.iter().map(|r| r.center().y).collect();
        ys.sort_by(f32::total_cmp);
        assert!(ys.windows(2).all(|w| w[1] - w[0] > 30.), "{ys:?}");
    }

    #[test]
    fn a_made_image_carries_its_own_actions_in_place_of_the_files_card() {
        let ctx = egui::Context::default();
        apply_style(&ctx, false, 18);
        let texture = ctx.load_texture("turkey", egui::ColorImage::new([300, 200], egui::Color32::BROWN), Default::default());
        let images = std::collections::HashMap::from([("turkey-2.png".to_owned(), Some(texture))]);
        let mut turn = crate::state::Turn::default();
        turn.files.push("turkey-2.png".into());
        turn.files.push("notes.md".into());
        let mut card = egui::Rect::NOTHING;
        let output = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 900.))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut files = reply_files::Summary::default();
                files.add_turn(1, &turn);
                let top = ui.cursor().min;
                let _ = show_reply_images(ui, &mut files, &images, None, None);
                card = egui::Rect::from_min_max(top, ui.cursor().min);
                assert!(files.shown.contains("turkey-2.png"));
                let _ = notes::file_summary(ui, &files, true);
            });
        });
        let texts: Vec<String> = output.shapes.iter().filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        }).collect();
        let count = |label: &str| texts.iter().filter(|t| *t == label).count();
        assert_eq!(count("turkey-2.png"), 1, "the image is listed once, under itself: {texts:?}");
        assert_eq!(count("Edit image"), 1, "{texts:?}");
        assert_eq!(count("Open"), 1, "{texts:?}");
        assert_eq!(count("Files"), 1, "other files keep their card");
        // The image's actions sit at the right edge of a card as wide as the image, not the pane.
        let more = output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == "More" => Some(text.pos.x + text.galley.size().x),
            _ => None,
        }).unwrap();
        assert!(more > card.left() + 250. && more < card.left() + 320., "{more}");
    }

    #[test]
    fn file_summary_actions_fit_the_visible_pane_at_different_scales() {
        use egui::{Event, Modifiers, PointerButton, Pos2, Rect, ViewportId};
        let name = "generated/a-long-project-directory/a-long-name-for-the-preview.html";
        let mut turn = crate::state::Turn::default();
        turn.edits.push(crate::edit_summary::Edit::between(name, b"old\n", b"new\n"));
        let mut files = reply_files::Summary::default();
        files.add_turn(1, &turn);
        for (right, scale, primary_label, more_label) in [
            (440., 1., "Preview", "More"),
            (190., 1.5, "Preview", "More"),
            (157., 1.5, "↗", "…"),
            (87., 2., "↗", "…"),
        ] {
            let ctx = egui::Context::default();
            apply_style(&ctx, false, 18);
            let padding = ctx.style().spacing.button_padding;
            let draw = |events| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(500., 500.))),
                    events,
                    ..Default::default()
                };
                input.viewports.get_mut(&ViewportId::ROOT).unwrap().native_pixels_per_point = Some(scale);
                let mut clicked = None;
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_min_width(640.);
                        let mut clip = ui.clip_rect();
                        clip.max.x = right;
                        ui.set_clip_rect(clip);
                        clicked = notes::file_summary(ui, &files, true).0;
                    });
                });
                (output, clicked)
            };
            draw(vec![]);
            let (output, _) = draw(vec![]);
            let control = |label: &str| {
                output.shapes.iter().find_map(|item| match &item.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        let text_rect = text.galley.rect.translate(text.pos.to_vec2());
                        let button = text_rect.expand2(padding);
                        assert!(item.clip_rect.contains_rect(button),
                            "{label} is clipped at {right}: {button:?}");
                        Some(text_rect.center())
                    }
                    _ => None,
                }).unwrap_or_else(|| panic!("Missing {label} at {right}"))
            };
            let more = control(more_label);
            let preview = control(primary_label);
            let press = |pos, pressed| vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE },
            ];
            draw(press(preview, true));
            let (_, clicked) = draw(press(preview, false));
            let clicked = clicked.expect("Preview must be clickable");
            assert_eq!(clicked.name, name);
            assert!(clicked.action == reader::FileAction::Open);
            draw(press(more, true));
            draw(press(more, false));
            assert!(visible_text(&draw(vec![]).0, "Download…").is_some(),
                "More must open its menu at {right}");
        }
    }

    #[test]
    fn inkling_enhancements_can_be_toggled_from_advanced_and_short_composer() {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        let model = "@ollama-cloud/inkling-2-small:cloud";
        app.view.state.model = model.into();
        app.view.models = vec![model.into()];
        app.view.reasoning.insert(model.into());
        app.view.state.tuning.entry(model.into()).or_default().thinking = crate::state::Thinking::High;
        let draw = |app: &mut Desktop, advanced: bool, events| {
            let size = if advanced { egui::vec2(640., 1300.) } else { egui::vec2(360., 180.) };
            ctx.run(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)), events, ..Default::default()
            }, |ctx| {
                if advanced {
                    egui::CentralPanel::default().show(ctx, |ui| app.tuning_panel(ui));
                } else {
                    egui::TopBottomPanel::bottom("short-composer").show(ctx, |ui| {
                        app.response_settings(ui, None);
                    });
                }
            })
        };
        let click = |app: &mut Desktop, advanced, pos| {
            for pressed in [true, false] {
                draw(app, advanced, vec![Event::PointerMoved(pos), Event::PointerButton {
                    pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                }]);
            }
        };
        for action in ["Cancel", "Save"] {
            app.tuning_editor = Some(settings::ModelEditor::new(&app.view.state, model));
            let out = draw(&mut app, true, vec![]);
            assert!(visible_text(&out, "High").is_some());
            click(&mut app, true, visible_text(&out, "Enhancements").unwrap());
            let out = draw(&mut app, true, vec![]);
            assert!(visible_text(&out, "On").is_some());
            assert!(commands.try_recv().is_err(), "changes stay in the editor before Save");
            click(&mut app, true, visible_text(&out, action).unwrap());
            assert!(app.tuning_editor.is_none());
            if action == "Cancel" { assert!(commands.try_recv().is_err()); }
        }
        let command = commands.try_recv().unwrap();
        let (name, tuned, enabled): (String, crate::state::Tuning, bool) =
            serde_json::from_str(command.strip_prefix("/model-tuning ").unwrap()).unwrap();
        assert!(enabled);
        assert_eq!(name, model);
        assert_eq!(tuned.thinking, crate::state::Thinking::High);

        // With the software keyboard open the small response menu can scroll.
        // Its label must remain visible and clickable even at the minimum height.
        app.view.state.preferences.enhancement_workflows = true;
        draw(&mut app, false, vec![]);
        click(&mut app, false, egui::pos2(22., 160.));
        let out = draw(&mut app, false, vec![]);
        let label = visible_text(&out, "Enhancements").expect("visible in a short window");
        click(&mut app, false, label);
        assert_eq!(commands.try_recv().unwrap(), "/enhancement-workflows false");
        assert_eq!(app.view.state.tuning[model].thinking, crate::state::Thinking::High);
    }

    #[test]
    fn composer_controls_open_above_the_toolbar_and_keep_the_chat_visible() {
        use egui::{Event, Pos2, PointerButton, Modifiers, Key};
        let dir = tempfile::tempdir().unwrap();
        for (width, height) in [(360., 430.), (1150., 760.)] {
            let (ctx, mut app) = fixture(dir.path(), 0);
            let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
            app.tx = tx;
            app.draft = "Keep this draft".into();
            app.view.state.history.push(crate::ollama::Message::new("assistant", "Keep this conversation visible"));
            app.view.state.model = "@test/reasoning-model".into();
            app.view.models = vec![app.view.state.model.clone(), "@test/second-model".into()];
            app.view.reasoning.insert(app.view.state.model.clone());
            app.view.think_levels.insert(app.view.state.model.clone(), crate::ollama::ThinkInfo {
                values: ["none", "medium", "high", "xhigh"].map(str::to_owned).into(),
                default: Some("medium".into()),
            });
            app.view.state.providers.push(serde_json::from_value(serde_json::json!({
                "id": "test", "name":"Test provider", "base":"https://example.com/v1",
                "protocol":"Responses", "models":["reasoning-model", "second-model"]
            })).unwrap());
            app.view.state.automation.rules.push(crate::automation::Rule {
                scope:"test".into(), period:18000, cap:10, percent:90, used:3, reset:0, pause:false,
            });
            let frame = |app: &mut Desktop, events| {
                let mut anchors = [Pos2::ZERO; 3];
                let output = ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(width, height))),
                    events, ..Default::default()
                }, |ctx| {
                    egui::TopBottomPanel::bottom("composer-control-test").show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            anchors[0] = ui.cursor().min + egui::vec2(16., 15.);
                            app.model_picker(ui, width < NARROW, if width < NARROW { 39. } else { 320. });
                            anchors[1] = ui.cursor().min + egui::vec2(16., 13.);
                            app.response_settings(ui, None);
                            anchors[2] = ui.cursor().min + egui::vec2(13., 13.);
                            app.usage_control(ui, None);
                        });
                    });
                    egui::CentralPanel::default().show(ctx, |ui| app.conversation(ui, ui.max_rect().left()));
                });
                (output, anchors)
            };
            let click = |app: &mut Desktop, pos| {
                for pressed in [true, false] {
                    frame(app, vec![Event::PointerMoved(pos), Event::PointerButton {
                        pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                    }]);
                }
            };
            for (index, title) in ["Choose a model", "Response settings", "Usage"].into_iter().enumerate() {
                let (_, anchors) = frame(&mut app, vec![]);
                click(&mut app, anchors[index]);
                let (out, _) = frame(&mut app, vec![]);
                let place = visible_text(&out, title).unwrap_or_else(|| panic!("{title} did not open at {width}"));
                assert!(place.y < anchors[index].y && place.x > 0. && place.x < width, "{title} was outside the chat");
                assert!(visible_text(&out, "Keep this conversation visible").is_some());
                assert!(app.page == Page::Chat && !app.has_detail_panel());
                match index {
                    0 => click(&mut app, visible_text(&out, "second-model").unwrap()),
                    1 => {
                        assert!(visible_text(&out, "Auto · Medium").is_some());
                        assert!(visible_text(&out, "Uses additional model calls and tokens.").is_none());
                        assert!(visible_text(&out, "Verify and repair").is_none());
                        let track = out.shapes.iter().find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect) if rect.rect.width() > 140.
                                && rect.rect.height() <= 12.
                                && rect.rect.top() > place.y && rect.rect.bottom() < anchors[index].y
                                && shape.clip_rect.contains_rect(rect.rect) => Some(rect.rect),
                            _ => None,
                        }).expect("thinking slider track stays within the popup");
                        let ticks = out.shapes.iter().filter(|shape| matches!(&shape.shape,
                            egui::Shape::LineSegment { points: [a, b], .. }
                                if a.x == b.x && (b.y - a.y - 3.).abs() < 0.1
                                && track.x_range().contains(a.x) && a.y >= track.center().y
                                && b.y < track.bottom() + 20.
                        )).count();
                        assert_eq!(ticks, 1 + app.view.think_levels["@test/reasoning-model"].values.len());
                        click(&mut app, egui::pos2(track.right() - 4., track.center().y));
                        let (out, _) = frame(&mut app, vec![]);
                        assert!(visible_text(&out, "Extra high").is_some());
                        let enhancements = visible_text(&out, "Enhancements").unwrap();
                        let below = enhancements.y - track.bottom();
                        assert!(below > 0. && below < 68., "Enhancements is {below} points below the slider");
                        let switch = visible_text(&out, "Off").expect("Enhancements default to off");
                        click(&mut app, switch);
                        assert!(app.view.state.preferences.enhancement_workflows);
                        assert!(settings::ComposerMenu::current(&ctx).is_some());
                        app.go_back(&ctx);
                    }
                    _ => {
                        assert!(visible_text(&out, "Details").is_some());
                        assert!(visible_text(&out, "API budget").is_some());
                        frame(&mut app, vec![Event::Key {
                            key: Key::Escape, physical_key: None, pressed: true,
                            repeat: false, modifiers: Modifiers::NONE,
                        }]);
                    }
                }
                assert!(settings::ComposerMenu::current(&ctx).is_none());
            }
            app.view.reasoning.clear();
            app.view.think_levels.clear();
            let (_, anchors) = frame(&mut app, vec![]);
            click(&mut app, anchors[1]);
            let (out, _) = frame(&mut app, vec![]);
            assert!(visible_text(&out, "Thinking level").is_none());
            assert!(visible_text(&out, "Enhancements").is_some());
            click(&mut app, visible_text(&out, "On").unwrap());
            assert!(!app.view.state.preferences.enhancement_workflows);
            app.go_back(&ctx);
            assert_eq!(app.draft, "Keep this draft");
            let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(sent.iter().any(|command| command == "/model @test/second-model"));
            let (model, tuning) = sent.iter().find_map(|command| command.strip_prefix("/model-tuning "))
                .map(|json| serde_json::from_str::<(String, crate::state::Tuning)>(json).unwrap())
                .expect("moving the thinking slider should send a change");
            assert_eq!(model, "@test/reasoning-model");
            assert_eq!(tuning.think_value.as_deref(), Some("xhigh"));
            assert!(sent.iter().any(|command| command == "/enhancement-workflows true"));
            assert!(sent.iter().any(|command| command == "/enhancement-workflows false"));
        }
    }

    #[test]
    fn stop_stays_clickable_in_the_composer_for_replies_and_tools() {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        use crate::engine::StopTarget;
        let dir = tempfile::tempdir().unwrap();
        for width in [300., 375., 850.] {
            for tool in [false, true] {
                let (ctx, mut app) = fixture(dir.path(), 0);
                let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
                app.tx = tx;
                app.draft = "Keep this draft".into();
                app.view.busy = !tool;
                app.view.can_steer = true;
                let chat = app.view.state.chat_id;
                let target = if tool { StopTarget::Tool { chat, action: 17 } } else { StopTarget::Reply { chat, task: 5 } };
                app.view.stop = Some(target);
                let frame = |app: &mut Desktop, events| {
                    ctx.run(egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 480.))),
                        events, ..Default::default()
                    }, |ctx| app.composer(ctx, chat_layout::Layout::new(ctx, false).column))
                };
                frame(&mut app, vec![]);
                let output = frame(&mut app, vec![]);
                let stop = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(square)
                        if (square.rect.width() - 10.5).abs() < 0.1
                            && (square.rect.height() - 10.5).abs() < 0.1
                            && square.fill == muted()
                            && square.rect.center().x > width - 116.
                            && shape.clip_rect.contains_rect(square.rect) => Some(square.rect.center()),
                    _ => None,
                }).unwrap_or_else(|| panic!("Stop icon outside the composer at {width}px"));
                for pressed in [true, false] {
                    frame(&mut app, vec![Event::PointerMoved(stop), Event::PointerButton {
                        pos: stop, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                    }]);
                }
                assert_eq!(commands.try_recv().unwrap(), target.command());
                assert!(commands.try_recv().is_err());
                assert_eq!(app.draft, "Keep this draft");
            }
        }
    }

    #[test]
    fn work_card_opens_from_its_whole_row_at_phone_width() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        app.view.state.history = vec![
            crate::ollama::Message::new("user", "Create a file."),
            crate::ollama::Message::new("assistant", "Checking the folder."),
        ].into();
        app.view.state.thread.turns.insert(1, crate::state::Turn {
            tool: Some(crate::state::ToolNote {
                summary: "Tool call".into(),
                status: "Not understood · invalid JSON".into(),
            }),
            ..Default::default()
        });
        draw_at_width(&ctx, &mut app, 0, vec![], 400.);
        let folded = draw_at_width(&ctx, &mut app, 1, vec![], 400.);
        let point = visible_text(&folded, "Worked · 1 step · 1 failed · Tool call").unwrap();
        let height = folded.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(card) if card.fill == raised() && card.rect.contains(point) => Some(card.rect.height()),
            _ => None,
        }).expect("the header has a tool group card behind it");
        assert!((height - TOOL_GROUP_HEADER_HEIGHT - TOOL_GROUP_BOTTOM_PADDING).abs() < 1.,
            "the collapsed header-only card should hug its header, measured {height}px");
        assert!(visible_text(&folded, "Checking the folder.").is_some());
        assert!(visible_text(&folded, "Tool call · Not understood · invalid JSON").is_none());
        let pos = egui::pos2(370., point.y);
        for (frame, pressed) in [(2, true), (3, false)] {
            draw_at_width(&ctx, &mut app, frame, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }], 400.);
        }
        let expanded = draw_at_width(&ctx, &mut app, 4, vec![], 400.);
        assert!(visible_text(&expanded, "Checking the folder.").is_some());
        assert!(visible_text(&expanded, "Tool call · Not understood · invalid JSON").is_some());
    }

    #[test]
    fn helper_activity_shows_the_owning_chat_and_saved_result_at_phone_width() {
        use crate::state::{HelperRun, HelperStatus};
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 2);
        let owner = app.view.state.chat_id;
        let assignment = "Check the units and independently verify the temperatures and pressure readings at the top of Table 7.";
        app.view.state.thread.helper_runs.push(HelperRun {
            id: "test-run".into(),
            verification: None,
            name: None,
            conversation: None, tool_input: false,
            task: 42,
            history_row: app.view.state.history.len(),
            model: "fixture".into(),
            work_log: vec![],
            cli_model: None,
            reported_model: None,
            trust: None,
            badge: None, badge_revision: 0, swarm: None,
            assignment: assignment.into(),
            started: 1_700_000_000,
            finished: None,
            status: HelperStatus::Running,
            result: String::new(),
        });
        let folded = draw_at_width(&ctx, &mut app, 0, vec![], 320.);
        assert!(visible_text(&folded, "Helper activity · 1 running").is_none());
        let pos = visible_text(&folded, "Overview").unwrap();
        for (frame, pressed) in [(1, true), (2, false)] {
            draw_at_width(&ctx, &mut app, frame, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }], 320.);
        }
        let running = draw_at_width(&ctx, &mut app, 3, vec![], 320.);
        assert!(visible_text(&running, "Helper activity · 1 running").is_some());
        let name = HelperRun::names(&app.view.state.thread.helper_runs)["test-run"].clone();
        let heading = format!("{name} · Running · {assignment}");
        let pos = visible_text(&running, &heading).unwrap();
        assert!(running.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(t) if t.galley.text() == heading && t.galley.elided
                && t.galley.rect.translate(t.pos.to_vec2()).right() <= 320.
        )));
        for (frame, pressed) in [(4, true), (5, false)] {
            draw_at_width(&ctx, &mut app, frame, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }], 320.);
        }
        let run = &mut app.view.state.thread.helper_runs[0];
        run.status = HelperStatus::Completed;
        run.finished = Some(run.started + 12);
        run.result = "The inputs use metres.".into();
        assert!(app.reader.open && app.reader.tab == side_tabs::Tab::Helpers);
        assert_eq!(app.reader.helper, Some((owner, "test-run".into())));
        let chat = draw_at_width(&ctx, &mut app, 6, vec![], 320.);
        assert!(visible_text(&chat, "The inputs use metres.").is_none());
        let finished = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 760.))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                helper_activity::panel(ui, &app.view.state, &mut app.reader.helper);
            });
        });
        assert!(visible_text(&finished, "Assignment").is_some());
        assert!(visible_text(&finished, assignment).is_none());
        assert!(visible_text(&finished, "Reply").is_some());
        assert!(visible_text(&finished, "fixture").is_some());
        assert!(visible_text(&finished, &name).is_some());
        assert!(visible_text(&finished, "The inputs use metres.").is_some());
        app.view.state.switch_chat(None).unwrap();
        let other = draw_at_width(&ctx, &mut app, 7, vec![], 320.);
        assert!(visible_text(&other, "Helper activity · 1").is_none());
        app.view.state.switch_chat(Some(owner)).unwrap();
        let saved = serde_json::to_vec(&app.view.state.thread).unwrap();
        let (fresh_ctx, mut reopened) = fixture(dir.path(), 0);
        reopened.view.state.thread = serde_json::from_slice(&saved).unwrap();
        reopened.overview = Some(reopened.view.state.chat_id);
        let loaded = draw_at_width(&fresh_ctx, &mut reopened, 0, vec![], 320.);
        assert!(visible_text(&loaded, "Helper activity · 1").is_some());
        assert_eq!(reopened.view.state.thread.helper_runs[0].result, "The inputs use metres.");
    }

    #[test]
    fn a_saved_png_is_painted_in_the_transcript_with_inline_links() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let chat = app.view.state.chat_id;
        let root = app.view.state.files_root(dir.path(), chat);
        let image_path = crate::artifacts::folder(&root, chat).unwrap().join("generated.png");
        image::RgbaImage::from_pixel(96, 64, image::Rgba([255, 0, 0, 255]))
            .save(&image_path).unwrap();
        app.view.state.history.push(crate::ollama::Message::new("assistant",
            "Here's the image. More at https://example.com/guide.\n\nSaved file: generated.png"));
        app.view.state.thread.turns.insert(0, crate::state::Turn {
            files: vec!["generated.png".into()], ..Default::default()
        });
        draw_at_width(&ctx, &mut app, 0, vec![], 400.);
        let files = app.transcript.file_metadata.take().unwrap()
            .recv_timeout(Duration::from_secs(2)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(files).unwrap();
        app.transcript.file_metadata = Some(rx);
        let output = draw_at_width(&ctx, &mut app, 1, vec![], 400.);
        let texture_id = app.transcript.file_images["generated.png"].as_ref().unwrap().id();
        assert!(visible_text(&output, "https://example.com/guide").is_some());
        assert!(output.shapes.iter().any(|shape| shape.shape.texture_id() == texture_id));
    }

    #[test]
    fn html_link_opens_the_preview_even_without_attachment_metadata() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        for attached in [false, true] {
            let (ctx, mut app) = fixture(dir.path(), 0);
            let chat = app.view.state.chat_id;
            let root = app.view.state.files_root(dir.path(), chat);
            let name = "snake game.html";
            let contents = "<title>Snake</title>";
            if attached {
                app.view.state.thread.turns.insert(0, crate::state::Turn {
                    html_previews: vec![crate::state::Attachment {
                        path: name.into(), text: contents.into(),
                    }],
                    ..Default::default()
                });
            } else {
                let folder = crate::artifacts::folder(&root, chat).unwrap();
                std::fs::write(folder.join(name), contents).unwrap();
            }
            app.view.state.history.push(crate::ollama::Message::new(
                "assistant", "[Open HTML preview](snake%20game.html)",
            ));
            draw_at_width(&ctx, &mut app, 0, vec![], 400.);
            let output = draw_at_width(&ctx, &mut app, 1, vec![], 400.);
            let pos = visible_text(&output, "Open HTML preview").unwrap();
            for (frame, pressed) in [(2, true), (3, false)] {
                draw_at_width(&ctx, &mut app, frame, vec![Event::PointerMoved(pos), Event::PointerButton {
                    pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                }], 400.);
            }
            assert!(app.reader.open && app.reader.browser.showing_html());
            assert!(app.reader.tab == side_tabs::Tab::Browser);
        }
    }

    #[test]
    fn image_gallery_keeps_one_large_preview_and_switches_from_the_strip() {
        use egui::{Event, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        let make = |name: &str, color| ctx.load_texture(name, egui::ColorImage::new([180, 120], color), egui::TextureOptions::LINEAR);
        let first = make("first", egui::Color32::RED);
        let second = make("second", egui::Color32::GREEN);
        let frame = |events| ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720., 600.))),
            events, ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let id = ui.make_persistent_id("gallery");
                artifact_gallery(ui, id, &[("first.png", &first), ("second.png", &second)]);
            });
        });
        let initial = frame(vec![]);
        let thumbnail = initial.shapes.iter().find(|shape| shape.shape.texture_id() == second.id()).unwrap();
        let pos = thumbnail.shape.visual_bounding_rect().center();
        for pressed in [true, false] {
            frame(vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }]);
        }
        let next = frame(vec![]);
        assert!(next.shapes.iter().any(|shape| shape.shape.texture_id() == second.id()
            && shape.shape.visual_bounding_rect().width() > 200.));
    }

    #[test]
    fn model_changes_are_visible_in_the_phone_width_timeline() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        app.view.state.history = vec![
            crate::ollama::Message::new("user", "Resume work"),
            crate::ollama::Message::new("assistant", "Work resumed."),
        ].into();
        app.view.state.thread.turns.insert(1, crate::state::Turn {
            model: "fallback-model".into(),
            model_selection: Some(crate::state::ModelChange {
                from: "first-model".into(), to: "second-model".into(),
            }),
            fallback_from: Some("second-model".into()),
            ..Default::default()
        });
        draw_at_width(&ctx, &mut app, 0, vec![], 360.);
        let output = draw_at_width(&ctx, &mut app, 1, vec![], 360.);
        let y = |label| visible_text(&output, label).expect("annotation is visible").y;
        assert!(y("first-model → second-model") < y("Resume work"));
        assert!(y("Resume work") < y("Fallback · second-model → fallback-model"));
        assert!(y("Fallback · second-model → fallback-model") < y("Work resumed."));
        let pos = visible_text(&output, "first-model → second-model").unwrap();
        for (frame, pressed) in [(2, true), (3, false)] {
            draw_at_width(&ctx, &mut app, frame, vec![egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary,
                    pressed, modifiers: Default::default() }], 360.);
        }
        let detail = draw_at_width(&ctx, &mut app, 4, vec![], 360.);
        assert!(visible_text(&detail, "From  first-model").is_some());
        assert!(visible_text(&detail, "To  second-model").is_some());
        app.go_back(&ctx);
        assert!(!ctx.memory(|mem| mem.any_popup_open()));
    }

    #[test]
    fn reply_footers_follow_their_text_and_hide_usage_when_disabled() {
        use egui::{Event, Modifiers, PointerButton};
        let dir = tempfile::tempdir().unwrap();
        for width in [320., 1150.] {
            let (ctx, mut app) = fixture(dir.path(), 0);
            let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
            app.tx = tx;
            for (index, text) in ["Looking for the file.", "Found the file."].into_iter().enumerate() {
                app.view.state.history.push(crate::ollama::Message::new("assistant", text));
                let turn = app.view.state.thread.turns.entry(index).or_default();
                turn.model = "Inkling".into();
                turn.tokens_per_second = Some(4.6);
                turn.output = 100 + index as u64;
                turn.earlier_output = 18;
            }
            app.view.state.preferences.nerd_stats = true;
            draw_at_width(&ctx, &mut app, 0, vec![], width);
            let output = draw_at_width(&ctx, &mut app, 1, vec![], width);
            let y = |label| visible_text(&output, label).unwrap().y;
            assert!(y("Inkling") < y("Looking for the file."));
            assert!(y("Looking for the file.") < y("118 output tokens"));
            assert!(y("118 output tokens") < y("Found the file."));
            assert!(y("Found the file.") < y("119 output tokens"));
            assert!(y("Looking for the file.") < y("4.6 tok/s"));

            app.view.state.preferences.nerd_stats = false;
            let output = draw_at_width(&ctx, &mut app, 2, vec![], width);
            for label in ["118 output tokens", "119 output tokens", "4.6 tok/s"] {
                assert!(visible_text(&output, label).is_none());
            }
            let first = visible_text_rect(&output, "Looking for the file.").unwrap();
            let second = visible_text_rect(&output, "Found the file.").unwrap();
            assert!(visible_text_rect(&output, "Verify and repair").is_none());
            let menu = ctx.data(|d| d.get_temp::<egui::Rect>(
                egui::Id::new(("message-menu", app.view.state.chat_id, 0usize)))).unwrap();
            assert!(first.bottom() <= menu.top() && menu.bottom() <= second.top());
            let gap = second.top() - first.bottom();
            assert!(gap <= 45., "Expected one compact action row between replies at {width} pt, got {gap} pt");
            let mut tap = |pos, frame| {
                for (i, pressed) in [true, false].into_iter().enumerate() {
                    draw_at_width(&ctx, &mut app, i + frame, vec![Event::PointerMoved(pos), Event::PointerButton {
                        pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                    }], width);
                }
                draw_at_width(&ctx, &mut app, frame + 2, vec![], width)
            };
            let opened = tap(menu.center(), 3);
            assert!(visible_text(&opened, "Read aloud").is_some());
            tap(visible_text_rect(&opened, "Verify and repair").unwrap().center(), 6);
            assert_eq!(commands.try_recv().unwrap(), "/verify-response 1");
        }
    }

    #[test]
    fn the_transcript_labels_changes_of_speaker_through_tool_work() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let state = &mut app.view.state;
        for (role, text) in [
            ("user", "First question"),
            ("assistant", ""),
            ("user", "Tool result · Open source"),
            ("assistant", "I found the source."),
            ("user", "Tool result · Search contents"),
            ("assistant", "Here are the results."),
            ("user", "Follow up"),
            ("assistant", "I can answer that."),
            ("assistant", "I am taking over."),
            ("assistant", "The work is done."),
        ] {
            state.history.push(crate::ollama::Message::new(role, text));
        }
        state.thread.tool_results.extend([2, 4]);
        for index in [1, 3, 5, 7, 8, 9] {
            let turn = state.thread.turns.entry(index).or_default();
            turn.model = if index < 8 { "Alpha" } else { "Beta" }.into();
            if index == 1 || index == 3 {
                turn.tool = Some(crate::state::ToolNote { summary: "Read source".into(), status: "Done".into() });
            }
        }
        let labels = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().filter_map(|item| match &item.shape {
                egui::Shape::Text(text) if text.galley.text() == label
                    && item.clip_rect.contains(text.pos) => Some(text.pos.y),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let draw = |app: &mut Desktop, frame| {
            draw_at_size(&ctx, app, frame, vec![], egui::vec2(1150., 1050.))
        };
        draw(&mut app, 0);
        let output = draw(&mut app, 1);
        let alpha = labels(&output, "Alpha");
        let follow_up = visible_text(&output, "Follow up").unwrap().y;
        assert_eq!(alpha.len(), 2);
        assert!(visible_text(&output, "I found the source.").is_none());
        assert!(alpha[0] < visible_text(&output, "Here are the results.").unwrap().y);
        assert!(alpha[0] < follow_up && follow_up < alpha[1]);
        assert_eq!(labels(&output, "You").len(), 2);
        assert_eq!(labels(&output, "Beta").len(), 1);
        assert!(visible_text(&output, "The work is done.").is_some());

        app.view.state.queue.push_back(serde_json::from_value(serde_json::json!({
            "id": 1, "text": "Tool result · Verified", "model": "Beta", "tool_result": true,
            "steering": [], "context": "", "mode": "Conversation",
        })).unwrap());
        let out = draw(&mut app, 2);
        assert_eq!(labels(&out, "Beta").len(), 1);
        assert!(visible_text(&out, "Queued").is_some());
        app.view.state.queue.front_mut().unwrap().steering.push("One more thing".into());
        let out = draw(&mut app, 3);
        assert_eq!(labels(&out, "Beta").len(), 2);
        assert!(visible_text(&out, "One more thing").is_some());
    }

    #[test]
    fn cached_transcript_scrolls_and_selects_offscreen_text() {
        use egui::{Event, Key, Modifiers, PointerButton, Pos2};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 80);
        for frame in 0..4 { draw(&ctx, &mut app, frame, vec![]); }
        let bottom = draw(&ctx, &mut app, 4, vec![]);
        assert!(visible_text(&bottom, "Message 79").is_some());
        assert!(visible_text(&bottom, "Message 0").is_none());
        assert!(app.transcript.heights[40].is_none());
        draw(&ctx, &mut app, 5, vec![
            Event::PointerMoved(Pos2::new(400., 400.)),
            Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., 100_000.), modifiers: Modifiers::NONE },
        ]);
        for frame in 6..25 { draw(&ctx, &mut app, frame, vec![]); }
        let top = draw(&ctx, &mut app, 25, vec![]);
        let first = visible_text(&top, "Message 0").expect("scroll back to the first cached row");
        for (frame, pressed) in [(26, true), (27, false)] {
            draw(&ctx, &mut app, frame, vec![Event::PointerMoved(first), Event::PointerButton {
                pos: first, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }]);
        }
        draw(&ctx, &mut app, 28, vec![Event::Key {
            key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND,
        }]);
        // Scrolling with the whole chat selected must keep offscreen rows virtualized.
        draw(&ctx, &mut app, 29, vec![Event::PointerMoved(Pos2::new(400., 400.)),
            Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., -100_000.), modifiers: Modifiers::NONE },
        ]);
        for frame in 30..49 { draw(&ctx, &mut app, frame, vec![]); }
        assert!(app.transcript.heights[40].is_none());
        let copied = draw(&ctx, &mut app, 49, vec![Event::Copy]);
        assert!(copied.platform_output.commands.iter().any(|command| matches!(command,
            egui::OutputCommand::CopyText(text) if text.contains("Message 0") && text.contains("Message 79"))));
    }

    #[test]
    fn transcript_rechecks_blocks_when_special_rows_change() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 180);
        // A model change on the next turn belongs before the user row at the end of the block.
        app.view.state.history[TRANSCRIPT_BLOCK - 1].role = "user".into();
        draw_at_width(&ctx, &mut app, 0, vec![], 360.);
        assert_eq!(app.transcript.block_heights.pages.len(), 2);
        assert!(app.transcript.block_heights.pages.iter().all(Option::is_some));

        let before = app.view.state.clone();
        app.view.state.thread.turns.insert(TRANSCRIPT_BLOCK, crate::state::Turn {
            model_selection: Some(crate::state::ModelChange { from: "old".into(), to: "new".into() }),
            ..Default::default()
        });
        app.view.state.thread.compactions.insert(TRANSCRIPT_BLOCK + 5, 12);
        app.transcript.observe(&before, &app.view.state);
        draw_at_width(&ctx, &mut app, 1, vec![], 360.);
        assert_eq!(app.transcript.block_heights.pages, vec![None, None]);

        app.transcript.observe(&app.view.state, &before);
        app.view.state = before;
        draw_at_width(&ctx, &mut app, 2, vec![], 360.);
        assert!(app.transcript.block_heights.pages.iter().all(Option::is_some));
    }

    #[test]
    fn long_chats_open_without_laying_out_the_whole_transcript_at_phone_width() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 500);
        draw_at_width(&ctx, &mut app, 0, vec![], 360.);
        assert_eq!(app.transcript.prepared_pages.iter().copied().collect::<Vec<_>>(), [7]);
        for frame in 1..4 { draw_at_width(&ctx, &mut app, frame, vec![], 360.); }
        let first = draw_at_width(&ctx, &mut app, 4, vec![], 360.);
        assert!(visible_text(&first, "Message 499").is_some());
        assert!(app.transcript.heights.iter().flatten().count() < 40);

        let chat = app.view.state.chat_id;
        let history = std::mem::take(&mut app.view.state.history);
        app.view.state.chat_id += 1;
        app.view.state.history.push(crate::ollama::Message::new("assistant", "Another chat"));
        let switched = draw_at_width(&ctx, &mut app, 5, vec![], 360.);
        assert!(visible_text(&switched, "Another chat").is_some());
        assert!(visible_text(&switched, "Message 499").is_none());

        app.view.state.chat_id = chat;
        app.view.state.history = history;
        for frame in 6..10 { draw_at_width(&ctx, &mut app, frame, vec![], 360.); }
        let returned = draw_at_width(&ctx, &mut app, 10, vec![], 360.);
        assert!(visible_text(&returned, "Message 499").is_some());
        assert!(app.transcript.heights.iter().flatten().count() < 40);
        draw_at_width(&ctx, &mut app, 11, vec![], 360.);
        assert!(app.transcript.prepared_pages.contains(&6));
    }

    #[test]
    #[ignore = "measures transcript frame times on a synthetic workspace"]
    fn long_transcript_frame_times() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 500);
        let mut times = Vec::new();
        for frame in 0..45 {
            let start = std::time::Instant::now();
            draw_at_width(&ctx, &mut app, frame, vec![], 420.);
            let ms = start.elapsed().as_secs_f64() * 1000.;
            if frame == 0 { println!("500-message transcript, first frame: {ms:.2} ms"); }
            if frame >= 5 { times.push(ms); }
        }
        times.sort_by(f64::total_cmp);
        println!("500-message transcript: p50 {:.2} ms, p95 {:.2} ms", times[20], times[37]);
    }

    #[test]
    #[ignore = "measures active scrolling through a long Markdown reply at phone width"]
    fn scrolling_transcript_frame_times() {
        use egui::{Event, Modifiers, MouseWheelUnit};
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 500);
        let mut report = String::new();
        for i in 0..600 {
            report.push_str(&format!("### Finding {i}\n\n**Status.** A paragraph with `inline code` and [a link](https://example.com/{i}). The next line explains the result.\n\n- First detail\n- Second detail\n\n"));
        }
        app.view.state.history.push(crate::ollama::Message::new("assistant", report));
        for frame in 0..4 { draw_at_width(&ctx, &mut app, frame, vec![], 420.); }
        let bottom = draw_at_width(&ctx, &mut app, 4, vec![], 420.);
        let finding = |output: &egui::FullOutput| (0..600).rev()
            .find(|index| visible_text(output, &format!("Finding {index}")).is_some())
            .expect("at least one paragraph from the long reply is visible");
        let newest = finding(&bottom);
        assert!(newest > 590);
        let mut times = Vec::new();
        for frame in 5..85 {
            let direction = if frame < 45 { 1. } else { -1. };
            let events = vec![Event::PointerMoved(egui::pos2(200., 400.)), Event::MouseWheel {
                unit: MouseWheelUnit::Point, delta: egui::vec2(0., direction * 175.), modifiers: Modifiers::NONE,
            }];
            let start = std::time::Instant::now();
            let output = draw_at_width(&ctx, &mut app, frame, events, 420.);
            let layout = start.elapsed();
            let earlier = if frame == 44 { Some(finding(&output)) } else { None };
            let paint = std::time::Instant::now();
            std::hint::black_box(ctx.tessellate(output.shapes, output.pixels_per_point));
            times.push((layout + paint.elapsed()).as_secs_f64() * 1000.);
            if let Some(earlier) = earlier { assert!(earlier < newest - 10); }
        }
        times.sort_by(f64::total_cmp);
        println!("Scrolling first pass p50 {:.2} ms, p95 {:.2} ms, worst {:.2} ms", times[40], times[75], times[79]);
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn workspace_accent_reaches_the_window_and_chat_logo() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Green);
        assert_eq!(app.logo.accent, Accent::Green);
        assert_eq!(app.view.state.preferences.accent, Accent::Green);
        let mut frame = eframe::Frame::_new_kittest();
        for selected in Accent::ALL {
            let previous = app.logo.texture.id();
            let mut view = View::default();
            view.state.preferences.accent = selected;
            views.send(view).unwrap();
            let output = ctx.run(Default::default(), |ctx| {
                eframe::App::update(&mut app, ctx, &mut frame);
            });
            assert_eq!(app.logo.accent, selected);
            assert_ne!(app.logo.texture.id(), previous);
            assert!(output.viewport_output[&egui::ViewportId::ROOT].commands.iter().any(|cmd| {
                matches!(cmd, egui::ViewportCommand::Icon(Some(icon)) if std::sync::Arc::ptr_eq(icon, &app.logo.window))
            }));
        }
    }
}

/// Slash commands offered while typing the first word of a message.
const COMMANDS: &[(&str, &str)] = &[
    ("/new", "Start a new chat"),
    ("/import-chat", "Import Codex or Claude conversations"),
    ("/model", "Choose a different model"),
    ("/summary", "Rebuild the summary from all chat text with the current model (uses tokens)"),
    ("/compact", "Summarize older messages now to free context"),
    ("/undo", "Remove your last message and edit it"),
    ("/fork", "Branch this conversation into a new chat"),
    ("/rename", "Rename this conversation"),
    ("/settings", "Conversation settings"),
    ("/story", "Illustrate a story with SDXL or FLUX.3"),
    ("/open", "Open a document in the reader"),
    ("/init", "Set up this project's instructions"),
    ("/share", "Copy this conversation as Markdown"),
    ("/plan ", "Draft a plan for a task"),
    ("/files-only ", "Limit this request to reading and editing workspace files"),
    ("/worklist ", "Plan once and work through one item and step at a time"),
    ("/worklist files ", "Audit each project file with verified read coverage"),
    ("/remember ", "Save something to memory"),
    ("/forget ", "Forget a memory by its number"),
    ("/git", "Show this project's git status"),
    ("/review", "Review uncommitted changes"),
    (
        "/permissions",
        "What's waiting for approval and what's allowed",
    ),
    ("/copy", "Copy this conversation as Markdown"),
    #[cfg(not(target_os = "android"))]
    ("/apply", "Apply the sandbox copy's changes to the project"),
    #[cfg(not(target_os = "android"))]
    ("/discard", "Throw away the sandbox copy"),
    #[cfg(not(target_os = "android"))]
    (
        "/sandbox-check",
        "Check that the sandbox keeps its promises",
    ),
    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    ("/compiler-install", "Install the compiler for sandboxed native builds"),
    #[cfg(not(target_os = "android"))]
    ("/stop-run", "Stop code running in the sandbox"),
    ("/goal ", "Set a continuing goal for this chat"),
    ("/plan revise ", "Revise the current plan while working"),
    ("/remote ", "Build or run a script on a paired device"),
    ("/run-on", "Choose the device that runs this conversation"),
    ("/image ", "Generate an image with ComfyUI"),
    ("/image edit ", "Edit an attached image or a workspace file"),
    ("/image inpaint ", "Regenerate a masked area"),
    ("/image outpaint ", "Extend the canvas on any side"),
    ("/image server ", "Set the local ComfyUI address"),
    ("/council", "Independent review of the last answer"),
    ("/swarm ", "Ask worker models, then combine their findings"),
    ("/subagent ", "Assign a task to a model"),
    ("/helpers", "Show helper activity for this chat"),
    ("/follow-up ", "Let Spindle route a follow-up"),
    ("/steer ", "Correct the answer in progress"),
    ("/queue", "Show or manage queued messages"),
    ("/queue add ", "Queue a message for later"),
    ("/cancel", "Stop the current task"),
    ("/resume", "Resume held work or unfinished checks"),
    ("/compact status", "Show the compaction setting"),
    ("/read ", "Read a workspace file into the reader"),
    ("/add ", "Attach a workspace file to the next message"),
    ("/preview ", "Open a workspace file in the side panel"),
    ("/skills", "List, build and install skills"),
    ("/defer ", "Pause this task until a date and time"),
    ("/usage", "Usage and limits"),
    ("/automation", "Schedules and automations"),
    ("/runs", "View work in progress and recent results"),
    ("/bobbins", "Open Bobbins"),
    ("/threads", "List conversations"),
    ("/status", "Model, queue and work status"),
    ("/help", "Every command and its options"),
];

/// How narrow and wide the sidebar may be dragged in a window of this width.
#[cfg(target_os = "android")]
impl Desktop {
    /// The camera scanner for the pairing QR code: a preview while it looks, then joins.
    fn scanner_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        use crate::scan::State;
        let state = crate::scan::state();
        if state == State::Off {
            return;
        }
        if let State::Found(text) = &state {
            crate::scan::end();
            if text.starts_with("spindle://pair") {
                self.open_section(settings::Section::Sync);
                self.send(format!(
                    "/sync join {text} {}",
                    crate::sync::live::hostname()
                ));
            } else {
                self.notice = "That QR code isn't a Spindle pairing code".into();
            }
            return;
        }
        let preview = crate::scan::tick();
        ctx.request_repaint();
        let mut open = true;
        // One texture kept between frames and updated in place; a new one each frame was
        // freed before it reached the screen, which flickered.
        static TEXTURE: std::sync::Mutex<Option<egui::TextureHandle>> = std::sync::Mutex::new(None);
        detail_panel(ui, "Scan the pairing QR code", "Close", &mut open, |ui| {
            match &state {
                State::Asking => {
                    ui.label("Allow Spindle to use the camera.");
                }
                State::Failed(e) => {
                    ui.label(Text::new(e).color(egui::Color32::from_rgb(232, 90, 90)));
                }
                _ => {
                    ui.label("On the other device: Settings › Sync › Add a device. Point the camera at its QR code.");
                }
            }
            let mut tex = TEXTURE.lock().unwrap();
            if let Some(p) = preview {
                let image = egui::ColorImage::from_gray([p.width, p.height], &p.grey);
                match tex.as_mut() {
                    Some(t) => t.set(image, egui::TextureOptions::LINEAR),
                    None => {
                        *tex = Some(ctx.load_texture(
                            "pairing-scan",
                            image,
                            egui::TextureOptions::LINEAR,
                        ))
                    }
                }
            }
            if let Some(t) = tex.as_ref() {
                // As wide as the window, no taller than half the screen.
                let [tw, th] = t.size();
                let mut w = ui.available_width();
                let mut h = w * th as f32 / tw as f32;
                let max_h = ctx.screen_rect().height() * 0.5;
                if h > max_h {
                    w *= max_h / h;
                    h = max_h;
                }
                ui.vertical_centered(|ui| {
                    ui.image((t.id(), egui::vec2(w, h)));
                });
            } else {
                ui.weak("Starting the camera…");
            }
            if ui.button("Cancel").clicked() {
                crate::scan::end();
            }
        });
        if !open || crate::scan::state() == State::Off {
            crate::scan::end();
            *TEXTURE.lock().unwrap() = None;
        }
    }
}

/// Narrower than this (a phone), the window uses one column: the sidebar becomes a drawer
/// and side panels cover the conversation.
pub(super) const NARROW: f32 = 640.;

pub(super) fn narrow(ctx: &egui::Context) -> bool {
    ctx.screen_rect().width() < NARROW
}

fn sidebar_range(screen: f32) -> (f32, f32) {
    let max = (screen * 0.45).clamp(200., 560.);
    (160_f32.min(max), max)
}


/// Commands and installed skills that start with the word being typed. Empty once the
/// draft has a space or newline, or doesn't start with "/".
fn command_matches(
    draft: &str,
    skills: &std::collections::BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let Some(word) = draft.strip_prefix('/') else {
        return vec![];
    };
    if word.contains(char::is_whitespace) {
        return vec![];
    }
    let word = word.to_lowercase();
    let mut out: Vec<(String, String)> = COMMANDS
        .iter()
        .filter(|(c, _)| {
            c[1..].starts_with(&word) && (!c.contains(' ') || c.ends_with(' ') || !word.is_empty())
        })
        .map(|(c, d)| ((*c).to_owned(), (*d).to_owned()))
        .collect();
    let bundled = crate::state::BUILTIN_SKILLS.into_iter()
        .filter(|(name, _)| !skills.contains_key(*name));
    let installed = skills.iter().map(|(name, definition)| (name.as_str(), definition.as_str()));
    out.extend(bundled.chain(installed).filter(|(name, _)| name.starts_with(&word))
        .map(|(name, definition)| {
            let description = crate::state::skill_description(definition);
            let label = if description.is_empty() { "Installed skill" } else { description };
            (format!("/{name} "), label.chars().take(140).collect())
        }));
    out
}

#[cfg(test)]
mod command_tests {
    #[test]
    fn slash_lists_commands_and_skills_by_prefix() {
        let mut skills = std::collections::BTreeMap::new();
        skills.insert("release-notes".to_owned(), String::new());
        let all = super::command_matches("/", &skills);
        assert!(all.iter().any(|(c, _)| c == "/new"));
        assert!(all.iter().any(|(c, _)| c == "/release-notes "));
        assert!(super::command_matches("/image-g", &skills).iter()
            .any(|(c, description)| c == "/image-generation " && description.contains("aspect ratio")));
        assert_eq!(all[0].0, "/new");
        assert!(all.iter().any(|(c, _)| c == "/model") && super::Hotkey::slash(&Default::default(),"/model") == "Ctrl+K");
        let co = super::command_matches("/co", &skills);
        assert!(co.iter().all(|(c, _)| c.starts_with("/co")));
        assert!(co.iter().any(|(c, _)| c == "/council"));
        assert!(super::command_matches("/plan fix the bug", &skills).is_empty());
        assert!(super::command_matches("hello", &skills).is_empty());
    }
}

const MAX_IMAGE: usize = 6 * 1024 * 1024;

fn image_file(path: &std::path::Path) -> bool {
    matches!(
        crate::documents::extension(path).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp"
    )
}

/// True for PNG, JPEG, GIF or WebP bytes.
fn image_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF8")
        || (bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

/// An image on the system clipboard, encoded as PNG. (Android: not available.)
#[cfg(target_os = "android")]
fn clipboard_image() -> Option<Vec<u8>> {
    None
}

/// An image on the system clipboard, encoded as PNG.
#[cfg(not(target_os = "android"))]
fn clipboard_image() -> Option<Vec<u8>> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    if clipboard.get_text().is_ok_and(|t| !t.is_empty()) {
        return None;
    }
    let data = clipboard.get_image().ok()?;
    let img = image::RgbaImage::from_raw(
        data.width as u32,
        data.height as u32,
        data.bytes.into_owned(),
    )?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

impl Desktop {
    fn attach_image_file(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        match std::fs::read(path) {
            Ok(bytes) => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.add_image(ctx, name, bytes);
            }
            Err(e) => self.notice = format!("Could not read the image: {e}"),
        }
    }

    fn add_image(&mut self, ctx: &egui::Context, name: String, bytes: Vec<u8>) {
        self.add_image_to(ctx, self.view.state.chat_id, name, bytes);
    }

    fn add_image_to(&mut self, ctx: &egui::Context, chat: u64, name: String, bytes: Vec<u8>) {
        if !image_bytes(&bytes) {
            self.notice = "Attach a PNG, JPEG, GIF or WebP image".into();
            return;
        }
        if bytes.len() > MAX_IMAGE {
            self.notice = "Images must be 6 MB or smaller".into();
            return;
        }
        // The same picture pasted again (or one paste seen twice) isn't added twice.
        let drafts = if chat == self.view.state.chat_id {
            &mut self.image_drafts
        } else {
            self.images_by_thread.entry(chat).or_default()
        };
        if drafts.iter().any(|(_, b, _)| *b == bytes) {
            self.notice = "That image is already attached".into();
            return;
        }
        if drafts.len() >= 4 {
            self.notice = "A message can carry up to four images".into();
            return;
        }
        let Some(pixels) = attachments::pixels(&bytes) else {
            self.notice = "Could not open this image. Choose a readable image within the size and resolution limits.".into();
            return;
        };
        let thumb = ctx.load_texture(format!("attachment-{}", drafts.len()), pixels, egui::TextureOptions::LINEAR);
        drafts.push((name, bytes, Some(thumb)));
        self.focus |= chat == self.view.state.chat_id;
    }

    /// Thumbnails of images waiting to be sent, with a remove button and a warning when the
    /// selected model can't see images.
    fn image_chips(&mut self, ui: &mut egui::Ui) {
        if self.image_drafts.is_empty() {
            return;
        }
        let mut remove = None;
        // Chips of one fixed size, top-aligned, so a row of them lines up.
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
            |ui| {
                for (i, (name, bytes, thumb)) in self.image_drafts.iter().enumerate() {
                    egui::Frame::new()
                        .fill(raised())
                        .stroke(egui::Stroke::new(1.0_f32, line()))
                        .corner_radius(8)
                        .inner_margin(4)
                        .show(ui, |ui| {
                            ui.set_height(76.);
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    attachments::tile(ui, thumb.as_ref(), name);
                                    ui.vertical(|ui| {
                                        ui.add_sized([102., 16.], egui::Label::new(Text::new(name).size(12.)).truncate()).on_hover_text(name);
                                        ui.weak(format!("{:.0} KB", bytes.len() as f64 / 1024.));
                                    });
                                    if small(ui, Icon::Trash, "Remove image") {
                                        remove = Some(i);
                                    }
                                },
                            );
                        });
                }
            },
        );
        if let Some(i) = remove {
            self.image_drafts.remove(i);
        }
        if !self.view.vision.contains(&self.view.state.model) {
            ui.label(
                Text::new("The selected model can't see images. Pick one with the eye icon.")
                    .size(12.)
                    .color(Color::from_rgb(232, 178, 64)),
            );
        }
    }
}

#[cfg(test)]
mod image_tests {
    #[test]
    fn only_real_image_bytes_attach() {
        assert!(super::image_bytes(b"\x89PNG\r\n\x1a\n...."));
        assert!(super::image_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(super::image_bytes(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!super::image_bytes(b"%PDF-1.7"));
        assert!(super::image_file(std::path::Path::new("shot.PNG")));
        assert!(!super::image_file(std::path::Path::new("notes.md")));
    }
}

impl Desktop {
    /// Running in the background: closing the window hides it to the tray, which opens it
    /// again or exits for real (holding running work).
    fn background(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let on = self.view.state.preferences.background;
        if on && self.tray.is_none() && self.tray_retry.is_none_or(|at| at <= std::time::Instant::now()) {
            let (ctx2, tx) = (ctx.clone(), self.tx.clone());
            let shutdown = self.shutdown.clone();
            #[cfg(windows)]
            let hwnd = window_handle(frame);
            #[cfg(not(windows))]
            let _ = frame;
            self.tray = crate::tray::start(move |a| match a {
                crate::tray::Action::Open => {
                    #[cfg(windows)]
                    if let Some(hwnd) = hwnd {
                        use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SW_SHOW, ShowWindowAsync};
                        // SW_RESTORE also unmaximizes a window that was only hidden.
                        unsafe {
                            let hwnd = hwnd as _;
                            ShowWindowAsync(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
                        }
                    }
                    ctx2.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx2.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx2.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx2.request_repaint();
                }
                crate::tray::Action::Pause => {
                    let _ = tx.send("/sync pause".into());
                }
                crate::tray::Action::Resume => {
                    let _ = tx.send("/sync resume".into());
                }
                crate::tray::Action::Exit => {
                    shutdown.request_exit(&tx);
                    ctx2.request_repaint();
                }
            });
            if self.tray.is_none() {
                let delay = std::time::Duration::from_secs(30);
                self.tray_retry = Some(std::time::Instant::now() + delay);
                ctx.request_repaint_after(delay);
            }
        } else if !on {
            self.tray = None;
            self.tray_retry = None;
        }
        if let Some(t) = &self.tray {
            t.set(crate::tray::status_of(&self.view));
        }
        if !cfg!(target_os = "android") && ctx.input(|i| i.viewport().close_requested()) {
            self.report_view(None);
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !on || self.tray.is_none() {
                self.shutdown.request_exit(&self.tx);
                ctx.request_repaint();
                return;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.notice =
                "Spindle keeps running in the background. Open it from the tray icon.".into();
        }
    }
}
