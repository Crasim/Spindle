use super::*;

fn warn_unencrypted_http(ui: &mut egui::Ui) {
    let color = if ui.visuals().dark_mode {
        Color::from_rgb(232, 178, 64)
    } else {
        Color::from_rgb(139, 82, 12)
    };
    ui.add(
        egui::Label::new(Text::new(crate::providers::PLAIN_HTTP_WARNING).color(color).size(13.))
            .wrap(),
    );
}

fn integration_card(
    ui: &mut egui::Ui,
    icon: Icon,
    active: bool,
    title: &str,
    status: Option<&str>,
    actions: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(panel())
        .inner_margin(14)
        .corner_radius(10)
        .show(ui, |ui| {
            let width = ui.available_width();
            let right = egui::Layout::right_to_left(egui::Align::Center);
            let heading = |ui: &mut egui::Ui| {
                ui.horizontal(|ui| {
                    let color = if active { accent() } else { ui.visuals().weak_text_color() };
                    symbol(ui, icon, color);
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(Text::new(title).strong()).wrap());
                        if let Some(status) = status {
                            ui.add(egui::Label::new(Text::new(status).weak()).wrap());
                        }
                    });
                });
            };
            if width < 440. {
                heading(ui);
                ui.allocate_ui_with_layout(egui::vec2(width, 32.), right, actions);
            } else {
                ui.allocate_ui_with_layout(egui::vec2(width, 32.), right, |ui| {
                    actions(ui);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), heading);
                });
            }
        });
}

const TEMPLATES: &[(&str, &str, Protocol)] = &[
    (
        "Claude · Anthropic API",
        "https://api.anthropic.com/v1",
        Protocol::Messages,
    ),
    #[cfg(any(windows, target_os = "linux"))]
    ("Claude · Console OAuth", "", Protocol::ClaudeConsole),
    ("Custom compatible", "", Protocol::ChatCompletions),
    (
        "LM Studio",
        "http://localhost:1234/v1",
        Protocol::ChatCompletions,
    ),
    (
        "Maya",
        "http://127.0.0.1:18081/v1",
        Protocol::ChatCompletions,
    ),
    // Ollama uses its own API; adding it sets the server address.
    ("Ollama", "", Protocol::Ollama),
    (
        "OpenAI API",
        "https://api.openai.com/v1",
        Protocol::Responses,
    ),
    #[cfg(any(windows, target_os = "android"))]
    (
        "OpenAI · Sign in with ChatGPT",
        "https://api.openai.com/v1",
        Protocol::ChatGpt,
    ),
    (
        "OpenRouter",
        "https://openrouter.ai/api/v1",
        Protocol::ChatCompletions,
    ),
    ("PolyStrata", "http://127.0.0.1:8080/v1", Protocol::PolyStrata),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum ProviderSetup {
    #[default]
    Connections,
    Choose,
    Configure(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ComposerMenu {
    Models,
    ResponseSettings,
    PlanUsage,
    Budget,
    Attachments,
    RunOn,
}

/// The kinds of provider set up under Settings › Model providers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProviderKind {
    /// Chat and coding models: Ollama, OpenAI-compatible servers, Anthropic…
    #[default]
    Chat,
    /// Image generation servers: ComfyUI or Stable Diffusion WebUI.
    Image,
    /// Speech and transcription: Ollama or a speech server.
    Voice,
}

impl ProviderKind {
    pub const ALL: [Self; 3] = [Self::Chat, Self::Image, Self::Voice];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat models",
            Self::Image => "Image",
            Self::Voice => "Voice",
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Chat => "Servers and accounts for chat and coding models",
            Self::Image => "ComfyUI or Stable Diffusion WebUI for making images",
            Self::Voice => "Ollama or a speech server for speaking and transcribing",
        }
    }
}

impl ComposerMenu {
    const ALL: [Self; 6] = [Self::Models, Self::ResponseSettings, Self::PlanUsage, Self::Budget, Self::Attachments, Self::RunOn];

    fn id(self) -> egui::Id {
        egui::Id::new(("composer-menu", self))
    }

    fn title(self) -> &'static str {
        match self {
            Self::Models => "Choose a model",
            Self::ResponseSettings => "Response settings",
            Self::PlanUsage => "Plan usage",
            Self::Budget => "API budget",
            Self::Attachments => "Attach to message",
            Self::RunOn => "Run on",
        }
    }

    pub(super) fn current(ctx: &egui::Context) -> Option<Self> {
        ctx.memory(|mem| Self::ALL.into_iter().find(|menu| mem.is_popup_open(menu.id())))
    }

    pub(super) fn open_if_requested(self, ui: &egui::Ui, button: &egui::Response, request: &mut Option<Self>) -> bool {
        let requested = request.take_if(|menu| *menu == self).is_some();
        if requested && !button.clicked() {
            ui.memory_mut(|mem| mem.open_popup(self.id()));
        }
        requested
    }

    pub(super) fn dismiss(ctx: &egui::Context) -> bool {
        if Self::current(ctx).is_some() {
            ctx.memory_mut(|mem| mem.close_popup());
            true
        } else {
            false
        }
    }

    pub(super) fn show(self, ui: &egui::Ui, button: &egui::Response, width: f32, contents: impl FnOnce(&mut egui::Ui, f32)) {
        self.show_named(ui, button, self.title(), width, contents);
    }

    pub(super) fn show_named(self, ui: &egui::Ui, button: &egui::Response, title: &str, width: f32, contents: impl FnOnce(&mut egui::Ui, f32)) {
        if button.clicked() {
            ui.memory_mut(|mem| mem.toggle_popup(self.id()));
        }
        if !ui.memory(|mem| mem.is_popup_open(self.id())) {
            return;
        }

        let ctx = ui.ctx();
        let screen = ctx.screen_rect().shrink(4.);
        let lane = ui.clip_rect().intersect(screen);
        let bounds = egui::Rect::from_min_max(
            egui::pos2(lane.left(), screen.top()),
            egui::pos2(lane.right(), screen.bottom()),
        );
        let frame = egui::Frame::popup(ui.style());
        let margin = frame.total_margin().sum();
        let width = width.min(bounds.width()).max(1.);
        let left = button.rect.left().min(bounds.right() - width).max(bounds.left());
        // Run on sits above the messages. The other pickers live below the draft.
        let (edge, pivot, space) = if self == Self::RunOn {
            let top = button.rect.bottom() + 6.;
            (top, egui::Align2::LEFT_TOP, bounds.bottom() - top)
        } else {
            let bottom = button.rect.top() - 6.;
            (bottom, egui::Align2::LEFT_BOTTOM, bottom - bounds.top())
        };
        let max_height = (space - margin.y).max(40.);
        let menu = egui::Area::new(self.id())
            .kind(egui::UiKind::Popup)
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(left, edge))
            .pivot(pivot)
            .constrain_to(bounds)
            .default_width(width)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_width((width - margin.x).max(1.));
                    ui.horizontal(|ui| {
                        ui.strong(title);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if crate::widgets::close_button(ui, "Dismiss menu").clicked() {
                                Self::dismiss(ctx);
                            }
                        });
                    });
                    contents(ui, (max_height - 36.).max(28.));
                });
            });
        if ui.input(|input| input.key_pressed(egui::Key::Escape))
            || (button.clicked_elsewhere() && menu.response.clicked_elsewhere())
        {
            Self::dismiss(ctx);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IntegrationTab {
    Plugins,
    ComputerUse,
    Connectors,
    Troubleshooting,
    Imports,
}

#[derive(Default)]
pub(super) struct BrowserSetup {
    browser: crate::browser::LinkBrowser,
    install: Option<std::sync::mpsc::Receiver<anyhow::Result<std::path::PathBuf>>>,
    folder: Option<std::path::PathBuf>,
    existing_clients: Vec<String>,
    updating: bool,
    manage: Option<crate::browser::LinkBrowser>,
    status: String,
    url: String,
    page_address: String,
    page_request: Option<u64>,
    builtin_manage: bool,
    builtin_rule: String,
    builtin_error: String,
}

#[cfg(any(windows, target_os = "linux", target_os = "android"))]
#[derive(Default)]
pub(super) struct UpdatePanel {
    update: Option<crate::updates::Update>,
    job: Option<std::sync::mpsc::Receiver<anyhow::Result<UpdateResult>>>,
    status: String,
    notes: std::collections::BTreeMap<semver::Version, crate::updates::ReleaseNote>,
    notes_open: bool,
    selected_note: Option<semver::Version>,
    next_notes_page: Option<u32>,
    #[cfg(any(windows, target_os = "linux"))]
    confirm_restart: bool,
}

#[cfg(any(windows, target_os = "linux", target_os = "android"))]
enum UpdateWork {
    Check(u32),
    Download(crate::updates::Update),
    #[cfg(target_os = "android")]
    OpenApk,
}

#[cfg(any(windows, target_os = "linux", target_os = "android"))]
enum UpdateResult {
    Checked(u32, crate::updates::ReleasePage),
    Downloaded,
    #[cfg(target_os = "android")]
    OpenedApk,
}

#[cfg(any(windows, target_os = "linux", target_os = "android"))]
impl UpdatePanel {
    fn run(&mut self, work: UpdateWork) {
        self.status = match &work {
            UpdateWork::Check(1) => "Checking GitHub Releases…",
            UpdateWork::Check(_) => "Loading older release notes…",
            UpdateWork::Download(_) => "Downloading and verifying…",
            #[cfg(target_os = "android")]
            UpdateWork::OpenApk => "Verifying the APK…",
        }
        .into();
        let (send, receive) = std::sync::mpsc::channel();
        self.job = Some(receive);
        std::thread::spawn(move || {
            let result = tokio::runtime::Runtime::new().map_err(anyhow::Error::from)
                .and_then(|runtime| runtime.block_on(async {
                    match work {
                        UpdateWork::Check(page) => {
                            Ok(UpdateResult::Checked(page, crate::updates::check(page).await?))
                        }
                        UpdateWork::Download(update) => {
                            crate::updates::download(&update).await?;
                            Ok(UpdateResult::Downloaded)
                        }
                        #[cfg(target_os = "android")]
                        UpdateWork::OpenApk => {
                            crate::updates::open_apk()?;
                            Ok(UpdateResult::OpenedApk)
                        }
                    }
                }));
            let _ = send.send(result);
        });
    }

    fn show_notes_for(&mut self, version: Option<semver::Version>) {
        self.notes_open = true;
        if let Some(version) = version {
            self.selected_note = Some(version);
        }
        if self.notes.is_empty() && self.job.is_none() {
            self.run(UpdateWork::Check(1));
        }
    }

    fn release_notes(&mut self, ui: &mut egui::Ui, staged: Option<&str>) {
        let installed = crate::updates::current();
        let available = self.update.as_ref().map(|update| update.version.clone())
            .or_else(|| staged.and_then(|version| semver::Version::parse(version).ok()));
        ui.separator();
        ui.heading("Release notes");
        let Some(version) = self.selected_note.as_ref().filter(|version| self.notes.contains_key(*version)).cloned()
            .or_else(|| self.notes.range(..=installed.clone()).next_back().map(|(version, _)| version.clone()))
            .or_else(|| self.notes.keys().next_back().cloned())
        else {
            if self.job.is_none() {
                ui.weak("No release notes are loaded. Check for updates to load the history.");
            }
            return;
        };
        let label = |version: &semver::Version| {
            if *version == installed {
                format!("{version} · Installed")
            } else if Some(version) == available.as_ref() {
                format!("{version} · Update available")
            } else {
                version.to_string()
            }
        };
        let mut selected = version;
        crate::widgets::InlineChoice::from_id_salt("release-notes-version")
            .selected_text(label(&selected))
            .width(300.)
            .show_ui(ui, |ui| {
                for version in self.notes.keys().rev() {
                    ui.selectable_value(&mut selected, version.clone(), label(version));
                }
            });
        let note = &self.notes[&selected];
        ui.horizontal_wrapped(|ui| {
            if let Some(time) = note.published {
                ui.weak(time.with_timezone(&chrono::Local).format("%b %-d, %Y").to_string());
            }
            if note.prerelease {
                ui.weak("Beta");
            }
            ui.hyperlink_to("View on GitHub", &note.url);
        });
        ui.push_id(("release-note", &selected), |ui| {
            if note.markdown.trim().is_empty() {
                ui.weak("This release has no published notes.");
            } else {
                reader::markdown(ui, &note.markdown, false);
            }
        });
        self.selected_note = Some(selected);
        if let Some(page) = self.next_notes_page
            && ui.add_enabled(self.job.is_none(), egui::Button::new("Load older releases")).clicked()
        {
            self.run(UpdateWork::Check(page));
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, has_drafts: bool, submitting: bool) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        let mut restart = false;
        #[cfg(target_os = "android")]
        let restart = {
            let _ = (has_drafts, submitting);
            false
        };
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(result) => {
                    self.job = None;
                    match result {
                        Ok(UpdateResult::Checked(page, releases)) => {
                            self.status.clear();
                            if page == 1 {
                                self.notes.clear();
                                self.update = releases.update;
                                if self.update.is_none() {
                                    self.status = "No newer compatible release on GitHub.".into();
                                }
                            }
                            self.notes.extend(releases.notes);
                            self.next_notes_page = releases.next_page;
                        }
                        Ok(UpdateResult::Downloaded) => {
                            self.status.clear();
                            self.update = None;
                        }
                        #[cfg(target_os = "android")]
                        Ok(UpdateResult::OpenedApk) => {
                            self.status = "Continue in the Android installer.".into();
                        }
                        Err(error) => self.status = format!("Update failed. {error:#}"),
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(Duration::from_millis(150)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.status = "The update check stopped. Try again.".into();
                }
            }
        }
        ui.separator();
        ui.heading("Updates");
        ui.weak(format!("Spindle · {}", crate::version()));
        let staged = crate::updates::staged_version();
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(version) = &staged {
            let can_restart = self.job.is_none() && !submitting;
            self.confirm_restart &= has_drafts;
            ui.horizontal_wrapped(|ui| {
                if self.confirm_restart {
                    ui.label("Restarting will clear unsent drafts.");
                    if ui
                        .add_enabled(can_restart, egui::Button::new("Restart and discard drafts"))
                        .clicked()
                    {
                        restart = true;
                        self.confirm_restart = false;
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_restart = false;
                    }
                } else {
                    ui.label(format!("Version {version} is ready to install"));
                    if ui
                        .add_enabled(can_restart, egui::Button::new("Restart to update"))
                        .on_disabled_hover_text("Wait for the current download, check, or message submission to finish.")
                        .clicked()
                    {
                        self.confirm_restart = has_drafts;
                        restart = !has_drafts;
                    }
                }
            });
        }
        #[cfg(target_os = "android")]
        if let Some(version) = &staged {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Version {version} downloaded"));
                if ui
                    .add_enabled(self.job.is_none(), egui::Button::new("Open APK"))
                    .clicked()
                {
                    self.run(UpdateWork::OpenApk);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(self.job.is_none(), egui::Button::new("Check for updates")).clicked() {
                self.run(UpdateWork::Check(1));
            }
            if crate::updates::releases_configured() {
                if ui.selectable_label(self.notes_open, "Release notes").clicked() {
                    if self.notes_open {
                        self.notes_open = false;
                    } else {
                        self.show_notes_for(None);
                    }
                }
                ui.hyperlink_to("GitHub Releases", crate::updates::releases_url());
            }
        });
        if let Some(update) = self.update.clone() {
            let downloaded = staged.as_deref() == Some(update.version.to_string().as_str());
            if cfg!(target_os = "android") || !downloaded {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Version {} available", update.version));
                    let label = if downloaded { "Download again" } else { "Download update" };
                    if ui.add_enabled(self.job.is_none(), egui::Button::new(label)).clicked() {
                        self.run(UpdateWork::Download(update.clone()));
                    }
                    if ui.button("What's new").clicked() {
                        self.show_notes_for(Some(update.version));
                    }
                });
            }
        }
        if self.update.is_none()
            && let Some(version) = staged.as_deref().and_then(|version| semver::Version::parse(version).ok())
            && crate::updates::releases_configured()
            && ui.button("What's new in the downloaded update").clicked()
        {
            self.show_notes_for(Some(version));
        }
        if self.job.is_some() {
            ui.spinner();
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
        if self.notes_open {
            self.release_notes(ui, staged.as_deref());
        }
        restart
    }
}

#[derive(Default)]
pub(super) struct ConnectorSetup {
    selected: Option<ConnectorPage>,
    job: Option<ConnectorJob>,
    status: Option<(crate::connectors::Service, String)>,
    github_lookup: Option<std::sync::mpsc::Receiver<anyhow::Result<()>>>,
    pub(super) github_error: Option<anyhow::Error>,
    // After opening publisher setup, refresh discovery once the user returns.
    github_setup_was_unfocused: Option<bool>,
    github_app_editor: Option<crate::connectors::GitHubRegistration>,
    permissions: crate::connectors::Permissions,
    saved_permissions: crate::connectors::Permissions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectorAction {
    SignIn,
    Disconnect,
    Restrict,
}

enum ConnectorEvent {
    Code(String),
    Finished(anyhow::Result<()>),
}

struct ConnectorJob {
    service: crate::connectors::Service,
    action: ConnectorAction,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    events: std::sync::mpsc::Receiver<ConnectorEvent>,
    code: Option<String>,
}

#[derive(Clone, Copy)]
enum ConnectorPage {
    Service(crate::connectors::Service),
    Obsidian,
}

impl ConnectorSetup {
    fn registration_button(&mut self, ui: &mut egui::Ui, service: crate::connectors::Service) {
        use crate::connectors::{GitHubSetup, Service};
        if service == Service::GitHub {
            let issue = self.github_error.as_ref().and_then(|e| e.downcast_ref::<GitHubSetup>());
            let (label, url) = match issue {
                Some(GitHubSetup::Missing) => ("Set up", service.registration_url().to_owned()),
                Some(GitHubSetup::Private) => ("Visibility", "https://github.com/settings/apps/spindle-connector/advanced".to_owned()),
                Some(GitHubSetup::DeviceFlow) => {
                    let Some(install) = service.installation_url() else { return };
                    let Some(slug) = install.path_segments().and_then(|mut parts| parts.nth(1)) else { return };
                    ("General", format!("https://github.com/settings/apps/{slug}"))
                }
                None => return,
            };
            if ui.button(label).on_hover_text("Open GitHub app settings in your browser").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                if issue != Some(&GitHubSetup::DeviceFlow) {
                    self.github_setup_was_unfocused = Some(false);
                }
            }
            return;
        }
        let tip = format!("Open app registration for {} in your browser", service.label());
        if ui.button("Set up").on_hover_text(tip).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(service.registration_url()));
            let guidance = match service {
                Service::GitHub => unreachable!(),
                Service::OneDrive | Service::Outlook => "Register a mobile and desktop app. Include its public client ID in the next Spindle release.",
                Service::Gmail | Service::GoogleDrive => "Create a Desktop app client in the connector’s Google Cloud project. Include its public client ID in the next release.",
                Service::Dropbox => "Create a scoped Dropbox app. Include its public app key in the next Spindle release.",
                Service::Box => "In Box, choose New App, then User. Include its public client ID and hosted callback service URL in the next release.",
            };
            self.status = Some((service, guidance.into()));
        }
    }

    fn check_github(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        if let Some(left) = &mut self.github_setup_was_unfocused {
            if !ctx.input(|input| input.focused) {
                *left = true;
            } else if *left {
                self.github_setup_was_unfocused = None;
                self.github_error = None;
            }
        }
        if let Some(receiver) = &self.github_lookup {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("GitHub connection check stopped.")),
            };
            self.github_lookup = None;
            self.github_error = result.err();
        }
        if self.github_error.is_some() || crate::connectors::Service::GitHub.sign_in_blocker().is_none() {
            return;
        }
        let (send, receive) = std::sync::mpsc::channel();
        self.github_lookup = Some(receive);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(crate::connectors::discover_github_registration()));
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    fn select(&mut self, page: Option<ConnectorPage>) {
        self.selected = page;
    }

    fn start(&mut self, ctx: &egui::Context, service: crate::connectors::Service, action: ConnectorAction) {
        let permissions = self.permissions;
        let (send, events) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = cancel.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(anyhow::Error::from)
                .and_then(|runtime| runtime.block_on(async {
                    match action {
                        ConnectorAction::SignIn => service.sign_in(permissions, &stop, |code| {
                            let _ = send.send(ConnectorEvent::Code(code));
                            ctx.request_repaint();
                        }).await,
                        ConnectorAction::Disconnect => service.disconnect().await,
                        ConnectorAction::Restrict => service.restrict(permissions).await,
                    }
                }));
            let _ = send.send(ConnectorEvent::Finished(result));
            ctx.request_repaint();
        });
        self.job = Some(ConnectorJob { service, action, cancel, events, code: None });
        self.status = (action == ConnectorAction::SignIn && crate::connectors::needs_publisher(service))
            .then(|| (service, format!("Opened the {} sign-in page. {}", service.label(), crate::connectors::PUBLISHER_NOTE)));
    }

    fn poll(&mut self) {
        let Some(job) = self.job.as_mut() else { return };
        let status = loop {
            match job.events.try_recv() {
                Ok(ConnectorEvent::Code(code)) => job.code = Some(code),
                Ok(ConnectorEvent::Finished(result)) => break result.map_or_else(
                    |error| {
                        let message = format!("{error:#}");
                        if job.service == crate::connectors::Service::GitHub {
                            self.github_error = Some(error);
                        }
                        message
                    },
                    |()| match job.action {
                        ConnectorAction::SignIn => "Connected and verified".into(),
                        ConnectorAction::Disconnect => "Disconnected on this device".into(),
                        ConnectorAction::Restrict => "Permissions saved".into(),
                    },
                ),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break "The account operation stopped.".into(),
            }
        };
        self.status = Some((job.service, status));
        self.job = None;
    }
}

#[derive(Default)]
pub(super) struct LocalServers {
    host: String,
    search: Option<std::sync::mpsc::Receiver<anyhow::Result<Vec<crate::local_servers::Server>>>>,
    results: Vec<crate::local_servers::Server>,
    status: String,
}

impl Desktop {
    pub(super) fn provider_name(&self, id: &str) -> &str {
        self.view.state.provider_name(id)
    }

    pub(super) fn model_picker(&mut self, ui: &mut egui::Ui, compact: bool, max_width: f32) {
        let current = self.view.state.model.clone();
        let (id, model) = route(&current);
        let model = crate::sync::model_relay::spec(&self.view.state,&current).map_or(model, |s| s.label.as_str());
        let full_label = format!("{}  /  {}", self.provider_name(id), model);
        let button = if max_width < 94. {
            control(ui, Icon::Chip, "", egui::vec2(max_width.clamp(1., 39.), 34.), false)
        } else {
            let label = if model.is_empty() {
                "Select model".to_string()
            } else if compact {
                model.to_owned()
            } else {
                format!(
                    "{}   /   {}",
                    self.provider_name(id).chars().take(12).collect::<String>(),
                    model.chars().take(24).collect::<String>()
                )
            };
            let width = (ui.fonts(|f| {
                f.layout_no_wrap(label.clone(), egui::FontId::proportional(14.), ink())
                    .size()
                    .x
            }) + 58.).min(max_width);
            let (rect, button) =
                ui.allocate_exact_size(egui::vec2(width, 34.), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 7, if button.hovered() { line() } else { panel() });
            draw(
                ui,
                Icon::Chip,
                egui::Rect::from_center_size(
                    rect.left_center() + egui::vec2(14., 0.),
                    egui::vec2(16., 16.),
                ),
                accent(),
            );
            let mut label = egui::text::LayoutJob::simple(
                label,
                egui::FontId::proportional(14.),
                ink(),
                (width - 52.).max(1.),
            );
            label.wrap.max_rows = 1;
            label.wrap.break_anywhere = true;
            let label = ui.fonts(|fonts| fonts.layout_job(label));
            ui.painter().galley(
                rect.left_center() + egui::vec2(28., -label.size().y / 2.),
                label,
                ink(),
            );
            draw(
                ui,
                Icon::Chevron,
                egui::Rect::from_center_size(
                    rect.right_center() - egui::vec2(14., 0.),
                    egui::vec2(14., 14.),
                ),
                muted(),
            );
            button
        };
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, &full_label)
        });
        let button = button.on_hover_text(format!("{full_label}  ·  Ctrl+K"));
        let menu = ComposerMenu::Models;
        let open = menu.open_if_requested(ui, &button, &mut self.requested_composer_menu);
        if open || (button.clicked() && ComposerMenu::current(ui.ctx()) != Some(menu)) {
            self.search.clear();
            self.select_focus = !cfg!(target_os = "android");
        }
        menu.show(ui, &button, 420., |ui, height| self.model_menu(ui, height));
    }

    pub(super) fn show_models(&mut self) {
        self.requested_composer_menu = Some(ComposerMenu::Models);
    }

    fn model_menu(&mut self, ui: &mut egui::Ui, height: f32) {
        let current = self.view.state.model.clone();
        let enter = ui.horizontal(|ui| {
            symbol(ui, Icon::Search, muted());
            let width = (ui.available_width() - 42.).max(40.);
            let enter = ui.memory(|mem| mem.has_focus(ui.make_persistent_id("model-search")))
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            let search = self.android_ime.field(
                ui,
                "model-search",
                &mut self.search,
                Default::default(),
                |field| {
                    field
                        .desired_width(width)
                        .hint_text("Search model or provider")
                },
            );
            if self.select_focus && !ui.is_sizing_pass() {
                search.request_focus();
                self.select_focus = false;
            }
            if control(
                ui,
                Icon::Star,
                "",
                egui::vec2(29., 27.),
                self.favorites_only,
            )
            .on_hover_text("Show favorites only")
            .clicked()
            {
                self.favorites_only = !self.favorites_only;
            }
            enter
        }).inner;
        ui.separator();
        let query = self.search.trim().to_lowercase();
        let mut matches = self
            .view
            .models
            .iter()
            .filter(|m| {
                let (p, name) = route(m);
                (name.to_lowercase().contains(&query)
                    || self.provider_name(p).to_lowercase().contains(&query))
                    && (!self.favorites_only || self.view.state.favorites.contains(m))
                    && (!self.view.state.hidden_models.contains(*m)
                        || **m == self.view.state.model)
            })
            .cloned()
            .collect::<Vec<_>>();
        matches.sort_by_cached_key(|m| {
            let (p, name) = route(m);
            (
                self.provider_name(p).to_lowercase(),
                p.to_owned(),
                !self.view.state.favorites.contains(m),
                name.to_lowercase(),
            )
        });
        let mut chosen = if enter {
            matches.first().cloned()
        } else {
            None
        };
        egui::ScrollArea::vertical()
            .id_salt("model-results")
            .max_height((height - 74.).clamp(26., 320.))
            .show(ui, |ui| {
                let mut last = String::new();
                for key in &matches {
                    let (p, tag) = route(key);
                    let tag = crate::sync::model_relay::spec(&self.view.state,key).map_or(tag, |s| s.label.as_str()).to_owned();
                    if last != p {
                        ui.add_space(4.);
                        let name = self.provider_name(p);
                        ui.add(egui::Label::new(
                            Text::new(name)
                                .size(12.)
                                .strong()
                                .color(accent()),
                        ).truncate()).on_hover_text(name);
                        last = p.into();
                    }
                    ui.horizontal(|ui| {
                        if control(
                            ui,
                            Icon::Star,
                            "",
                            egui::vec2(25., 27.),
                            self.view.state.favorites.contains(key),
                        )
                        .on_hover_text("Toggle favorite")
                        .clicked()
                        {
                            self.send(format!("/favorite {key}"));
                        }
                        let width = (ui.available_width() - 75.).max(32.);
                        if ui
                            .add_sized(
                                [width, 29.],
                                egui::Button::new(&tag).frame(false).truncate(),
                            )
                            .on_hover_text(&tag)
                            .clicked()
                        {
                            chosen = Some(key.clone());
                        }
                        self.capability_icons(ui, key, 14., true);
                        if key == &current {
                            symbol(ui, Icon::Check, accent());
                        }
                    });
                }
                if matches.is_empty() {
                    ui.label("No matching models.");
                }
            });
        if let Some(m) = chosen {
            self.send(format!("/model {m}"));
            ComposerMenu::dismiss(ui.ctx());
            self.focus = !cfg!(target_os = "android");
        }
        ui.separator();
        if control(
            ui,
            Icon::Plug,
            "Manage providers",
            egui::vec2(ui.available_width().min(200.), 30.),
            false,
        )
        .clicked()
        {
            self.open_settings();
            self.preferences_tab = false;
            self.models_tab = false;
            self.memory_tab = false;
            self.sandbox_tab = false;
            self.sync_tab = false;
            self.integration_tab = None;
            ComposerMenu::dismiss(ui.ctx());
        }
    }

    pub(super) fn dismiss_settings_forms(&mut self) {
        self.provider_setup = ProviderSetup::Connections;
        self.connection = Connection::default();
        #[cfg(not(target_os = "android"))]
        { self.keepass = Default::default(); }
        self.settings_feedback.clear();
        self.browser_setup.manage = None;
        self.app_control_manage = false;
        self.connector_setup.select(None);
        self.plugin_detail = None;
    }

    pub(super) fn open_import_settings(&mut self) {
        self.open_settings();
        self.dismiss_settings_forms();
        self.integration_tab = Some(IntegrationTab::Imports);
    }

    /// The settings title and tabs, kept above the scrolling settings page.
    pub(super) fn settings_tabs(&mut self, ui: &mut egui::Ui) {
        if self.provider_setup != ProviderSetup::Connections {
            return;
        }
        let visible_width = (ui.clip_rect().right() - ui.cursor().left()).max(0.);
        ui.set_max_width(ui.available_width().min(visible_width).min(780.));
        ui.add_space(8.);
        // Narrow windows show the tabs as icons only.
        let compact = ui.available_width() < 640.;
        ui.label(Text::new("Settings").size(if compact { 24. } else { 31. }).color(ink()));
        ui.horizontal_wrapped(|ui| {
            let providers = !self.preferences_tab
                && !self.models_tab
                && !self.memory_tab
                && !self.sandbox_tab
                && !self.sync_tab
                && self.integration_tab.is_none();
            if crate::widgets::tab(ui, Icon::Server, "Model providers", 162., providers, compact).clicked()
            {
                self.preferences_tab = false;
                self.models_tab = false;
                self.memory_tab = false;
                self.sandbox_tab = false;
                self.sync_tab = false;
                self.integration_tab = None;
            }
            if crate::widgets::tab(ui, Icon::Chat, "Models", 110., self.models_tab, compact).clicked()
            {
                self.preferences_tab = false;
                self.models_tab = true;
                self.memory_tab = false;
                self.sandbox_tab = false;
                self.sync_tab = false;
                self.integration_tab = None;
            }
            if crate::widgets::tab(ui, Icon::Memory, "Memory", 112., self.memory_tab, compact).clicked()
            {
                self.preferences_tab = false;
                self.models_tab = false;
                self.memory_tab = true;
                self.sandbox_tab = false;
                self.sync_tab = false;
                self.integration_tab = None;
            }
            if crate::widgets::tab(ui, Icon::Shield, "Sandbox", 118., self.sandbox_tab, compact).clicked()
            {
                self.preferences_tab = false;
                self.models_tab = false;
                self.memory_tab = false;
                self.sandbox_tab = true;
                self.sync_tab = false;
                self.integration_tab = None;
            }
            if crate::widgets::tab(ui, Icon::Cycle, "Sync", 96., self.sync_tab, compact).clicked() {
                self.preferences_tab = false;
                self.models_tab = false;
                self.memory_tab = false;
                self.sandbox_tab = false;
                self.sync_tab = true;
                self.integration_tab = None;
            }
            if crate::widgets::tab(ui, Icon::Settings, "Preferences", 136., self.preferences_tab, compact).clicked()
            {
                self.preferences_tab = true;
                self.models_tab = false;
                self.memory_tab = false;
                self.sandbox_tab = false;
                self.sync_tab = false;
                self.integration_tab = None;
            }
            for (tab, icon, label, width) in [
                (IntegrationTab::Plugins, Icon::Plug, "Plugins", 108.),
                (IntegrationTab::ComputerUse, Icon::Screen, "Computer use", 155.),
                (IntegrationTab::Connectors, Icon::Hub, "Connectors", 128.),
                (IntegrationTab::Troubleshooting, Icon::Tool, "Troubleshooting", 165.),
                (IntegrationTab::Imports, Icon::Import, "Imports", 108.),
            ] {
                if crate::widgets::tab(ui, icon, label, width, self.integration_tab == Some(tab), compact).clicked() {
                    self.preferences_tab = false;
                    self.models_tab = false;
                    self.memory_tab = false;
                    self.sandbox_tab = false;
                    self.sync_tab = false;
                    self.integration_tab = Some(tab);
                    self.browser_setup.manage = None;
                    self.app_control_manage = false;
                    self.connector_setup.select(None);
                    self.plugin_detail = None;
                }
            }
        });
        ui.add_space(8.);
    }

    pub(super) fn settings(&mut self, ui: &mut egui::Ui) {
        #[cfg(not(target_os = "android"))]
        if let Some(connection) = self.keepass.poll(ui) {
            self.send(format!("/connect {}", serde_json::to_string(&connection).unwrap()));
        }
        let visible_width = (ui.clip_rect().right() - ui.cursor().left()).max(0.);
        let width = ui.available_width().min(visible_width).min(780.);
        ui.set_max_width(width);
        if self.provider_setup != ProviderSetup::Connections {
            ui.add_space(8.);
            self.add_provider_panel(ui);
            return;
        }
        ui.add_space(4.);
        ui.add_space(12.);
        if let Some(tab) = self.integration_tab {
            self.integration_settings(ui, tab);
            return;
        }
        if self.sync_tab {
            egui::CollapsingHeader::new("Remote execution")
                .show(ui, |ui| self.execution_routes(ui, crate::sync::placement::Scope::Chat(self.view.state.chat_id)));
            self.sync_settings(ui);
            return;
        }
        if self.models_tab {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Image and voice providers are set up in");
                for (label, kind) in [("Model providers › Image", ProviderKind::Image), ("Model providers › Voice", ProviderKind::Voice)] {
                    if ui.link(label).clicked() {
                        self.models_tab = false;
                        self.provider_kind = kind;
                    }
                }
            });
            ui.add_space(8.);
            self.models_settings(ui);
            return;
        }
        if self.sandbox_tab {
            self.sandbox_settings(ui);
            return;
        }
        if self.memory_tab {
            self.memory_settings(ui);
            return;
        }
        if self.preferences_tab {
            let mut prefs = self.view.state.preferences.clone();
            let mut changed = false;
            egui::Frame::new()
                .fill(panel())
                .inner_margin(16)
                .corner_radius(10)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(Text::new("Conversation").size(19.).strong());
                    changed |= ui.checkbox(&mut prefs.compact_composer, "Always use compact toolbar")
                        .on_hover_text("Keep message tools under + on this device, even in wide chats.")
                        .changed();
                    ui.horizontal(|ui| {
                        ui.label("Message text size");
                        changed |= ui
                            .add(egui::Slider::new(&mut prefs.text_size, 14..=22).suffix(" px"))
                            .changed();
                    });
                    changed |= ui
                        .checkbox(&mut prefs.enter_sends, "Send with Enter when idle")
                        .changed();
                    ui.label(
                        Text::new(if prefs.enter_sends {
                            "Shift+Enter adds a new line."
                        } else {
                            "Ctrl+Enter sends a message. Enter adds a new line."
                        })
                        .size(13.)
                        .color(muted()),
                    );
                    ui.label("While the current conversation is working");
                    let send = if prefs.enhancement_workflows { "sends a follow-up" } else { "steers" };
                    changed |= ui.radio_value(&mut prefs.enter_steers, true, format!("Enter {send} · Ctrl+Enter queues")).changed();
                    changed |= ui.radio_value(&mut prefs.enter_steers, false, format!("Enter queues · Ctrl+Enter {send}")).changed();
                    ui.add_space(8.);
                    changed |= ui.checkbox(&mut prefs.enhancement_workflows, "Enhancements")
                        .on_hover_text("Prepare a task brief and coordinate follow-ups. Extra calls use more tokens.").changed();
                });
            ui.add_space(14.);
            ui.heading("Tool step limits");
            ui.weak("Maximum number of tool steps per request before Spindle stops.");
            ui.horizontal_wrapped(|ui| {
                ui.label("Conversations");
                changed |= ui.add(egui::DragValue::new(&mut prefs.tool_steps.conversation)
                    .range(1..=u32::MAX)).changed();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Bobbins");
                changed |= ui.add(egui::DragValue::new(&mut prefs.tool_steps.bobbins)
                    .range(1..=u32::MAX)).changed();
            });
            ui.add_space(14.);
            ui.heading("Run limits");
            ui.weak("Set a limit for each conversation request or Bobbin run. Zero means unlimited.");
            ui.horizontal_wrapped(|ui| {
                ui.label("Model calls");
                changed |= ui.add(egui::DragValue::new(&mut prefs.run_limits.calls)
                    .range(0..=u32::MAX)).changed();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Input and output tokens");
                changed |= ui.add(egui::DragValue::new(&mut prefs.run_limits.tokens)
                    .speed(100.).range(0..=1_000_000_000_u64)).changed();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Elapsed minutes");
                changed |= ui.add(egui::DragValue::new(&mut prefs.run_limits.minutes)
                    .range(0..=525_600)).changed();
            });
            ui.weak("Calls include retries and helpers. Time starts with the first model call and includes waits. Token use is estimated when unavailable. A provider may exceed the estimate on the last call.");
            #[cfg(windows)]
            {
                ui.add_space(14.);
                ui.heading("Windows notifications");
                let notifications = &mut prefs.reply_notifications;
                changed |= ui.checkbox(&mut notifications.enabled, "Notify when a reply finishes and Spindle is out of focus").changed();
                changed |= ui.checkbox(&mut notifications.approvals, "Notify when a chat needs your approval").changed();
                changed |= ui.add_enabled(notifications.enabled || notifications.approvals, egui::Checkbox::new(
                    &mut notifications.show_text, "Show reply text and chat names in notifications",
                )).changed();
                ui.weak("Windows can display notification details on the lock screen and in Notification Center.");
            }
            ui.add_space(14.);
            ui.heading("Appearance");
            ui.add_space(5.);
            changed |= ui.checkbox(&mut prefs.nerd_stats, "Show nerd stats").changed();
            ui.weak("Show context usage, generation speed, and output token counts in chats.");
            ui.add_space(8.);
            ui.horizontal(|ui| {
                for (theme, label, tip) in [
                    (
                        crate::widgets::Theme::System,
                        "System",
                        "Follow Windows' light or dark setting",
                    ),
                    (crate::widgets::Theme::Light, "Light", "Light backgrounds"),
                    (crate::widgets::Theme::Dark, "Dark", "Charcoal backgrounds"),
                ] {
                    if ui
                        .selectable_label(prefs.theme == theme, label)
                        .on_hover_text(tip)
                        .clicked()
                        && prefs.theme != theme
                    {
                        prefs.theme = theme;
                        changed = true;
                    }
                }
            });
            ui.add_space(10.);
            ui.heading("Accent color");
            ui.horizontal_wrapped(|ui| {
                for a in crate::widgets::Accent::ALL {
                    let selected = prefs.accent == a;
                    let (rect, r) =
                        ui.allocate_exact_size(egui::vec2(30., 30.), egui::Sense::click());
                    let painter = ui.painter();
                    painter.circle_filled(rect.center(), 11., a.color());
                    if selected {
                        painter.circle_stroke(rect.center(), 14., egui::Stroke::new(2_f32, ink()));
                    } else if r.hovered() {
                        painter.circle_stroke(
                            rect.center(),
                            14.,
                            egui::Stroke::new(1_f32, muted()),
                        );
                    }
                    if r.on_hover_text(a.name()).clicked() && !selected {
                        prefs.accent = a;
                        changed = true;
                    }
                }
            });
            ui.add_space(14.);
            if cfg!(any(windows, target_os = "linux")) {
                ui.heading("Startup and background");
                let mut login = prefs.start_on_sign_in.unwrap_or(prefs.background);
                if ui.checkbox(&mut prefs.background, "Keep Spindle running in the tray").changed() {
                    prefs.start_on_sign_in = Some(login);
                    changed = true;
                }
                ui.weak("Closing the window keeps sync and schedules running.");
                if ui.checkbox(&mut login, "Start Spindle when I sign in").changed() {
                    self.send(if login { "/service install" } else { "/service uninstall" });
                }
                ui.add_space(14.);
            }
            #[cfg(target_os = "android")]
            {
                crate::android_background::settings(ui);
                ui.add_space(14.);
            }
            ui.heading("Model guidance");
            changed |= ui.checkbox(&mut prefs.over_18, "I’m over 18").changed();
            ui.weak("When unchecked, Spindle asks models to respond in a way suitable for minors. Models may ignore this guidance. Parental supervision is still needed.");
            ui.add_space(14.);
            ui.heading("Web region");
            ui.weak("Set a different country for shopping and regional searches, for example when using a VPN. This override stays on this device.");
            if !prefs.web_country.is_empty() {
                ui.label(format!("Using {} as your manual country override", prefs.web_country));
            }
            let mut country = self.web_country_draft.take().unwrap_or_else(|| prefs.web_country.clone());
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut country).hint_text("US, CA, MX…")
                    .desired_width(90.).char_limit(2));
                let code = crate::browser::country_code(&country);
                if ui.add_enabled(code.as_ref().is_some_and(|code| code != &prefs.web_country),
                    egui::Button::new("Save country override")).clicked() && let Some(code) = code {
                    country = code.clone();
                    prefs.web_country = code;
                    changed = true;
                }
                if !prefs.web_country.is_empty() && ui.button("Clear override").clicked() {
                    country.clear();
                    prefs.web_country.clear();
                    changed = true;
                }
            });
            self.web_country_draft = (country != prefs.web_country).then_some(country);
            if crate::location::SUPPORTED {
                match prefs.use_os_location {
                    Some(true) => {
                        if ui.button("Turn off device location access").clicked() {
                            prefs.use_os_location = Some(false);
                            changed = true;
                        }
                    }
                    Some(false) => {
                        if ui.button("Ask again next time").clicked() {
                            prefs.use_os_location = None;
                            changed = true;
                        }
                    }
                    None => { ui.weak("Spindle asks in chat when a web request needs a country."); }
                }
            }
            ui.add_space(14.);
            ui.heading("Context compaction");
            ui.weak("Summarize older exchanges before the next request when the estimated prompt reaches this threshold.");
            changed |= compaction_controls(ui, &mut prefs.compaction);
            ui.separator();
            ui.label(Text::new("Review council").size(20.).strong());
            ui.label(Text::new("Choose up to four models for /council. Each receives the review material independently and returns feedback.").color(muted()));
            let mut roster = self.view.state.council.clone();
            for member in self.view.state.council.clone() {
                let (p, tag) = route(&member);
                let name = format!("{} / {tag}", self.provider_name(p));
                let available = self.view.models.contains(&member);
                let row = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(egui::vec2(width, 32.), row, |ui| {
                    let remove = ui.add_enabled(
                        roster.len() > 1,
                        egui::Button::new("Remove").min_size(egui::vec2(0., 32.)),
                    ).on_hover_text(format!("Remove {name} from the council"));
                    if remove.clicked() {
                        roster.retain(|m| m != &member);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        symbol(ui, Icon::Chip, accent());
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(name).wrap());
                            if !available {
                                ui.weak("Unavailable");
                            }
                        });
                    });
                });
            }
            if roster.len() < 4 {
                crate::widgets::InlineChoice::from_id_salt("council-add")
                    .selected_text("Add a model…")
                    .width(width.min(340.))
                    .show_ui(ui, |ui| {
                        for m in &self.view.models {
                            let (p, tag) = route(m);
                            if !roster.contains(m)
                                && ui
                                    .add(egui::Button::new(format!("{} / {tag}", self.provider_name(p))).wrap())
                                    .clicked()
                            {
                                roster.push(m.clone());
                            }
                        }
                    });
            }
            if roster != self.view.state.council {
                self.send(format!("/council set {}", roster.join(" ")));
            }
            ui.add_space(14.);
            ui.heading("Tool approvals");
            ui.label("What each model may do without asking is set by its trust level.");
            if ui.button("Open model trust").clicked() {
                self.preferences_tab = false;
                self.models_tab = false;
                self.memory_tab = false;
                self.sandbox_tab = true;
                self.sync_tab = false;
                self.integration_tab = None;
            }
            if changed {
                self.send(format!(
                    "/preferences {}",
                    serde_json::to_string(&prefs).unwrap()
                ));
            }
            ui.add_space(14.);
            self.show_updates(ui);
            ui.add_space(14.);
            egui::CollapsingHeader::new("Credits and licenses").show(ui, |ui| {
                reader::markdown(ui, include_str!("../../docs/credits.md"), false);
                ui.hyperlink_to(
                    "Third-party notices and dependency licenses",
                    "https://github.com/Crasim/Spindle/blob/main/THIRD-PARTY-NOTICES.md",
                );
            });
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for kind in ProviderKind::ALL {
                if ui
                    .selectable_label(self.provider_kind == kind, kind.label())
                    .on_hover_text(kind.describe())
                    .clicked()
                {
                    self.provider_kind = kind;
                }
            }
        });
        ui.add_space(10.);
        match self.provider_kind {
            ProviderKind::Chat => {}
            ProviderKind::Image => {
                let prefs = self.view.state.preferences.clone();
                if let Some(c) = self.images.show(ui, &prefs) {
                    self.send(c);
                }
                return;
            }
            ProviderKind::Voice => {
                let prefs = self.view.state.preferences.clone();
                let speech = self.speech_settings();
                if let Some(c) =
                    self.voice_form
                        .show(ui, &prefs, &speech, &self.view.speech, &self.view.audio)
                {
                    self.send(c);
                }
                return;
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(Text::new("Connections").size(20.).strong());
            if ui.button("+  Add provider").clicked() {
                #[cfg(not(target_os = "android"))]
                { self.keepass = Default::default(); }
                self.provider_setup = ProviderSetup::Choose;
                self.settings_feedback.clear();
            }
        });
        ui.label(
            Text::new("Connect a model server, then choose its models in the composer.")
                .size(14.)
                .color(muted()),
        );
        ui.add_space(8.);
        let mut guard = self.view.state.development_only;
        ui.strong("Household usage");
        if ui.checkbox(&mut guard, "Block ChatGPT sign-in and the Codex CLI in this workspace").changed() {
            self.send(format!("/development-only {guard}"));
        }
        let mut reserve = self.view.state.household_reserve;
        let mut enabled = reserve > 0;
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut enabled,"Keep a ChatGPT plan reserve").changed() {
                reserve=if enabled {20} else {0};
                self.send(format!("/household-reserve {reserve}"));
            }
            if enabled && ui.add(egui::DragValue::new(&mut reserve).range(1..=100).suffix("%")).changed() {
                self.send(format!("/household-reserve {reserve}"));
            }
        });
        if guard {ui.weak("The full block takes priority over a reserve.");}
        if enabled {
            ui.weak("Stops new ChatGPT requests at the reserve or without a fresh plan report. The Codex CLI stays blocked. A request already sent can cross the threshold.");
            if !guard {
                for p in self.view.state.providers.iter().filter(|p|p.protocol==Protocol::ChatGpt) {
                    ui.label(format!("{} · {}",p.name,p.plan_status(reserve)));
                }
            }
        }
        ui.weak("Local models and separate API accounts remain available. Other devices and external tools have their own settings.");
        #[cfg(not(target_os = "android"))]
        if let Some(command) = self.optional_tools.show(ui, self.view.job.is_some()) {
            self.send(command);
        }
        self.local_server_settings(ui);
        ui.add_space(8.);
        let profiles = self.view.state.providers.clone();
        let endpoint = crate::ollama::endpoint();
        let mut connections: Vec<_> = profiles
            .iter()
            .map(|p| {
                (
                    p.name.as_str(),
                    p.id.as_str(),
                    p.base.as_str(),
                    p.models.len(),
                    Some(p),
                )
            })
            .collect();
        if self.view.state.preferences.ollama_on {
            let count = |id| self.view.models.iter().filter(|m| route(m).0 == id).count();
            connections.push(("Ollama", "ollama", endpoint.as_str(), count("ollama"), None));
            let cloud = count("ollama-cloud");
            if cloud > 0 || route(&self.view.state.model).0 == "ollama-cloud" {
                connections.push((
                    "Ollama Cloud",
                    "ollama-cloud",
                    "Via your signed-in local Ollama server",
                    cloud,
                    None,
                ));
            }
        }
        if connections.is_empty() {
            ui.weak("Add a provider to connect your first model.");
        }
        connections.sort_by_cached_key(|(name, id, ..)| (name.to_lowercase(), *id));
        for (name, id, base, models, profile) in connections {
            ui.push_id(("provider", id), |ui| self.provider_row(ui, id, name, base, models));
            if id == "ollama" {
                // Where Ollama runs: this computer by default, or another one on the network.
                let saved = self.view.state.preferences.ollama.clone();
                let mut save = None;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Ollama address");
                    let field = self.ollama_address.get_or_insert_with(|| saved.clone());
                    let width = (ui.available_width() - 52.).clamp(80., 320.);
                    let edit = self.android_ime.field(
                        ui,
                        "ollama-address",
                        field,
                        Default::default(),
                        |field| {
                            field
                                .hint_text("http://localhost:11434")
                                .desired_width(width)
                        },
                    );
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let changed = field.trim() != saved;
                    if (ui.add_enabled(changed, egui::Button::new("Save")).clicked()
                        || (enter && changed))
                        && !self.view.connecting
                    {
                        save = Some(field.trim().to_owned());
                    }
                });
                if let Some(address) = save {
                    self.set_ollama(true, address);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("API key");
                    self.android_ime.field(ui, "local-ollama-key", &mut self.ollama_key,
                        super::android_ime::Field { password: true, ..Default::default() },
                        |field| field.hint_text("Optional").desired_width(170.));
                    let save = ui.add_enabled(!self.ollama_key.trim().is_empty(), egui::Button::new("Save key")).clicked();
                    let clear = ui.button("Clear key").clicked();
                    if save || clear {
                        let key = std::mem::take(&mut self.ollama_key);
                        self.send(format!("/ollama-key {}", serde_json::json!([saved, if clear { "" } else { key.trim() }])));
                    }
                });
            }
            let Some(p) = profile else { continue };
            #[cfg(not(target_os = "android"))]
            self.keepass.row(ui, p);
            #[cfg(any(windows, target_os = "android"))]
            if p.protocol == Protocol::ChatGpt {
                ui.horizontal_wrapped(|ui| {
                    if let Some(r) = &p.registration {
                        ui.label(&r.label);
                    }
                    let label = if p.registration.is_some() {
                        "Sign in again"
                    } else {
                        "Sign in on this device"
                    };
                    if ui
                        .add_enabled(!self.view.connecting, egui::Button::new(label).small())
                        .clicked()
                    {
                        self.send(format!("/reauth {}", p.id));
                    }
                });
            }
            #[cfg(any(windows, target_os = "linux"))]
            if p.protocol == Protocol::ClaudeConsole && p.claude_login.is_some() {
                if ui
                    .add_enabled(
                        !self.view.connecting,
                        egui::Button::new("Sign in again").small(),
                    )
                    .clicked()
                {
                    self.send(format!("/reauth {}", p.id));
                }
            }
        }
        if self.view.connecting {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking provider catalog…");
            });
        }
        if !self.settings_feedback.is_empty() {
            ui.label(Text::new(&self.settings_feedback).size(14.).color(accent()));
        }
    }

    fn integration_settings(&mut self, ui: &mut egui::Ui, tab: IntegrationTab) {
        ui.heading(match tab {
            IntegrationTab::Plugins => "Plugins",
            IntegrationTab::ComputerUse => "Computer use",
            IntegrationTab::Connectors => "Connectors",
            IntegrationTab::Troubleshooting => "Troubleshooting",
            IntegrationTab::Imports => "Imports",
        });
        ui.add_space(10.);
        match tab {
            IntegrationTab::Plugins => {
                self.plugin_settings(ui);
                return;
            }
            IntegrationTab::Connectors => {
                self.connector_settings(ui);
                return;
            }
            IntegrationTab::Troubleshooting => {
                self.troubleshooting(ui);
                return;
            }
            IntegrationTab::Imports => {
                self.conversation_import_panel(ui);
                return;
            }
            IntegrationTab::ComputerUse => {}
        }
        if self.app_control_manage {
            self.app_control_management(ui);
            return;
        }
        if self.browser_setup.builtin_manage {
            self.builtin_web_access(ui);
            return;
        }
        if let Some(browser) = self.browser_setup.manage {
            self.poll_browser_setup(ui);
            self.browser_management(ui, browser);
            return;
        }
        let prefs = &self.view.state.preferences;
        let status = if prefs.block_web { "Web access blocked" } else { prefs.web_access.mode.label() };
        integration_card(ui, Icon::Reader, !prefs.block_web, "Built-in browser", Some(status), |ui| {
            if ui.button("Access").on_hover_text("Manage built-in browser access").clicked() {
                self.browser_setup.builtin_manage = true;
            }
        });
        ui.add_space(8.);
        if cfg!(any(target_os = "windows", target_os = "linux", target_os = "macos")) {
            for cli in crate::engine::cli_helpers::Cli::ALL {
                let mut enabled = self.view.state.cli_helpers.contains(cli.id());
                let status = if enabled { "Available to models on this device".into() }
                    else { format!("Uses your local sign-in · {}", cli.login()) };
                integration_card(ui, Icon::Plug, enabled, cli.label(), Some(&status), |ui| {
                    if crate::widgets::switch(ui, &mut enabled, cli.label()).changed() {
                        self.send(format!("/cli-helper {}", serde_json::json!([cli.id(), enabled])));
                    }
                    ui.hyperlink_to("Setup", cli.docs());
                });
                ui.add_space(8.);
            }
        } else {
            ui.weak("Use Run on to delegate to Codex CLI or Claude Code on a connected computer.");
        }
        if !crate::browser::SUPPORTED {
            self.app_control_card(ui);
            ui.add_space(8.);
            ui.label("Spindle Browser Link is available on Windows and Linux.");
            return;
        }
        self.poll_browser_setup(ui);
        let [edge, chrome] = crate::browser::LinkBrowser::ALL;
        self.browser_settings_card(ui, edge);
        ui.add_space(8.);
        self.browser_settings_card(ui, chrome);
        ui.add_space(8.);
        self.app_control_card(ui);
        let shells = crate::host_shell::available();
        if !shells.is_empty() {
            ui.add_space(8.);
            ui.weak(format!("Local shells: {shells}. Each command requires approval."));
        }
        ui.add_space(12.);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Sandbox").on_hover_text("Sandbox and native builds").clicked() {
                self.integration_tab = None;
                self.sandbox_tab = true;
            }
            if ui.button("Devices").on_hover_text("Connected devices").clicked() {
                self.integration_tab = None;
                self.sync_tab = true;
            }
        });
    }

    fn builtin_web_access(&mut self, ui: &mut egui::Ui) {
        use crate::public_web::{Mode, Site};
        if super::panel_header(ui, "Built-in browser", "Back") {
            self.browser_setup.builtin_manage = false;
            return;
        }
        let mut policy = self.view.state.preferences.web_access.clone();
        let mut changed = false;
        ui.weak("These rules govern the sites the model can read from this device.");
        if self.view.state.preferences.block_web {
            ui.weak("The Sandbox setting currently blocks all model web access.");
        }
        ui.horizontal_wrapped(|ui| {
            for mode in [Mode::PublicOnly, Mode::Allowlist, Mode::Blocklist, Mode::AllowAll] {
                if ui.selectable_label(policy.mode == mode, mode.label()).clicked() && policy.mode != mode {
                    policy.mode = mode;
                    changed = true;
                    self.browser_setup.builtin_error.clear();
                }
            }
        });
        ui.weak(match policy.mode {
            Mode::PublicOnly => "Read public sites on standard web ports.",
            Mode::Allowlist => "Read only listed sites, including internal sites you add.",
            Mode::Blocklist => "Read public and internal sites except the entries below.",
            Mode::AllowAll => "Read public and internal sites reachable from this device.",
        });
        let rules = match policy.mode {
            Mode::Allowlist => Some(&mut policy.allowlist),
            Mode::Blocklist => Some(&mut policy.blocklist),
            _ => None,
        };
        if let Some(rules) = rules {
            ui.weak("A hostname matches exactly. Include the protocol and port to limit access to one origin.");
            ui.horizontal_wrapped(|ui| {
                let width = ui.available_width().clamp(100., 330.);
                self.android_ime.field(ui, "builtin-browser-site", &mut self.browser_setup.builtin_rule, Default::default(), |edit| {
                    edit.hint_text("intranet or http://server.local:8080").desired_width(width)
                });
                if ui.add_enabled(!self.browser_setup.builtin_rule.trim().is_empty() && rules.len() < 128,
                    egui::Button::new("Add")).clicked()
                {
                    match Site::parse(&self.browser_setup.builtin_rule) {
                        Ok(site) => {
                            if !rules.contains(&site) {
                                rules.push(site);
                                changed = true;
                            }
                            self.browser_setup.builtin_rule.clear();
                            self.browser_setup.builtin_error.clear();
                        }
                        Err(error) => self.browser_setup.builtin_error = error.to_string(),
                    }
                }
            });
            if !self.browser_setup.builtin_error.is_empty() {
                ui.colored_label(accent(), &self.browser_setup.builtin_error);
            }
            rules.retain(|site| {
                let removed = ui.horizontal_wrapped(|ui| {
                    ui.label(site.label());
                    ui.small_button("Remove").clicked()
                }).inner;
                changed |= removed;
                !removed
            });
        }
        if changed {
            self.send(format!("/web-access {}", serde_json::json!(policy)));
        }
    }

    fn app_control_card(&mut self, ui: &mut egui::Ui) {
        let mut enabled = self.view.state.preferences.app_control.enabled;
        let supported = crate::computer_use::SUPPORTED;
        integration_card(
            ui,
            Icon::Shield,
            supported && enabled,
            "Control desktop apps",
            (!supported).then_some("Unavailable on this device"),
            |ui| {
                if supported && crate::widgets::switch(ui, &mut enabled, "Control desktop apps").changed() {
                    if !enabled { crate::computer_use::stop(None); }
                    self.set_app_access("enabled", enabled);
                }
                if ui.button("Manage").on_hover_text("Manage desktop access").clicked() {
                    self.app_control_manage = true;
                }
            },
        );
    }

    fn set_app_access(&mut self, setting: &str, allowed: bool) {
        self.send(format!("/desktop-access {}", serde_json::json!([setting, allowed])));
    }

    fn app_control_management(&mut self, ui: &mut egui::Ui) {
        if super::panel_header(ui, "Control desktop apps", "Back") {
            self.app_control_manage = false;
            return;
        }
        ui.add_space(8.);
        ui.label(crate::computer_use::setup_status());
        if !crate::computer_use::SUPPORTED { return; }
        #[cfg(target_os = "linux")]
        {
            use std::sync::mpsc;
            if let Some(check) = &self.app_control_check {
                match check.try_recv() {
                    Ok(status) => { self.app_control_setup = status; self.app_control_check = None; }
                    Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(150)),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.app_control_setup = "The app control setup check stopped.".into();
                        self.app_control_check = None;
                    }
                }
            }
            if ui.add_enabled(self.app_control_check.is_none(), egui::Button::new("Check setup")).clicked() {
                let (tx, rx) = mpsc::channel();
                self.app_control_check = Some(rx);
                self.app_control_setup = "Checking X11 and desktop accessibility…".into();
                let context = ui.ctx().clone();
                std::thread::spawn(move || {
                    let _ = tx.send(crate::computer_use::check_setup());
                    context.request_repaint();
                });
            }
            if !self.app_control_setup.is_empty() { ui.weak(&self.app_control_setup); }
        }
        let settings = self.view.state.preferences.app_control;
        let mut enabled = settings.enabled;
        ui.horizontal_wrapped(|ui| {
            ui.label("Allow app control in this workspace");
            if crate::widgets::switch(ui, &mut enabled, "Allow app control").changed() {
                if !enabled { crate::computer_use::stop(None); }
                self.set_app_access("enabled", enabled);
            }
        });
        ui.add_space(10.);
        ui.strong("Permissions");
        ui.weak("Spindle asks for one-time approval before each allowed action.");
        for (setting, label, mut allowed) in [
            ("list", "List open app windows", settings.list),
            ("inspect", "Read labels and positions in a window", settings.inspect),
            ("click", "Click in an approved window", settings.click),
            ("type", "Type into an approved window", settings.type_text),
        ] {
            if ui.checkbox(&mut allowed, label).changed() {
                crate::computer_use::stop(None);
                self.set_app_access(setting, allowed);
            }
        }
        ui.add_space(10.);
        let current = crate::computer_use::current();
        if let Some(window) = &current {
            ui.label(format!("Active in {window}"));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        let pending = self.view.state.requests.iter().any(|p|
            matches!(p.call.call, crate::tools::Call::DesktopControl(_)));
        if ui.add_enabled(current.is_some() || pending, egui::Button::new("Revoke access")).clicked() {
            crate::computer_use::stop(None);
            self.send("/desktop-release");
        }
        ui.weak("Press Esc to end control. New actions require fresh approval.");
    }

    fn troubleshooting(&mut self, ui: &mut egui::Ui) {
        use crate::diagnostics::{ReportOptions, review_report};
        let state = &self.view.state;
        let now = crate::automation::now();
        let capture = state.diagnostic_capture.as_ref();
        let active = capture.is_some_and(|capture| capture.active(now));
        if let Some(capture) = capture.filter(|_| active) {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs((capture.end - now) as u64));
        }
        let mut command = None;
        egui::Frame::new().fill(raised()).corner_radius(8).inner_margin(12).show(ui, |ui| {
            ui.strong("Troubleshooting capture");
            if let Some(capture) = capture {
                ui.label(if active {
                    format!("Recording until {} · {} events", crate::automation::local_time(capture.end), capture.count())
                } else {
                    format!("Finished {} · {} events", crate::automation::local_time(capture.end), capture.count())
                });
                if capture.omitted > 0 { ui.weak(format!("{} oldest events omitted at the capture limit", capture.omitted)); }
            } else {
                ui.label("Collect a timeline of failures, browser fallbacks, and sync decisions on this device.");
            }
            ui.horizontal_wrapped(|ui| {
                if active {
                    if ui.button("Stop capture").clicked() { command = Some("/diagnostics stop"); }
                } else {
                    let verb = if capture.is_some() { "Replace with" } else { "Start" };
                    if ui.button(format!("{verb} 2-day capture")).clicked() { command = Some("/diagnostics start 2"); }
                    if ui.button(format!("{verb} 3-day capture")).clicked() { command = Some("/diagnostics start 3"); }
                }
            });
        });
        ui.add_space(12.);
        if let Some(command) = command { self.send(command); }
        let state = &self.view.state;
        let failures = &state.failures;
        let sync_events = &state.sync_diagnostics;
        let make_report = |include_models| review_report(failures, sync_events, &state.slow_operations, state.diagnostic_capture.as_ref(),
            ReportOptions { now, include_models, chat_references: false });
        ui.weak("The report uses the current capture when one exists. Reports stay on this device until you share them.");
        ui.checkbox(&mut self.diagnostic_models, "Include model names in the report");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy troubleshooting report").clicked() {
                ui.ctx().copy_text(make_report(self.diagnostic_models));
                self.notice = "Troubleshooting report copied".into();
            }
            #[cfg(windows)]
            if ui.button("Save report…").clicked()
                && let Some(path) = rfd::FileDialog::new().set_file_name("spindle-troubleshooting.txt").save_file()
            {
                let report = make_report(self.diagnostic_models);
                self.notice = crate::tools::write_generated(&path, report.as_bytes(), true)
                    .map_or_else(|error| error.to_string(), |()| "Troubleshooting report saved".into());
            }
        });
        ui.add_space(12.);
        let mut open = None;
        if !sync_events.is_empty() { ui.strong("Recent sync decisions"); }
        for entry in sync_events.iter().rev().take(40) {
            egui::Frame::new().fill(raised()).corner_radius(7).inner_margin(10).show(ui, |ui| {
                ui.label(Text::new(entry.decision.label()).strong());
                ui.horizontal_wrapped(|ui| {
                    ui.weak(crate::automation::local_time(entry.time));
                    for id in std::iter::once(entry.chat).chain(entry.peers.iter().copied().take(3)) {
                        if state.thread_data(id).is_some() && ui.small_button(format!("Open chat #{id}")).clicked() {
                            open = Some(id);
                        }
                    }
                });
            });
        }
        if !failures.is_empty() { ui.strong("Recent failures"); }
        for entry in failures.iter().rev().take(80) {
            egui::Frame::new().fill(raised()).corner_radius(7).inner_margin(10).show(ui, |ui| {
                ui.label(Text::new(format!("{} · {}", entry.operation, entry.reason.label())).strong());
                ui.horizontal_wrapped(|ui| {
                    if let Some(time) = chrono::DateTime::from_timestamp(entry.time, 0) {
                        ui.weak(time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
                    }
                    ui.weak(crate::providers::route(&entry.model).1);
                    if entry.browser_link_offered { ui.weak("Browser Link offered"); }
                    if self.view.state.thread_data(entry.chat).is_some() && ui.small_button("Open chat").clicked() {
                        open = Some(entry.chat);
                    }
                });
            });
        }
        if let Some(chat) = open {
            self.send(format!("/open {chat}"));
            self.page = Page::Chat;
        }
    }

    fn browser_settings_card(&mut self, ui: &mut egui::Ui, browser: crate::browser::LinkBrowser) {
        let mut live = self.view.browser_clients.iter().filter(|client|
            client.browser == browser && client.regular_profile()).peekable();
        let has_client = live.peek().is_some();
        let installed = has_client || browser.installed();
        let outdated = live.clone().any(|client| !client.up_to_date());
        let ready = live.any(|client| client.ready && client.up_to_date());
        let known = has_client || crate::browser_native::connected_before(browser);
        let prepared = crate::browser_native::setup_started(browser);
        let disabled = self.view.state.preferences.disabled_browsers.contains(&browser);
        let status = if !installed { "Browser is not installed" }
            else if disabled { "Access is off" }
            else if ready { "Browser Link connected" }
            else if outdated { "Browser Link update required" }
            else if has_client { "Browser Link needs attention" }
            else if known { "Open this browser to connect" }
            else if prepared { "Finish Browser Link setup" }
            else { "Browser Link is not installed" };
        integration_card(ui, Icon::Plug, ready && !disabled, browser.label(), Some(status), |ui| {
            if installed && known {
                self.browser_access_toggle(ui, browser);
            }
            if installed && !ready && !disabled {
                let (label, hint) = if outdated {
                    ("Update", "Update Browser Link")
                } else if prepared || known {
                    ("Repair", "Run Browser Link setup again")
                } else {
                    ("Install", "Install Browser Link")
                };
                if ui.add_enabled(self.browser_setup.install.is_none(), egui::Button::new(label))
                    .on_hover_text(hint).clicked()
                {
                    self.browser_setup.manage = Some(browser);
                    self.launch_browser_link(browser, outdated);
                }
            }
            if installed && known && ui.button("Manage").on_hover_text("Manage browser access").clicked() {
                self.browser_setup.manage = Some(browser);
            }
            if !installed {
                let url = match browser {
                    crate::browser::LinkBrowser::Edge => "https://www.microsoft.com/edge/download",
                    crate::browser::LinkBrowser::Chrome => "https://www.google.com/chrome/",
                };
                ui.hyperlink_to("Download", url);
            }
        });
    }

    fn browser_access_toggle(&mut self, ui: &mut egui::Ui, browser: crate::browser::LinkBrowser) {
        let mut enabled = !self.view.state.preferences.disabled_browsers.contains(&browser);
        let label = if enabled { "On" } else { "Off" };
        if crate::widgets::switch(ui, &mut enabled, browser.label())
            .on_hover_text(format!("{label} · Allow Spindle to use this browser in this workspace")).changed() {
            self.send(format!("/browser-control {} {}", browser.key(), if enabled { "on" } else { "off" }));
        }
    }

    fn browser_management(&mut self, ui: &mut egui::Ui, browser: crate::browser::LinkBrowser) {
        if super::panel_header(ui, browser.label(), "Back") {
            self.browser_setup.manage = None;
            return;
        }
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            ui.label("Allow Spindle access in this workspace");
            self.browser_access_toggle(ui, browser);
        });
        if self.view.browser_link_kind == Some(browser)
            && let Some((chat, connected)) = self.view.browser_pairing
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} chat #{chat}", if connected { "Connected to" } else { "Connecting to" }));
                if ui.button("Disconnect").clicked() { self.send("/browser-link stop"); }
            });
        }
        if self.browser_setup.browser == browser {
            self.browser_setup_details(ui);
        }
        let available = crate::browser_link::extension_version();
        let versions: std::collections::BTreeSet<_> = self.view.browser_clients.iter()
            .filter(|client| client.browser == browser && client.regular_profile())
            .map(|client| client.version.as_deref().unwrap_or("Unknown")).collect();
        let needs_update = self.view.browser_clients.iter().any(|client|
            client.browser == browser && client.regular_profile() && !client.up_to_date());
        if !versions.is_empty() {
            ui.label(format!("Installed · {}", versions.into_iter().collect::<Vec<_>>().join(", ")));
        }
        ui.weak(format!("Available with this build · {available}"));
        if ui.add_enabled(self.browser_setup.install.is_none(),
            egui::Button::new(if needs_update { "Update Browser Link" } else { "Set up again" })).clicked() {
            self.launch_browser_link(browser, needs_update);
        }
        ui.separator();
        self.browser_policy(ui);
        if let Some(blocker) = crate::engine::browser_access_blocker(&self.view.state) {
            ui.weak(blocker);
        }
        ui.add_space(12.);
        ui.strong("Saved model permissions");
        for grant in self.view.state.grants.iter().filter(|grant| grant.risk == crate::policy::Risk::Browser) {
            ui.horizontal_wrapped(|ui| {
                ui.label(grant.describe());
                if ui.small_button("Revoke").clicked() {
                    let _ = self.tx.send(format!("/revoke {}", grant.id));
                }
            });
        }
    }

    pub(super) fn browser_access_card(&mut self, ui: &mut egui::Ui) -> bool {
        use crate::location::WebRegionPrompt::{Ask, ChooseCountry, Locate};
        if let Some((id, stage)) = self.view.web_region_prompt {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                if stage == Locate {
                    if self.web_location_probe.as_ref().is_none_or(|probe| probe.id != id) {
                        let (sender, receiver) = std::sync::mpsc::channel();
                        crate::location::request(id, sender);
                        self.web_location_probe = Some(super::WebLocationProbe {
                            id, started: std::time::Instant::now(), result: Some(receiver),
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label("Waiting for your device’s location service…");
                    });
                    let use_manual = ui.button("Choose a country instead").clicked();
                    let probe = self.web_location_probe.as_mut().unwrap();
                    if let Some(receiver) = &probe.result {
                        let country = if use_manual || probe.started.elapsed().as_secs() >= 35 {
                            Some(None)
                        } else {
                            match receiver.try_recv() {
                                Ok(country) => Some(country),
                                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                            }
                        };
                        if let Some(country) = country {
                            probe.result = None;
                            self.send(format!("/web-region {id} located {}", country.unwrap_or_default()));
                        } else {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
                        }
                    }
                } else if stage == ChooseCountry {
                    ui.strong("Which country should Spindle use?");
                    ui.label("Use a country for this and future regional searches on this device, or continue without one.");
                    let mut draft = self.web_country_draft.take().unwrap_or_default();
                    let mut choice = None;
                    ui.horizontal_wrapped(|ui| {
                        self.android_ime.field(ui, ("web-region", id), &mut draft, Default::default(), |edit| {
                            edit.hint_text("US, CA, MX…").desired_width(90.).char_limit(2)
                        });
                        let country = crate::browser::country_code(&draft);
                        if ui.add_enabled(country.is_some(), egui::Button::new("Use this country")).clicked()
                            && let Some(country) = country {
                            choice = Some(format!("country {country}"));
                        }
                        if ui.button("Continue without").clicked() { choice = Some("skip".into()); }
                    });
                    if let Some(choice) = choice {
                        self.send(format!("/web-region {id} {choice}"));
                    } else if !draft.is_empty() {
                        self.web_country_draft = Some(draft);
                    }
                } else if stage == Ask {
                    ui.strong("Use device location for web results?");
                    ui.label("Spindle uses your device’s location service and shares only the country code with the selected model provider for regional searches and shopping.");
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Allow").clicked() { self.send(format!("/web-region {id} allow")); }
                        if ui.button("Don’t allow").clicked() { self.send(format!("/web-region {id} deny")); }
                    });
                }
            });
            return true;
        }
        self.web_location_probe = None;
        let chat = self.view.state.chat_id;
        let pairing = self.view.browser_pairing.filter(|(owner, _)| *owner == chat);
        let selected = pairing.and(self.view.browser_tab_origin.clone());
        let read = self.view.state.browser_reads.get(&chat).cloned();
        let requested = selected.is_some() && self.view.browser_site_request == selected;
        if read.is_none() && !requested {
            if let Some((id, address)) = self.view.browser_fallbacks.last().cloned()
                && let Ok(page) = crate::browser::public_page(&address) {
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    ui.strong(format!("Spindle couldn’t read {}", page.host_str().unwrap_or("this site")));
                    #[cfg(windows)]
                    if !self.view.state.preferences.block_web && ui.button("Show in Spindle’s browser").clicked() {
                        self.reader.browser.reveal_public(chat, address.clone());
                        self.reader.open = true;
                        self.reader.tab = super::side_tabs::Tab::Browser;
                    }
                    if let Some(reason) = crate::engine::browser_access_blocker(&self.view.state) {
                        ui.label(reason);
                    } else {
                        ui.label("Continue in your regular browser. Spindle will request access to that tab.");
                        let ready = self.view.reply_in(self.view.state.chat_id).is_none() && self.view.job.is_none() && !self.view.searches.contains_key(&self.view.state.chat_id);
                        if ui.add_enabled(ready, egui::Button::new("Use regular browser")).clicked() {
                            self.send(format!("/browser-link fallback {id}"));
                        }
                    }
                });
                return true;
            }
            if crate::engine::interrupted_browser_read(&self.view.state).is_none() { return false; }
            if ui.button("Continue browser request").clicked() { self.send("/browser-link retry"); }
            return true;
        }
        self.poll_browser_setup(ui);
        let destination = read.as_ref().and_then(|r| r.destination.as_ref());
        let policy = crate::browser_link::Policy::from_preferences(&self.view.state.preferences);
        let disabled = &self.view.state.preferences.disabled_browsers;
        let clients: Vec<_> = self.view.browser_clients.iter()
            .filter(|client| client.can_connect(destination) && !disabled.contains(&client.browser))
            .cloned().collect();
        let update_browsers: Vec<_> = crate::browser::LinkBrowser::ALL.into_iter()
            .filter(|browser| !disabled.contains(browser)
                && self.view.browser_clients.iter().any(|client| client.browser == *browser
                    && client.regular_profile() && !client.up_to_date()))
            .collect();
        let updating = self.browser_setup.updating
            && (self.browser_setup.install.is_some() || self.browser_setup.folder.is_some());
        let needs_setup = read.is_some() && clients.is_empty()
            && !self.view.browser_clients.iter().any(|c| c.ready && c.regular_profile()
                && c.up_to_date() && !disabled.contains(&c.browser))
            && !(selected.is_some() && destination.is_none());
        let site = if let Some(page) = destination {
            policy.rule_for(page).is_none().then(|| page.origin().ascii_serialization())
        } else {
            selected.filter(|_| requested || pairing == Some((chat, false)))
        };
        ui.add_space(8.);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            if read.is_some() && clients.is_empty() && (updating || !update_browsers.is_empty()) {
                ui.strong("Update Browser Link to continue");
                ui.label(format!("This request waits for Browser Link {} or later.",
                    crate::browser_link::extension_version()));
                self.browser_setup_details(ui);
                if self.browser_setup.install.is_none() {
                    ui.horizontal_wrapped(|ui| {
                        for browser in update_browsers {
                            if ui.button(format!("Update Browser Link for {}", browser.label())).clicked() {
                                self.launch_browser_link(browser, true);
                            }
                        }
                    });
                }
            } else if needs_setup {
                ui.strong("Connect your regular browser");
                ui.label("Set up Browser Link in the profile with your tabs and sign-ins. This chat will continue when the extension connects.");
                self.browser_setup_controls(ui);
            } else if let Some(site) = site {
                ui.strong("Allow access to this website?");
                ui.label(&site);
                if let Some(read) = &read {
                    if let Some(page) = destination { ui.label(format!("Page: {page}")); }
                    ui.label(format!("Let {} read this page once. “Allow all” makes every website eligible for future requests.", read.model));
                }
                ui.horizontal_wrapped(|ui| {
                    for (label, choice) in [("Allow this site", "site"), ("Allow all", "all"), ("Deny", "deny")] {
                        if ui.button(label).clicked() {
                            self.send(if let Some(read) = &read {
                                format!("/browser-site read-{choice} {chat} {} {site}", read.id)
                            } else { format!("/browser-site {choice} {chat} {site}") });
                        }
                    }
                });
                return;
            } else if let Some(read) = &read {
                if clients.is_empty() && destination.is_none() {
                    ui.strong("Which page should Spindle open?");
                    ui.label("Enter the website address, or switch to the page in your connected browser.");
                    if self.browser_setup.page_request != Some(read.id) {
                        self.browser_setup.page_address.clear();
                        self.browser_setup.page_request = Some(read.id);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.browser_setup.page_address).hint_text("https://…"));
                        if ui.add_enabled(crate::browser_link::page_url(&self.browser_setup.page_address).is_ok(), egui::Button::new("Continue")).clicked() {
                            self.send(format!("/browser-link page {} {}", read.id, self.browser_setup.page_address.trim()));
                        }
                    });
                } else if clients.len() > 1 && destination.is_none() {
                    ui.strong("Which browser has your page?");
                    ui.horizontal_wrapped(|ui| {
                        for (index, client) in clients.iter().enumerate() {
                            let mut label = client.browser.label().to_string();
                            if clients.iter().filter(|c| c.browser == client.browser).count() > 1 { label.push_str(&format!(" · {}", index + 1)); }
                            if ui.button(label).clicked() { self.send(format!("/browser-link connect {}", client.id)); }
                        }
                    });
                } else {
                    ui.horizontal(|ui| { ui.spinner(); ui.label("Connecting to your page…"); });
                }
            }
            if let Some(read) = &read && ui.button("Cancel").clicked() {
                self.send(format!("/browser-site read-deny {chat} {}", read.id));
            }
        });
        true
    }

    fn poll_browser_setup(&mut self, ui: &egui::Ui) {
        let setup = &mut self.browser_setup;
        if let Some(install) = &setup.install {
            match install.try_recv() {
                Ok(result) => {
                    setup.install = None;
                    match result {
                        Ok(folder) => {
                            ui.ctx().copy_text(folder.display().to_string());
                            if let Err(error) = setup.browser.open_install_guide(&folder) {
                                setup.status = format!("The extension is ready. Could not open the install guide. {error:#}");
                            }
                            setup.folder = Some(folder);
                        }
                        Err(error) => setup.status = format!("{error:#}"),
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(150)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    setup.install = None;
                    setup.status = "The extension installer stopped.".into();
                }
            }
        }
    }

    fn launch_browser_link(&mut self, browser: crate::browser::LinkBrowser, updating: bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(browser.prepare_existing_profile());
        });
        self.browser_setup.browser = browser;
        self.browser_setup.updating = updating;
        self.browser_setup.existing_clients = self.view.browser_clients.iter()
            .filter(|client| client.browser == browser && client.regular_profile())
            .map(|client| client.id.clone()).collect();
        self.browser_setup.folder = None;
        self.browser_setup.install = Some(rx);
        self.browser_setup.status.clear();
    }

    fn browser_setup_details(&mut self, ui: &mut egui::Ui) {
        let setup = &mut self.browser_setup;
        if setup.install.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Preparing Browser Link for {}…", setup.browser.label()));
            });
            return;
        }
        if let Some(folder) = &setup.folder {
            let connected = self.view.browser_clients.iter().any(|client|
                client.regular_profile() && client.browser == setup.browser
                    && !setup.existing_clients.contains(&client.id)
                    && client.up_to_date());
            if connected {
                ui.strong(format!("Browser Link connected · {}", setup.browser.label()));
            } else {
                ui.strong(format!("Ready to add to {}", setup.browser.label()));
                if setup.updating {
                    ui.label("In Manage extensions, remove the older Spindle Browser Link before loading this folder. Spindle will show the new version when it connects.");
                }
                if cfg!(windows) {
                    ui.label("Browser Link is unpacked in Downloads. In Manage extensions, turn on Developer mode, choose Load unpacked, and select the Browser Link folder.");
                } else {
                    ui.label("Follow the guide in your browser. Drag the prepared folder onto the Extensions page or choose Load unpacked and paste its path.");
                }
                ui.monospace(folder.display().to_string());
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Show extension folder").clicked() {
                        setup.status = reveal_folder(folder).err().map_or_else(String::new, |error| error.to_string());
                    }
                    if ui.button("Copy folder path").clicked() {
                        ui.ctx().copy_text(folder.display().to_string());
                    }
                    if ui.button("Reopen install guide").clicked() {
                        setup.status = setup.browser.open_install_guide(folder).err().map_or_else(String::new, |error| format!("{error:#}"));
                    }
                });
            }
        }
        if !setup.status.is_empty() {
            ui.label(&setup.status);
            if setup.folder.is_none() && let Some(url) = crate::browser_link::extension_download_url() {
                ui.hyperlink_to("Download Browser Link ZIP", url);
            }
        }
    }

    fn browser_setup_controls(&mut self, ui: &mut egui::Ui) {
        use crate::browser::LinkBrowser;
        self.browser_setup_details(ui);
        if self.browser_setup.install.is_some() { return; }
        let mut available = LinkBrowser::available().peekable();
        if available.peek().is_none() {
            ui.label("Browser Link needs Microsoft Edge or Google Chrome.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for browser in available {
                if self.view.state.preferences.disabled_browsers.contains(&browser) {
                    if ui.button(format!("Enable {}", browser.label())).clicked() {
                        self.send(format!("/browser-control {} on", browser.key()));
                    }
                    continue;
                }
                let linked = self.view.browser_clients.iter().any(|c| c.regular_profile() && c.browser == browser);
                let label = if linked {
                    format!("Set up another {} profile", browser.label())
                } else if self.browser_setup.folder.is_some() && self.browser_setup.browser == browser {
                    "Restart setup".to_owned()
                } else {
                    format!("Set up {}", browser.label())
                };
                if ui.button(label).clicked() {
                    self.launch_browser_link(browser, false);
                }
            }
        });
    }

    fn browser_policy(&mut self, ui: &mut egui::Ui) {
        use crate::browser_link::Mode;
        let policy = crate::browser_link::Policy::from_preferences(&self.view.state.preferences);
        ui.strong("Website access");
        ui.weak("Website rules apply to both Edge and Chrome in this workspace.");
        ui.horizontal_wrapped(|ui| {
            for mode in [Mode::AllowAll, Mode::Allowlist, Mode::Blocklist, Mode::BlockAll] {
                if ui.selectable_label(mode == policy.mode, mode.label()).clicked() {
                    self.send(format!("/browser-mode {}", serde_json::json!(mode)));
                }
            }
        });
        if matches!(policy.mode, Mode::Allowlist | Mode::Blocklist) {
            let adding = if policy.mode == Mode::Allowlist { "/browser-allow" } else { "/browser-block" };
            let removing = if policy.mode == Mode::Allowlist { "/browser-disallow" } else { "/browser-unblock" };
            ui.weak("Use an exact domain or a path. Subdomains require their own entries. Lists follow Settings sync.");
            ui.horizontal_wrapped(|ui| {
                let width = ui.available_width().clamp(100., 300.);
                self.android_ime.field(ui, "browser-rule", &mut self.browser_setup.url, Default::default(), |edit| {
                    edit.hint_text("https://example.com or https://example.com/docs").desired_width(width)
                });
                if ui.add_enabled(!self.browser_setup.url.trim().is_empty(), egui::Button::new("Add URL")).clicked() {
                    let value = std::mem::take(&mut self.browser_setup.url);
                    self.send(format!("{adding} {}", value.trim()));
                }
            });
            for rule in policy.rules {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&rule);
                    if ui.small_button("Remove").clicked() { self.send(format!("{removing} {rule}")); }
                });
            }
        }
        if self.view.browser_tab_origin.is_some() {
            self.browser_access_card(ui);
        }
    }

    fn plugin_settings(&mut self, ui: &mut egui::Ui) {
        let tools = crate::tool_catalog::installed_plugins();
        if let Some(tool) = tools.iter().find(|tool| Some(&tool.id) == self.plugin_detail.as_ref()) {
            if super::panel_header(ui, &tool.package, "Back") {
                self.plugin_detail = None;
                return;
            }
            ui.label(format!("{} · {}", tool.source, tool.version));
            ui.horizontal_wrapped(|ui| {
                ui.monospace(&tool.id);
                if ui.button("Copy").on_hover_text("Copy tool ID").clicked() {
                    ui.ctx().copy_text(tool.id.clone());
                }
            });
            ui.add_space(8.);
            ui.strong("Commands");
            for command in tool.commands.keys() {
                ui.monospace(command);
            }
            return;
        }
        self.plugin_detail = None;
        integration_card(
            ui,
            Icon::Tool,
            false,
            "Tool discovery",
            Some("Find tools to install"),
            |ui| {
                if ui.button("Find").on_hover_text("Find an external tool").clicked() {
                    self.compose("Find an external tool for ");
                }
            },
        );
        ui.add_space(12.);
        ui.strong("Installed tools");
        ui.add_space(4.);
        if tools.is_empty() {
            ui.weak("No external tools installed on this device.");
        }
        for tool in &tools {
            let status = format!("{} · {}", tool.source, tool.version);
            integration_card(ui, Icon::Plug, true, &tool.package, Some(&status), |ui| {
                if ui.button("View").on_hover_text("View plugin details").clicked() {
                    self.plugin_detail = Some(tool.id.clone());
                }
            });
            ui.add_space(8.);
        }
    }

    fn show_updates(&mut self, ui: &mut egui::Ui) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let has_drafts = !self.draft.is_empty()
                || self.drafts_by_thread.values().any(|draft| !draft.is_empty())
                || self.projects.composers.values().any(|draft| !draft.is_empty())
                || !self.paste_drafts.files.is_empty()
                || !self.image_drafts.is_empty()
                || self.images_by_thread.values().any(|images| !images.is_empty());
            let submitting = self.any_submission_pending();
            if self.updates.show(ui, has_drafts, submitting)
                && let Err(error) = self.shutdown.request_update_restart(&self.tx)
            {
                self.updates.status = format!("Could not restart. {error:#}");
            }
        }
        #[cfg(target_os = "android")]
        self.updates.show(ui, false, false);
        #[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
        ui.weak(format!("Spindle · {}", crate::version()));
    }

    fn connector_settings(&mut self, ui: &mut egui::Ui) {
        use crate::connectors::Service;
        let form = &mut self.connector_setup;
        form.poll();
        form.check_github(ui.ctx());
        if let Some(page) = form.selected {
            let title = match page {
                ConnectorPage::Service(service) => service.label(),
                ConnectorPage::Obsidian => "Obsidian",
            };
            if super::panel_header(ui, title, "Back") {
                form.select(None);
                return;
            }
            ui.add_space(8.);
            match page {
                ConnectorPage::Service(service) => self.connector_form(ui, service),
                ConnectorPage::Obsidian => {
                    ui.label("Connect a local vault to open and edit its Markdown notes in Notes.");
                    self.notebook.connector(ui, &mut self.android_ime);
                }
            }
            return;
        }
        for service in Service::ALL {
            let connected = service.connected();
            let blocker = service.sign_in_blocker();
            let pending = form.job.as_ref().is_some_and(|job| job.service == service);
            let checking_github = service == Service::GitHub && blocker.is_some();
            let github_status = if checking_github { form.github_error.as_ref().map(ToString::to_string) } else { None };
            let finished = form.status.as_ref().filter(|(target, _)| *target == service);
            let status = if pending {
                let job = form.job.as_ref().unwrap();
                if job.action == ConnectorAction::Disconnect { "Disconnecting…" }
                else if job.action == ConnectorAction::Restrict { "Saving permissions…" }
                else if job.cancel.load(std::sync::atomic::Ordering::Acquire) { "Cancelling…" }
                else if job.code.is_some() { "Enter the code below on GitHub to approve access." }
                else { "Waiting for browser authorization…" }
            } else if let Some((_, status)) = finished {
                status.as_str()
            } else if connected {
                "Connected"
            } else if checking_github {
                github_status.as_deref().unwrap_or("Checking GitHub sign-in…")
            } else {
                blocker.map_or_else(|| service.scope(), |reason| reason.title())
            }.to_owned();
            integration_card(ui, Icon::Plug, connected, service.label(), Some(&status), |ui| {
                if pending {
                    if let Some(job) = &form.job
                        && job.action == ConnectorAction::SignIn
                        && ui.button("Cancel").clicked() {
                        job.cancel.store(true, std::sync::atomic::Ordering::Release);
                    }
                } else if connected && ui.button("Manage").clicked() {
                    match service.permissions() {
                        Ok(saved) => { form.saved_permissions = saved; form.permissions = saved; form.select(Some(ConnectorPage::Service(service))); }
                        Err(error) => {
                            form.saved_permissions = Default::default();
                            form.permissions = form.saved_permissions;
                            form.status = Some((service, format!("Could not read saved permissions. {error}")));
                            form.select(Some(ConnectorPage::Service(service)));
                        }
                    }
                } else if !connected {
                    if (service == Service::GitHub && blocker == Some(crate::connectors::SignInBlocker::PublisherSetup))
                        || (service == Service::GitHub && form.github_error.as_ref()
                            .and_then(|error| error.downcast_ref::<crate::connectors::GitHubSetup>()) == Some(&crate::connectors::GitHubSetup::DeviceFlow)) {
                        form.registration_button(ui, service);
                    }
                    if service == Service::GitHub && form.job.is_none() && form.github_app_editor.is_none()
                        && ui.button("Use app").on_hover_text("Use your own private or public GitHub App").clicked() {
                        form.github_app_editor = Some(crate::connectors::local_github_app().unwrap_or_else(||
                            crate::connectors::GitHubRegistration { client_id: String::new(), slug: "spindle-connector".into() }));
                    }
                    if blocker.is_none() && ui.add_enabled(form.job.is_none(), egui::Button::new("Sign in")).clicked() {
                        if service == Service::GitHub { form.github_error = None; }
                        form.permissions = Default::default();
                        form.start(ui.ctx(), service, ConnectorAction::SignIn);
                    } else if blocker.is_none() && service != Service::GitHub
                        && ui.add_enabled(form.job.is_none(), egui::Button::new("Permissions")).clicked() {
                        form.permissions = Default::default();
                        form.select(Some(ConnectorPage::Service(service)));
                    } else if checking_github && form.github_error.is_some() && ui.button("Retry").clicked() {
                        form.github_error = None;
                        form.github_setup_was_unfocused = None;
                        form.status = None;
                        form.check_github(ui.ctx());
                    }
                }
            });
            if service == Service::GitHub && !connected && !pending && let Some(app) = &mut form.github_app_editor {
                ui.label("Use your GitHub App on this device");
                ui.weak("Copy the Client ID from the app’s General settings. Enable Device Flow and save changes on GitHub.");
                ui.hyperlink_to("Open my GitHub Apps", "https://github.com/settings/apps");
                ui.label("Client ID");
                self.android_ime.field(ui, "github-app-client-id", &mut app.client_id, Default::default(), |edit| edit);
                ui.label("App name from github.com/apps/");
                self.android_ime.field(ui, "github-app-slug", &mut app.slug, Default::default(), |edit| edit);
                let mut close = false;
                ui.horizontal_wrapped(|ui| {
                    let save = ui.button("Save").clicked();
                    let reset = crate::connectors::local_github_app().is_some() && ui.button("Use default").clicked();
                    if save || reset {
                        app.client_id = app.client_id.trim().to_owned();
                        app.slug = app.slug.trim().to_lowercase();
                        match crate::connectors::set_local_github_app(save.then(|| app.clone())) {
                            Ok(()) => { close = true; form.github_error = None; form.status = None; }
                            Err(error) => form.status = Some((service, error.to_string())),
                        }
                    }
                    close |= ui.button("Cancel").clicked();
                });
                if close { form.github_app_editor = None; }
            }
            if let Some(job) = form.job.as_ref().filter(|job| job.service == service)
                && let Some(code) = &job.code {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(code);
                    if ui.button("Copy code").clicked() { ui.ctx().copy_text(code.clone()); }
                    ui.hyperlink_to("Open GitHub", crate::connectors::DEVICE_URL);
                });
            }
            ui.add_space(8.);
        }
        let connected = crate::notebook::vault().is_some();
        let status = if connected { "Vault connected" } else { "Local Markdown vault" };
        integration_card(ui, Icon::Memory, connected, "Obsidian", Some(status), |ui| {
            if ui.button(if connected { "Manage" } else { "Connect" }).clicked() {
                form.select(Some(ConnectorPage::Obsidian));
            }
        });
        ui.add_space(12.);
        publisher_setup(ui);
    }

    fn connector_form(&mut self, ui: &mut egui::Ui, service: crate::connectors::Service) {
        let form = &mut self.connector_setup;
        let connected = service.connected();
        if let Some((target, message)) = &form.status
            && *target == service {
            ui.label(message);
        }
        ui.weak("Account permissions on this device");
        if service != crate::connectors::Service::GitHub {
            ui.checkbox(&mut form.permissions.read, if service.is_mail() { "Read inbox and messages" } else { "Read files" });
            if service.is_mail() {
                ui.checkbox(&mut form.permissions.drafts, "Create drafts");
                ui.checkbox(&mut form.permissions.send, "Send email");
                ui.checkbox(&mut form.permissions.organize, "Manage folders and organize messages");
            } else { ui.checkbox(&mut form.permissions.edit, "Create and update files"); }
        }
        let blocker = service.sign_in_blocker();
        if let Some(url) = service.installation_url().filter(|_| blocker.is_none()) {
            ui.hyperlink_to("Choose GitHub repositories", url.as_str());
        }
        ui.horizontal_wrapped(|ui| {
            if service == crate::connectors::Service::GitHub && blocker == Some(crate::connectors::SignInBlocker::PublisherSetup) {
                form.registration_button(ui, service);
            }
            if !connected {
                if ui.add_enabled(form.job.is_none() && blocker.is_none() && form.permissions.validate(service).is_ok(), egui::Button::new("Sign in")).clicked() {
                    form.select(None);
                    form.start(ui.ctx(), service, ConnectorAction::SignIn);
                }
                return;
            }
            if form.permissions != form.saved_permissions {
                let restrict = form.permissions.subset(form.saved_permissions);
                if ui.add_enabled(form.job.is_none() && (restrict || blocker.is_none()), egui::Button::new(if restrict {"Save"} else {"Authorize"})).clicked() {
                    form.select(None);
                    form.start(ui.ctx(), service, if restrict { ConnectorAction::Restrict } else { ConnectorAction::SignIn });
                }
            } else if blocker.is_none() && ui.add_enabled(form.job.is_none(), egui::Button::new("Reconnect"))
                .on_hover_text("Open the service's sign-in page").clicked()
            {
                form.select(None);
                form.start(ui.ctx(), service, ConnectorAction::SignIn);
            }
            if ui.add_enabled(form.job.is_none(), egui::Button::new("Disconnect")).clicked() {
                form.select(None);
                form.start(ui.ctx(), service, ConnectorAction::Disconnect);
            }
        });
    }

    fn local_server_settings(&mut self, ui: &mut egui::Ui) {
        use crate::local_servers::{Kind, Server};
        let mut connect: Option<Server> = None;
        let local = &mut self.local_servers;
        if let Some(search) = &local.search {
            match search.try_recv() {
                Ok(result) => {
                    local.search = None;
                    match result {
                        Ok(servers) => {
                            local.status = if servers.is_empty() {
                                "No servers answered on the standard ports. Use Add provider for a custom address or credentials.".into()
                            } else { String::new() };
                            local.results = servers;
                        }
                        Err(error) => local.status = error.to_string(),
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(150)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    local.search = None;
                    local.status = "Discovery ended before getting a result.".into();
                }
            }
        }
        egui::CollapsingHeader::new("Find local AI servers").id_salt("local-ai-servers").show(ui, |ui| {
            ui.weak("Check standard service ports on this computer or on a host you specify.");
            ui.horizontal_wrapped(|ui| {
                let width = ui.available_width().clamp(120., 240.);
                self.android_ime.field(ui, "local-server-host", &mut local.host, Default::default(), |field| {
                    field.hint_text("localhost or LAN hostname").desired_width(width)
                });
                if ui.add_enabled(local.search.is_none(), egui::Button::new("Find servers")).clicked() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let host = local.host.clone();
                    std::thread::spawn(move || {
                        let result = tokio::runtime::Builder::new_current_thread().enable_all().build()
                            .map_err(anyhow::Error::from)
                            .and_then(|runtime| runtime.block_on(crate::local_servers::discover(&host)));
                        let _ = tx.send(result);
                    });
                    local.search = Some(rx);
                    local.status = "Looking for local servers…".into();
                    local.results.clear();
                }
            });
            if !local.status.is_empty() {
                ui.weak(&local.status);
            }
            let prefs = &self.view.state.preferences;
            for server in &local.results {
                let active = match server.kind {
                    Kind::Ollama => (prefs.ollama_on && crate::ollama::endpoint().trim_end_matches('/') == server.url)
                        || self.view.state.providers.iter().any(|p| p.protocol == Protocol::Ollama && p.base == server.url),
                    Kind::Compatible | Kind::PolyStrata => self.view.state.providers.iter().any(|p| p.base.trim_end_matches('/') == server.url),
                    Kind::ComfyUi => prefs.comfyui == server.url && prefs.image_backend == crate::comfy::Backend::ComfyUi,
                    Kind::StableDiffusion => prefs.sd_webui == server.url && prefs.image_backend == crate::comfy::Backend::StableDiffusion,
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(Text::new(server.name).strong());
                    ui.weak(format!("{} · {}", server.url, server.catalog_label()));
                    if active {
                        ui.weak("Connected");
                    } else if ui.add_enabled(!self.view.connecting, egui::Button::new(match server.kind {
                        Kind::ComfyUi | Kind::StableDiffusion => "Use for images",
                        _ => "Connect",
                    })).clicked() {
                        connect = Some(server.clone());
                    }
                });
                if !active && matches!(server.kind, Kind::Ollama | Kind::Compatible | Kind::PolyStrata)
                    && crate::providers::uses_remote_http(&server.url)
                {
                    warn_unencrypted_http(ui);
                }
            }
        });
        if let Some(server) = connect {
            match server.kind {
                Kind::PolyStrata if server.models.is_none() => {
                    self.connection = Connection { base: server.url, protocol: Protocol::PolyStrata, ..Default::default() };
                    self.provider_setup = ProviderSetup::Configure(server.name);
                    self.settings_feedback.clear();
                }
                Kind::Ollama | Kind::Compatible | Kind::PolyStrata => {
                    let protocol = match server.kind {
                        Kind::PolyStrata => Protocol::PolyStrata,
                        Kind::Ollama => Protocol::Ollama,
                        _ => Protocol::ChatCompletions,
                    };
                    let form = Connection { name: server.name.into(), base: server.url, protocol, ..Default::default() };
                    self.send(format!("/connect {}", serde_json::json!(form)));
                }
                Kind::ComfyUi | Kind::StableDiffusion => {
                    let command = if server.kind == Kind::ComfyUi { "server" } else { "sd-webui" };
                    self.send(format!("/image {command} {}", server.url));
                    self.images = Default::default();
                }
            }
        }
    }

    fn provider_row(&mut self, ui: &mut egui::Ui, id: &str, name: &str, base: &str, count: usize) {
        egui::Frame::new()
            .fill(panel())
            .stroke(egui::Stroke::new(1.0_f32, line()))
            .corner_radius(11)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    symbol(ui, Icon::Chip, accent());
                    ui.label(Text::new(name).size(17.).strong());
                    ui.weak(format!("{count} models"));
                });
                ui.add(egui::Label::new(Text::new(base).monospace().size(12.).color(muted())).wrap());
                if crate::providers::uses_remote_http(base) {
                    warn_unencrypted_http(ui);
                }
                ui.horizontal_wrapped(|ui| {
                        if id != "ollama-cloud" && ui.small_button("Remove").clicked() {
                            self.remove_provider = Some(id.into());
                        }
                        if ui
                            .add_enabled(!self.view.connecting, egui::Button::new("Refresh"))
                            .clicked()
                        {
                            self.send(format!(
                                "/refresh {}",
                                if id == "ollama-cloud" { "ollama" } else { id }
                            ));
                        }
                });
                if self.remove_provider.as_deref() == Some(id) {
                    let busy_chat = if id == "ollama" { None } else { self.view.state.provider_work_chat(id) };
                    if let Some(chat) = busy_chat {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("Finish or stop work in chat #{chat} to remove this connection."));
                            if ui.small_button("Open chat").clicked() {
                                self.send(format!("/open {chat}"));
                                self.page = Page::Chat;
                            }
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        if busy_chat.is_none() {
                            ui.label("Remove this connection from this device?");
                        }
                        if ui.add_enabled(busy_chat.is_none(), egui::Button::new("Remove connection")).clicked() {
                            if id == "ollama" {
                                let address = self.view.state.preferences.ollama.clone();
                                self.set_ollama(false, address);
                            } else {
                                self.send(format!("/disconnect {id}"));
                            }
                            self.remove_provider = None;
                        }
                        if ui.button("Keep").clicked() {
                            self.remove_provider = None;
                        }
                    });
                }
            });
    }

    /// Add or remove Ollama as a provider, at this address.
    fn set_ollama(&mut self, on: bool, address: String) {
        let mut prefs = self.view.state.preferences.clone();
        prefs.ollama_on = on;
        prefs.ollama = address;
        self.send(format!(
            "/preferences {}",
            serde_json::to_string(&prefs).unwrap()
        ));
        self.send("/refresh ollama");
        self.ollama_address = None;
    }

    fn add_provider_panel(&mut self, ui: &mut egui::Ui) {
        let step = self.provider_setup;
        let title = if let ProviderSetup::Configure(name) = step {
            name
        } else {
            "Add provider"
        };
        if super::panel_header(ui, title, "Back") {
            self.provider_setup = if matches!(step, ProviderSetup::Configure(_)) {
                ProviderSetup::Choose
            } else {
                ProviderSetup::Connections
            };
            self.connection = Connection::default();
            #[cfg(not(target_os = "android"))]
            { self.keepass = Default::default(); }
            self.settings_feedback.clear();
            return;
        }
        if let ProviderSetup::Configure(name) = step {
            self.provider_form(ui, name);
        } else {
            let size = egui::vec2(ui.available_width(), 42.);
            for &(name, base, protocol) in TEMPLATES {
                let selected = ui.allocate_ui_with_layout(
                    size,
                    egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Min),
                    |ui| ui.add(egui::Button::new(Text::new(name).size(15.)).wrap().min_size(size)),
                ).inner.clicked();
                if selected {
                    self.connection = Connection {
                        name: String::new(),
                        base: base.into(),
                        protocol,
                        key: String::new(),
                    };
                    self.provider_setup = ProviderSetup::Configure(name);
                }
            }
        }
    }

    fn provider_form(&mut self, ui: &mut egui::Ui, name: &str) {
        let width = ui.available_width();
        ui.label("Display name (optional)");
        let suggested = self.view.state.available_provider_name(name);
        self.android_ime.field(
            ui, "provider-name", &mut self.connection.name, Default::default(),
            |field| field.desired_width(width).hint_text(suggested),
        );
        let action = match self.connection.protocol {
            Protocol::Ollama => {
            ui.label("Address of the computer running Ollama");
            self.android_ime.field(
                ui,
                "ollama-provider-base",
                &mut self.connection.base,
                Default::default(),
                |field| {
                    field
                        .desired_width(width)
                        .hint_text("http://localhost:11434")
                },
            );
            if cfg!(target_os = "android") {
                ui.weak("Enter the network address of the Ollama server.");
            } else {
                ui.weak("Leave it empty for this computer.");
            }
            ui.label("API key (optional)");
            self.android_ime.field(ui, "ollama-provider-key", &mut self.connection.key,
                super::android_ime::Field { password: true, ..Default::default() },
                |field| field.desired_width(width).hint_text("Leave blank for local access"));
                "Test & connect"
            }
            Protocol::ChatGpt => {
                ui.label("Use your ChatGPT plan for eligible models. Your browser opens for account selection and consent.");
                "Continue with ChatGPT"
            }
            Protocol::ClaudeConsole => {
                ui.label("Sign in to a Claude Console workspace through the official Anthropic CLI. Usage is billed to that API workspace.");
                ui.hyperlink_to(
                    "Get the Anthropic CLI",
                    "https://github.com/anthropics/anthropic-cli/releases/latest",
                );
                ui.label("Anthropic CLI executable");
                self.android_ime.field(
                    ui,
                    "provider-ant",
                    &mut self.connection.base,
                    Default::default(),
                    |field| {
                        field.desired_width(width).hint_text(if cfg!(windows) {
                            "Full path to ant.exe"
                        } else {
                            "Full path to ant"
                        })
                    },
                );
                #[cfg(windows)]
                if ui.small_button("Browse…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Windows executable", &["exe"])
                        .pick_file()
                {
                    self.connection.base = crate::projects::display_path(&path);
                }
                "Continue with Claude Console"
            }
            protocol => {
                if protocol == Protocol::PolyStrata {
                    ui.weak("Start PolyStrata on the host computer. For another device, replace 127.0.0.1 with the host’s address.");
                }
                ui.label("API base URL");
                self.android_ime.field(
                    ui,
                    "provider-api-base",
                    &mut self.connection.base,
                    Default::default(),
                    |field| {
                        field
                            .desired_width(width)
                            .hint_text("https://server.example/v1")
                    },
                );
                #[cfg(not(target_os = "android"))]
                let from_database = self.keepass.fields(ui, &mut self.connection);
                #[cfg(target_os = "android")]
                let from_database = false;
                if !from_database {
                    ui.label("API key");
                    self.android_ime.field(
                        ui,
                        "provider-api-key",
                        &mut self.connection.key,
                        super::android_ime::Field {
                            password: true,
                            ..Default::default()
                        },
                        |field| {
                            field
                                .desired_width(width)
                                .hint_text("Optional for local servers")
                        },
                    );
                }
                if protocol == Protocol::Messages {
                    ui.hyperlink_to(
                        "Manage Claude Console API keys",
                        "https://platform.claude.com/settings/keys",
                    );
                }
                "Test & connect"
            }
        };
        if self.connection.uses_remote_http() {
            warn_unencrypted_http(ui);
        }
        if !self.settings_feedback.is_empty() {
            ui.label(Text::new(&self.settings_feedback).color(accent()));
        }
        let enabled = !self.view.connecting
            && (!self.connection.base.trim().is_empty()
                || (self.connection.protocol == Protocol::Ollama && !cfg!(target_os = "android")));
        #[cfg(not(target_os = "android"))]
        let enabled = enabled && !self.keepass.busy();
        if ui
            .add_enabled(
                enabled,
                egui::Button::new(if self.view.connecting {
                    "Connecting…"
                } else {
                    action
                }),
            )
            .clicked()
        {
            self.settings_feedback.clear();
            let mut connection = self.connection.clone();
            if connection.name.trim().is_empty() { connection.name = name.into(); }
            #[cfg(not(target_os = "android"))]
            if self.keepass.enabled {
                self.keepass.connect(connection);
                return;
            }
            connection.key = connection.key.trim().to_owned();
            self.send(format!(
                "/connect {}",
                serde_json::to_string(&connection).unwrap()
            ));
        }
    }
}

pub(super) fn compaction_controls(
    ui: &mut egui::Ui,
    policy: &mut crate::compaction::Policy,
) -> bool {
    let before = *policy;
    ui.horizontal_wrapped(|ui| {
        for (value, label, hover) in [
            (25, "Aggressive", "Summarize early to keep token use and cost down"),
            (50, "Normal", "A balance of cost and remembered detail"),
            (75, "Generous", "Keep more of the conversation word for word"),
        ] {
            if ui
                .selectable_label(!policy.dynamic && policy.percent == value, label)
                .on_hover_text(hover)
                .clicked()
            {
                policy.percent = value;
                policy.dynamic = false;
            }
        }
        if ui
            .selectable_label(policy.dynamic, "Dynamic")
            .on_hover_text("Generous while a model has plenty of allowance, more aggressive as it nears a usage limit set in Automations → Usage limits")
            .clicked()
        {
            policy.dynamic = true;
        }
    });
    if !policy.dynamic {
        egui::CollapsingHeader::new(Text::new("Fine-tune").color(muted()).size(13.))
            .id_salt(ui.next_auto_id())
            .default_open(false)
            .show(ui, |ui| {
                ui.add(
                    egui::Slider::new(&mut policy.percent, 1..=100)
                        .suffix("%")
                        .text("Compact when context reaches"),
                );
                let mut capped = policy.token_cap.is_some();
                if ui
                    .checkbox(&mut capped, "Also set a token ceiling")
                    .changed()
                {
                    policy.token_cap = capped.then_some(8192);
                }
                if let Some(cap) = &mut policy.token_cap {
                    ui.add(
                        egui::DragValue::new(cap)
                            .range(1..=u32::MAX)
                            .speed(64)
                            .suffix(" tokens"),
                    );
                }
            });
    }
    *policy != before
}

impl Desktop {
    /// Settings → Models: choose which connected models appear in the picker. Advanced
    /// per-model settings live behind each row's "Advanced…" button.
    fn models_settings(&mut self, ui: &mut egui::Ui) {
        let total = self.view.models.len();
        let hidden = self
            .view
            .models
            .iter()
            .filter(|m| self.view.state.hidden_models.contains(*m))
            .count();
        egui::Frame::new()
            .fill(panel())
            .inner_margin(16)
            .corner_radius(10)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(Text::new("Models").strong().size(18.));
                    ui.weak(format!("{} shown · {hidden} hidden", total - hidden));
                });
                ui.weak("Hidden models leave the model picker. They stay connected, and work already using them continues.");
                ui.add_space(6.);
                let mut providers: Vec<String> = self
                    .view
                    .models
                    .iter()
                    .map(|m| route(m).0.to_owned())
                    .collect();
                providers.sort_by_cached_key(|p| (self.provider_name(p).to_lowercase(), p.clone()));
                providers.dedup();
                let width = ui.available_width().min(340.);
                ui.add(egui::TextEdit::singleline(&mut self.model_query)
                    .id_salt("settings-field-6")
                    .hint_text("Search models")
                    .desired_width(width));
                let label = self.model_provider.as_deref()
                    .map_or("All providers", |p| self.provider_name(p));
                let mut choice = self.model_provider.clone();
                crate::widgets::InlineChoice::from_label("Provider")
                    .width(width)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut choice, None, "All providers");
                        for p in &providers {
                            ui.selectable_value(&mut choice, Some(p.clone()), self.provider_name(p));
                        }
                    });
                self.model_provider = choice;
                let query = self.model_query.to_lowercase();
                let shown: Vec<String> = self
                    .view
                    .models
                    .iter()
                    .filter(|m| {
                        let (p, name) = route(m);
                        self.model_provider.as_deref().is_none_or(|f| f == p)
                            && (query.is_empty() || name.to_lowercase().contains(&query))
                    })
                    .cloned()
                    .collect();
                let mut change: Option<(bool, Vec<String>)> = None;
                let mut trust_open: Option<(String, String)> = None;
                ui.horizontal(|ui| {
                    ui.weak(format!("{} listed", shown.len()));
                    if ui.small_button("Show all listed").clicked() {
                        change = Some((true, shown.clone()));
                    }
                    if ui.small_button("Hide all listed").clicked() {
                        change = Some((false, shown.clone()));
                    }
                });
                ui.separator();
                let row_height = 30.;
                egui::ScrollArea::vertical()
                    .id_salt("models-list")
                    .max_height(520.)
                    .auto_shrink([false, true])
                    .show_rows(ui, row_height, shown.len(), |ui, range| {
                        for m in &shown[range] {
                            let (p, name) = route(m);
                            ui.push_id(m, |ui| ui.horizontal(|ui| {
                                let width = ui.available_width();
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("Advanced").on_hover_text("Model settings").clicked() {
                                        self.tuning_editor = Some(ModelEditor::new(&self.view.state, m));
                                    }
                                    let current = crate::trust::model_level(&self.view.state, m);
                                    let level = crate::trust::find(&self.view.state.preferences.trust_levels, &current);
                                    if ui.small_button("Trust").on_hover_text(format!("Trust level: {}", level.name)).clicked() {
                                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("model-trust-picker"), m.clone()));
                                    }
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        let mut visible = !self.view.state.hidden_models.contains(m);
                                        if ui.checkbox(&mut visible, "").on_hover_text("Show in the model picker").changed() {
                                            change = Some((visible, vec![m.clone()]));
                                        }
                                        let label = format!("{name} · {}", self.provider_name(p));
                                        let color = if *m == self.view.state.model { accent() } else if visible { ink() } else { muted() };
                                        if width > 520. { self.capability_icons(ui, m, 14., true); }
                                        let custom = self.view.state.tuning.get(m).is_some_and(|t|
                                            crate::state::Tuning { trust_level: None, ..t.clone() } != crate::state::Tuning::default());
                                        let blocked = self.view.state.actions.iter().filter(|a| a.model == *m && a.decision.starts_with("Blocked")).count();
                                        ui.add(egui::Label::new(Text::new(&label).color(color)).truncate())
                                            .on_hover_text(format!("{label}\nTrust: {} · {blocked} blocked attempts{}", level.name, if custom { " · Custom settings" } else { "" }));
                                    });
                                });
                            }));
                        }
                    });
                let picker = egui::Id::new("model-trust-picker");
                if let Some(model) = ui.ctx().data(|d| d.get_temp::<String>(picker)) {
                    let current = crate::trust::model_level(&self.view.state, &model);
                    let mut open = true;
                    egui::Window::new("Model trust").id(picker.with("window")).open(&mut open)
                        .collapsible(false).resizable(false).default_width(340.)
                        .show(ui.ctx(), |ui| {
                            ui.strong(route(&model).1);
                            egui::ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                                for level in crate::trust::all(&self.view.state.preferences.trust_levels) {
                                    if ui.radio(level.id == current, &level.name).clicked() {
                                        trust_open = Some((model.clone(), level.id.clone()));
                                    }
                                    ui.add(egui::Label::new(Text::new(level.describe()).small().color(muted())).wrap());
                                    ui.add_space(4.);
                                }
                            });
                        });
                    if !open || trust_open.is_some() { ui.ctx().data_mut(|d| d.remove::<String>(picker)); }
                }
                if let Some((model, level)) = trust_open {
                    let _ = self.tx.send(format!("/trust model {model} {level}"));
                }
                if let Some(change) = change {
                    let _ = self.tx.send(format!(
                        "/models-visible {}",
                        serde_json::to_string(&change).expect("Serializable model list")
                    ));
                }
            });
    }

    /// The advanced settings window for one model, opened only from Settings → Models.
    pub(super) fn tuning_panel(&mut self, ui: &mut egui::Ui) {
        let Some(ModelEditor { model, tuning, pending_enhancements }) = &mut self.tuning_editor else {
            return;
        };
        let (provider, name) = route(model);
        let local_ollama = provider == "ollama" || self.view.state.providers.iter()
            .any(|p| p.id == provider && p.protocol == Protocol::Ollama);
        let mut open = true;
        let (mut save, mut reset, mut cancel) = (false, false, false);
        super::detail_panel(
            ui,
            &format!("Advanced settings · {name}"),
            "Back",
            &mut open,
            |ui| {
                egui::Frame::new()
                    .fill(Color::from_rgb(60, 48, 30))
                    .corner_radius(8)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.label(Text::new("Advanced").strong().color(Color::WHITE));
                        ui.label("These change how this model behaves in every chat. The defaults suit most models. A wrong value can make replies fail, ramble or get cut off. Reset to defaults any time.");
                    });
                ui.add_space(8.);
                ui.label(Text::new("Context compaction").strong());
                ui.weak("How early older messages are summarized for this model. Compact sooner on costly models to keep token use down.");
                let mut own = tuning.compaction.is_some();
                if ui
                    .checkbox(
                        &mut own,
                        "Use a setting for this model instead of the workspace default",
                    )
                    .changed()
                {
                    tuning.compaction = own.then(|| crate::compaction::Policy {
                        percent: 25,
                        ..Default::default()
                    });
                }
                if let Some(p) = &mut tuning.compaction {
                    compaction_controls(ui, p);
                }
                ui.add_space(8.);
                ui.label(Text::new("Thinking").strong());
                ui.weak(
                    "For reasoning models. Others ignore it, and a few may reject the request.",
                );
                ThinkingScale::new(self.view.think_levels.get(model)).show(ui, tuning);
                ui.add_space(8.);
                let current = self.view.state.preferences.enhancement_workflows;
                let mut enabled = pending_enhancements.unwrap_or(current);
                if enhancement_switch(ui, &mut enabled) {
                    *pending_enhancements = (current != enabled).then_some(enabled);
                }
                enhancement_help(ui, enabled, &self.view.state);
                ui.add_space(8.);
                ui.label(Text::new("Trust level").strong());
                let custom = &self.view.state.preferences.trust_levels;
                let current = tuning.trust_level.clone().unwrap_or_else(|| crate::trust::UNTRUSTED.into());
                crate::widgets::InlineChoice::from_id_salt("model-trust")
                    .selected_text(crate::trust::find(custom, &current).name)
                    .show_ui(ui, |ui| {
                        for level in crate::trust::all(custom) {
                            if ui.selectable_label(level.id == current, &level.name).on_hover_text(level.describe()).clicked() {
                                tuning.trust_level = (level.id != crate::trust::UNTRUSTED).then_some(level.id);
                            }
                        }
                    });
                ui.weak(crate::trust::find(custom, &current).describe());
                ui.add_space(8.);
                let mut priced = tuning.price_in.is_some();
                if ui
                    .checkbox(&mut priced, Text::new("Price for the API budget").strong())
                    .on_hover_text("Used when the provider doesn't publish prices")
                    .changed()
                {
                    tuning.price_in = priced.then_some(1.);
                    tuning.price_out = priced.then_some(4.);
                }
                if let (Some(i), Some(o)) = (&mut tuning.price_in, &mut tuning.price_out) {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(i)
                                .range(0.0..=1000.)
                                .speed(0.05)
                                .prefix("$")
                                .suffix(" in"),
                        );
                        ui.add(
                            egui::DragValue::new(o)
                                .range(0.0..=1000.)
                                .speed(0.05)
                                .prefix("$")
                                .suffix(" out"),
                        );
                        ui.weak("per million tokens");
                    });
                }
                ui.add_space(8.);
                let mut custom_temperature = tuning.temperature.is_some();
                if ui
                    .checkbox(&mut custom_temperature, Text::new("Temperature").strong())
                    .changed()
                {
                    tuning.temperature = custom_temperature.then_some(0.7);
                }
                if let Some(t) = &mut tuning.temperature {
                    ui.add(egui::Slider::new(t, 0.0..=2.0).step_by(0.05));
                    ui.weak("Lower is more focused and repeatable; higher is more varied.");
                }
                ui.add_space(8.);
                {
                    let mut custom_context = tuning.context.is_some();
                    if ui
                        .checkbox(&mut custom_context, Text::new("Context window").strong())
                        .changed()
                    {
                        tuning.context = custom_context.then(|| {
                            let known = if model == &self.view.state.model { self.view.context } else { None };
                            let default = known.or_else(|| self.view.state.providers.iter()
                                .find(|p| p.id == provider).and_then(|p| p.catalog_window(name)))
                                .unwrap_or(crate::ollama::Ollama::DEFAULT_CONTEXT);
                            default.clamp(*crate::state::Tuning::CONTEXT_RANGE.start(), *crate::state::Tuning::CONTEXT_RANGE.end())
                        });
                    }
                    if let Some(c) = &mut tuning.context {
                        ui.add(
                            egui::DragValue::new(c)
                                .range(crate::state::Tuning::CONTEXT_RANGE)
                                .speed(512)
                                .suffix(" tokens"),
                        );
                        ui.weak(if local_ollama {
                            "Spindle sizes prompts and source-file guidance using this window. Locally run Ollama models receive it as their requested window."
                        } else {
                            "Spindle uses this window to size prompts and source-file guidance. A lower provider limit still applies. Change the server’s own context in its settings."
                        });
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    save = ui.button("Save").clicked();
                    reset = ui.button("Reset to defaults").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            },
        );
        if reset {
            *tuning = Default::default();
        }
        if save || reset {
            // Model reset must not change the workspace-wide switch. Validate
            // and save both together when the user explicitly selects Save.
            let workflows = if save { *pending_enhancements } else { None };
            let _ = self.tx.send(format!(
                "/model-tuning {}",
                serde_json::to_string(&(model, tuning, workflows)).expect("Serializable tuning")
            ));
        }
        if !open || save || cancel {
            self.tuning_editor = None;
        }
    }
}

pub(super) struct ModelEditor {
    model: String,
    tuning: crate::state::Tuning,
    // Draft only. Enhancements belong to this workspace, never to model tuning.
    pending_enhancements: Option<bool>,
}

impl ModelEditor {
    pub(super) fn new(state: &crate::state::State, model: &str) -> Self {
        Self {
            model: model.to_owned(),
            tuning: state.tuning.get(model).cloned().unwrap_or_default(),
            pending_enhancements: None,
        }
    }
}

impl Desktop {
    pub(super) fn response_settings(&mut self, ui: &mut egui::Ui, anchor: Option<&egui::Response>) {
        let model = self.view.state.model.clone();
        let reported = self.view.think_levels.get(&model);
        let scale = (self.view.reasoning.contains(&model)
            || reported.is_some_and(|info| info.supported()))
            .then(|| ThinkingScale::new(reported));
        let mut tuning = self.view.state.tuning.get(&model).cloned().unwrap_or_default();
        let mut enhanced = self.view.state.preferences.enhancement_workflows;
        let (current, set, icon) = if let Some(scale) = &scale {
            let index = scale.selected(&tuning);
            (scale.options[index].label.as_str(), index != 0 || enhanced, Icon::Brain)
        } else {
            (if enhanced { "Enhanced" } else { "Enhance" }, enhanced, Icon::Settings)
        };
        let color = if set { accent() } else { muted() };
        let status = if enhanced { "On" } else { "Off" };
        let title = if scale.is_some() {
            format!("Thinking · {current}\nEnhancements · {status}")
        } else {
            format!("Enhancements · {status}")
        };
        let button = anchor.cloned().unwrap_or_else(|| {
            let button = ui.scope(|ui| {
                ui.set_max_width(156.);
                let label = if scale.is_some() && enhanced {
                    format!("      {current} · Enhanced")
                } else {
                    format!("      {current}")
                };
                ui.add(egui::Button::new(Text::new(label).size(13.).color(color)).truncate())
            }).inner;
            draw(
                ui,
                icon,
                egui::Rect::from_center_size(
                    button.rect.left_center() + egui::vec2(17., 0.),
                    egui::vec2(17., 17.),
                ),
                color,
            );
            button.widget_info(|| egui::WidgetInfo::labeled(
                egui::WidgetType::Button, ui.is_enabled(), format!("Response settings · {title}"),
            ));
            button.on_hover_text(title)
        });
        ComposerMenu::ResponseSettings.open_if_requested(ui, &button, &mut self.requested_composer_menu);
        ComposerMenu::ResponseSettings.show(ui, &button, 304., |ui, height| {
            let previous = enhanced;
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                // Keep the switch reachable with the on-screen keyboard open.
                let short = height < 150.;
                if short { enhancement_switch(ui, &mut enhanced); }
                if let Some(scale) = &scale {
                    ui.label(Text::new("Thinking level").strong());
                    if scale.show(ui, &mut tuning) {
                        self.view.state.tuning.insert(model.clone(), tuning.clone());
                        self.send(format!("/model-tuning {}", serde_json::json!([model, tuning])));
                    }
                }
                if !short { enhancement_switch(ui, &mut enhanced); }
                enhancement_help(ui, enhanced, &self.view.state);
            });
            if enhanced != previous {
                self.view.state.preferences.enhancement_workflows = enhanced;
                self.send(format!("/enhancement-workflows {enhanced}"));
            }
        });
    }
}

fn enhancement_switch(ui: &mut egui::Ui, enabled: &mut bool) -> bool {
    crate::widgets::switch_row(ui, enabled, "Enhancements").changed()
}

fn enhancement_help(ui: &mut egui::Ui, enabled: bool, state: &crate::state::State) {
    ui.weak("All models in this workspace on this device. Spindle can prepare a brief and split independent tasks among helpers. Extra calls use tokens.");
    if enabled {
        match state.preferences.run_limits.calls {
            1 => { ui.label("The one-call limit allows in-prompt guidance only. Change Run limits in Preferences to allow a separate brief."); }
            2 | 3 => { ui.label("A brief, two helpers and a final answer need at least four model calls. Check Run limits in Preferences."); }
            _ => {}
        }
    }
}

struct ThinkingOption {
    label: String,
    level: crate::state::Thinking,
    value: Option<String>,
}

struct ThinkingScale {
    options: Vec<ThinkingOption>,
}

impl ThinkingScale {
    fn new(reported: Option<&crate::ollama::ThinkInfo>) -> Self {
        use crate::{ollama::ThinkInfo, state::Thinking};
        let reported = reported.filter(|info| info.supported());
        let auto = reported.and_then(|info| info.default.as_deref())
            .map_or_else(|| "Auto".into(), |value| format!("Auto · {}", ThinkInfo::label(value)));
        let mut steps = vec![ThinkingOption { label: auto, level: Thinking::Default, value: None }];
        if let Some(info) = reported {
            steps.extend(info.values.iter().map(|value| ThinkingOption {
                label: ThinkInfo::label(value), level: Thinking::Default, value: Some(value.clone()),
            }));
        } else {
            steps.extend(Thinking::ALL[1..].iter().map(|&level| ThinkingOption {
                label: level.label().into(), level, value: None,
            }));
        }
        Self { options: steps }
    }

    fn selected(&self, tuning: &crate::state::Tuning) -> usize {
        use crate::state::Thinking;
        self.options.iter().position(|step| {
            match (&step.value, &tuning.think_value) {
                (Some(value), Some(saved)) => value == saved,
                (Some(value), None) => tuning.thinking.effort() == Some(value.as_str())
                    || (matches!(value.as_str(), "none" | "false") && tuning.thinking == Thinking::Off),
                (None, None) => step.level == tuning.thinking,
                (None, Some(_)) => false,
            }
        }).unwrap_or_default()
    }

    fn show(&self, ui: &mut egui::Ui, tuning: &mut crate::state::Tuning) -> bool {
        let selected = self.selected(tuning);
        let mut index = selected;
        let slider = ui.scope(|ui| {
            ui.spacing_mut().slider_width = ui.available_width().clamp(1., 280.);
            ui.add(egui::Slider::new(&mut index, 0..=self.options.len() - 1)
                .show_value(false)
                .handle_shape(egui::style::HandleShape::Circle)
                .trailing_fill(true))
        }).inner;
        // egui positions a round handle one radius in from each end of its response.
        let stops = slider.rect.x_range().shrink(slider.rect.height() / 2.5);
        let y = slider.rect.bottom();
        for level in 0..self.options.len() {
            let x = egui::lerp(stops, level as f32 / (self.options.len() - 1).max(1) as f32);
            ui.painter().vline(x, y - 3.0..=y, (1.0, ui.visuals().text_color()));
        }
        let option = &self.options[index];
        slider.widget_info(|| egui::WidgetInfo::slider(
            ui.is_enabled(), index as f64, format!("Thinking level · {}", option.label),
        ));
        slider.on_hover_text("Adjust this model's thinking level in every chat");
        ui.label(Text::new(&option.label).strong());
        if index == selected {
            return false;
        }
        tuning.thinking = option.level;
        tuning.think_value = option.value.clone();
        true
    }
}

impl Desktop {
    /// Small icons for what a model accepts beyond text: images and audio.
    pub(super) fn capability_icons(&self, ui: &mut egui::Ui, model: &str, size: f32, brain: bool) {
        for (has, icon, tip) in [
            (
                self.view.vision.contains(model),
                Icon::Eye,
                "Accepts images",
            ),
            (self.view.audio.contains(model), Icon::Wave, "Accepts audio"),
            (
                brain && self.view.reasoning.contains(model),
                Icon::Brain,
                "Can reason before answering",
            ),
        ] {
            if has {
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(size + 2., size + 2.), egui::Sense::hover());
                draw(ui, icon, rect.shrink(1.), muted());
                response.on_hover_text(tip);
            }
        }
    }
}

/// A small progress ring with a glyph in the middle. Returns the clickable response.
fn usage_ring(
    ui: &mut egui::Ui,
    fill: f32,
    color: Color,
    glyph: impl FnOnce(&egui::Painter, egui::Rect),
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(26., 26.), egui::Sense::click());
    let painter = ui.painter();
    let (center, radius) = (rect.center(), 10.);
    painter.circle_stroke(center, radius, egui::Stroke::new(2.5_f32, line()));
    if fill > 0. {
        let steps = ((fill * 60.).ceil() as usize).max(2);
        let points = (0..=steps)
            .map(|i| {
                let a = (-90. + 360. * fill * i as f32 / steps as f32).to_radians();
                center + egui::vec2(a.cos(), a.sin()) * radius
            })
            .collect();
        painter.add(egui::Shape::line(points, egui::Stroke::new(2.5_f32, color)));
    }
    glyph(painter, rect);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Accent while there's room, amber from 75%, red from 90%.
fn ring_color(fill: f32, warn: bool) -> Color {
    if fill >= 0.9 {
        Color::from_rgb(230, 92, 92)
    } else if fill >= 0.75 || warn {
        Color::from_rgb(232, 178, 64)
    } else {
        accent()
    }
}

fn usage_bar(ui: &mut egui::Ui, fill: f32, color: Color) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3, raised());
    let mut done = rect;
    done.set_width(rect.width() * fill.clamp(0., 1.));
    ui.painter().rect_filled(done, 3, color);
}

impl Desktop {
    /// Rings beside the composer for the current model: plan windows and the API budget.
    pub(super) fn usage_rings(&mut self, ui: &mut egui::Ui, anchor: Option<&egui::Response>) {
        let model = self.view.state.model.clone();
        let (scope, tag) = route(&model);
        let windows = crate::meter::windows(&self.view.state, &model);
        if let Some(top) = windows.first() {
            let fill = top.used;
            let ring = anchor.cloned().unwrap_or_else(|| {
                let ring = usage_ring(ui, fill, ring_color(fill, false), |p, r| {
                    draw_with(p, Icon::Cycle, r.shrink(7.5), muted());
                });
                ring.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Show plan usage"));
                ring.on_hover_text("Show plan usage")
            });
            ComposerMenu::PlanUsage.open_if_requested(ui, &ring, &mut self.requested_composer_menu);
            ComposerMenu::PlanUsage.show(ui, &ring, 280., |ui, height| {
                egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                    for w in &windows {
                        ui.label(format!("{}  {:.0}%", w.name, w.used * 100.));
                        usage_bar(ui, w.used, ring_color(w.used, false));
                        if let Some(t) = w.reset {
                            ui.weak(format!("Resets {}", crate::automation::local_time(t)));
                        }
                        ui.add_space(6.);
                    }
                    if ui.link("Usage limits…").clicked() {
                        self.tasks.tab = 2;
                        self.page = Page::Automations;
                        ComposerMenu::dismiss(ui.ctx());
                    }
                });
            });
        } else {
            self.requested_composer_menu.take_if(|m| *m == ComposerMenu::PlanUsage);
            if ComposerMenu::current(ui.ctx()) == Some(ComposerMenu::PlanUsage) {
                ComposerMenu::dismiss(ui.ctx());
            }
        }
        let Some(provider) = self
            .view
            .state
            .providers
            .iter()
            .find(|p| p.id == scope && p.metered())
        else {
            self.requested_composer_menu.take_if(|m| *m == ComposerMenu::Budget);
            if ComposerMenu::current(ui.ctx()) == Some(ComposerMenu::Budget) {
                ComposerMenu::dismiss(ui.ctx());
            }
            return;
        };
        let spend = crate::meter::spend(&self.view.state, scope, crate::automation::now());
        let fill = spend.fill();
        let ring = anchor.cloned().unwrap_or_else(|| {
            let ring = usage_ring(ui, fill, ring_color(fill, spend.credit_limited()), |p, r| {
                p.text(r.center(), egui::Align2::CENTER_CENTER, "$", egui::FontId::proportional(11.), muted());
            }).on_hover_text(format!(
                "{}: ${:.2} of ${:.2} · ${:.2} left",
                spend.budget.period.this(), spend.spent, spend.budget.dollars, spend.available(),
            ));
            ring.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Show API budget"));
            ring
        });
        ComposerMenu::Budget.open_if_requested(ui, &ring, &mut self.requested_composer_menu);
        ComposerMenu::Budget.show(ui, &ring, 320., |ui, height| {
            let priced = self.view.state.tuning.get(&model)
                .is_some_and(|t| t.price_in.is_some() && t.price_out.is_some())
                || provider.price(tag).is_some();
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                self.budget_menu(ui, provider, &spend, priced);
            });
        });
    }

    fn budget_menu(&self, ui: &mut egui::Ui, provider: &crate::providers::Provider, spend: &crate::meter::Spend, priced: bool) {
        let scope = &provider.id;
        let fill = spend.fill();
        let warn = spend.credit_limited();
        let mut changed = None;
        ui.weak(&provider.name);
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.label(format!(
                "{}: ${:.2} of ${:.2}",
                spend.budget.period.this(),
                spend.spent,
                spend.budget.dollars
            ));
        });
        usage_bar(ui, fill, ring_color(fill, warn));
        ui.weak(format!(
            "Resets {}",
            crate::automation::local_time(spend.reset)
        ));
        if let Some(b) = spend.balance {
            ui.label(format!("Credits left: ${b:.2}"));
            if warn {
                ui.label(
                    Text::new(format!(
                        "Credits cover only ${:.2} of this budget.",
                        spend.available()
                    ))
                    .color(Color::from_rgb(232, 178, 64)),
                );
            }
        }
        if !priced {
            ui.label(
                        Text::new("This model's price is unknown, so its use isn't counted. Set it in Settings → Models → Advanced.")
                            .size(12.)
                            .color(muted()),
                    );
        }
        ui.separator();
        let mut budget = spend.budget;
        ui.horizontal(|ui| {
            ui.label("Budget");
            let id = ui.make_persistent_id(("budget-edit", &scope));
            let mut dollars = ui.data_mut(|d| *d.get_temp_mut_or(id, budget.dollars));
            let r = ui.add(
                egui::DragValue::new(&mut dollars)
                    .range(0.0..=1_000_000.)
                    .speed(1.)
                    .prefix("$"),
            );
            ui.data_mut(|d| d.insert_temp(id, dollars));
            if (r.drag_stopped() || r.lost_focus()) && dollars != budget.dollars {
                budget.dollars = dollars;
                changed = Some(budget);
            }
            crate::widgets::InlineChoice::from_id_salt(("budget-period", &scope))
                .selected_text(budget.period.label())
                .show_ui(ui, |ui| {
                    for p in crate::meter::Period::ALL {
                        if ui.selectable_label(budget.period == p, p.label()).clicked() {
                            budget.period = p;
                            changed = Some(budget);
                        }
                    }
                });
        });
        if let Some(budget) = changed {
            let _ = self.tx.send(format!(
                "/budget {}",
                serde_json::to_string(&(scope, budget)).expect("Serializable budget")
            ));
        }
    }
}

/// Settings › Connectors › Publisher setup: Spindle's own registration with each provider,
/// made once by whoever publishes Spindle. Separate from signing in, which only opens the
/// provider's sign-in page for the user.
fn publisher_setup(ui: &mut egui::Ui) {
    egui::CollapsingHeader::new(Text::new("Publisher setup").color(muted()))
        .id_salt("publisher-setup")
        .show(ui, |ui| {
            ui.weak("For whoever publishes Spindle, not for signing in. Each provider needs Spindle registered once; after that everyone just signs in and approves access. Spindle ships with placeholders until these are filled in.");
            ui.hyperlink_to("How to register Spindle with each provider", "https://github.com/Crasim/Spindle/blob/main/docs/publisher-setup.md");
            let apps = crate::connectors::publisher_apps();
            for (key, label, console, secret) in [
                ("microsoft", "Microsoft (OneDrive, Outlook)", "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade", false),
                ("google", "Google (Gmail, Google Drive)", "https://console.cloud.google.com/auth/overview", true),
                ("dropbox", "Dropbox", "https://www.dropbox.com/developers/apps", false),
            ] {
                ui.add_space(6.);
                let saved = apps.get(key).cloned().unwrap_or_default();
                let id = egui::Id::new(("publisher-app", key));
                let mut edit: crate::connectors::PublisherApp = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| saved.clone());
                ui.horizontal_wrapped(|ui| {
                    ui.label(Text::new(label).strong());
                    if crate::connectors::needs_publisher(match key {
                        "microsoft" => crate::connectors::Service::OneDrive,
                        "google" => crate::connectors::Service::GoogleDrive,
                        _ => crate::connectors::Service::Dropbox,
                    }) {
                        ui.label(Text::new("Placeholder").color(accent()).size(12.));
                    }
                    ui.hyperlink_to("Open developer console", console);
                });
                egui::Grid::new(("publisher-grid", key)).num_columns(2).show(ui, |ui| {
                    ui.label(if key == "dropbox" { "App key" } else { "Client ID" });
                    ui.add(egui::TextEdit::singleline(&mut edit.client_id).desired_width(340.));
                    ui.end_row();
                    if secret {
                        ui.label("Client secret");
                        ui.add(egui::TextEdit::singleline(&mut edit.client_secret).desired_width(340.))
                            .on_hover_text("Google's desktop clients come with a secret that Google doesn't treat as confidential");
                        ui.end_row();
                    }
                });
                if edit != saved {
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            match crate::connectors::save_publisher_app(key, &edit) {
                                Ok(()) => ui.data_mut(|d| d.remove::<crate::connectors::PublisherApp>(id)),
                                Err(error) => {
                                    ui.label(error.to_string());
                                }
                            }
                        } else if ui.button("Cancel").clicked() {
                            ui.data_mut(|d| d.remove::<crate::connectors::PublisherApp>(id));
                        } else {
                            ui.data_mut(|d| d.insert_temp(id, edit.clone()));
                        }
                    });
                }
            }
        });
}
