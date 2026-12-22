//! Share a single release check, download and installer between the sidebar and Settings.
use super::*;
use crate::updates::{self, ReleaseNote, ReleasePage, Update};
use semver::Version;
use std::{collections::BTreeMap, sync::mpsc, time::Instant};

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests;

const START_DELAY: Duration = Duration::from_secs(10);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY_DELAY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub(super) struct UpdatePanel {
    next_check: Option<Instant>,
    update: Option<Update>,
    staged: Option<Version>,
    job: Option<Job>,
    status: String,
    notes: BTreeMap<Version, ReleaseNote>,
    notes_open: bool,
    selected_note: Option<Version>,
    next_notes_page: Option<u32>,
    #[cfg(any(windows, target_os = "linux"))]
    confirm_restart: bool,
}

struct Job {
    work: UpdateWork,
    incoming: Option<mpsc::Receiver<anyhow::Result<UpdateResult>>>,
}

#[derive(Clone)]
enum UpdateWork {
    Check(u32),
    Download {
        update: Update,
        install: bool,
    },
    Install {
        version: Version,
        discard_drafts: bool,
    },
}

enum UpdateResult {
    Checked(u32, ReleasePage),
    Downloaded(Version, bool),
    #[cfg(any(windows, target_os = "linux"))]
    Verified(updates::VerifiedRestart, bool),
    #[cfg(target_os = "android")]
    OpenedApk,
}

impl UpdateWork {
    fn execute(self) -> anyhow::Result<UpdateResult> {
        let runtime = || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
        };
        match self {
            Self::Check(page) => Ok(UpdateResult::Checked(
                page,
                runtime()?.block_on(updates::check(page))?,
            )),
            Self::Download { update, install } => {
                runtime()?.block_on(updates::download(&update))?;
                Ok(UpdateResult::Downloaded(update.version, install))
            }
            Self::Install {
                version,
                discard_drafts,
            } => {
                #[cfg(any(windows, target_os = "linux"))]
                return Ok(UpdateResult::Verified(
                    updates::verify_restart(&version)?,
                    discard_drafts,
                ));
                #[cfg(target_os = "android")]
                {
                    let _ = discard_drafts;
                    updates::open_apk(&version)?;
                    Ok(UpdateResult::OpenedApk)
                }
            }
        }
    }
}

impl UpdatePanel {
    // Wait for the first engine snapshot so we honor the saved preference on slow startups.
    pub(super) fn initialize(&mut self) {
        if self.next_check.is_none() {
            self.staged = updates::staged_version();
            self.next_check = Some(Instant::now() + START_DELAY);
        }
    }

    fn schedule(&mut self, ctx: &egui::Context, now: Instant, enabled: bool) {
        if enabled
            && self.job.is_none()
            && let Some(next) = self.next_check
        {
            if now >= next {
                self.run(UpdateWork::Check(1));
            } else {
                ctx.request_repaint_after(next - now);
            }
        }
    }

    fn run(&mut self, work: UpdateWork) {
        if self.job.is_some() {
            return;
        }
        self.status = match &work {
            UpdateWork::Check(1) => "Checking GitHub Releases…",
            UpdateWork::Check(_) => "Loading older release notes…",
            UpdateWork::Download { .. } => "Downloading and verifying…",
            UpdateWork::Install { .. } => "Verifying the downloaded update…",
        }
        .into();
        self.job = Some(Job {
            work,
            incoming: None,
        });
    }

    fn poll(&mut self, ctx: &egui::Context) -> Option<(UpdateWork, anyhow::Result<UpdateResult>)> {
        let job = self.job.as_mut()?;
        // The worker wakes the app on completion. The fallback also catches a disconnected worker.
        ctx.request_repaint_after(Duration::from_secs(1));
        let incoming = job.incoming.get_or_insert_with(|| {
            let work = job.work.clone();
            let ctx = ctx.clone();
            let (send, receive) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = send.send(work.execute());
                ctx.request_repaint();
            });
            receive
        });
        let result = match incoming.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("The update worker stopped. Try again."))
            }
            Ok(result) => result,
        };
        Some((self.job.take()?.work, result))
    }

    fn available(&self) -> Option<&Version> {
        self.staged
            .iter()
            .chain(self.update.iter().map(|u| &u.version))
            .max()
    }

    fn install(&mut self, discard_drafts: bool) {
        if let Some(version) = self.staged.clone() {
            self.run(UpdateWork::Install {
                version,
                discard_drafts,
            });
        }
    }

    fn release_page(&mut self, page: u32, releases: ReleasePage) {
        if page == 1 {
            self.notes.clear();
            self.update = releases.update;
            if self.available().is_none() {
                self.status = "No newer compatible release on GitHub.".into();
            }
        }
        self.notes.extend(releases.notes);
        self.next_notes_page = releases.next_page;
    }

    fn show_notes_for(&mut self, version: Option<Version>) {
        self.notes_open = true;
        if let Some(version) = version {
            self.selected_note = Some(version);
        }
        if self.notes.is_empty() && self.job.is_none() {
            self.run(UpdateWork::Check(1));
        }
    }

    fn release_notes(&mut self, ui: &mut egui::Ui) {
        let installed = updates::current();
        let available = self.available().cloned();
        ui.separator();
        ui.heading("Release notes");
        let Some(version) = self
            .selected_note
            .as_ref()
            .filter(|version| self.notes.contains_key(*version))
            .cloned()
            .or_else(|| {
                self.notes
                    .range(..=installed.clone())
                    .next_back()
                    .map(|(version, _)| version.clone())
            })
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
                ui.weak(
                    time.with_timezone(&chrono::Local)
                        .format("%b %-d, %Y")
                        .to_string(),
                );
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
            && ui
                .add_enabled(self.job.is_none(), egui::Button::new("Load older releases"))
                .clicked()
        {
            self.run(UpdateWork::Check(page));
        }
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        automatic: &mut bool,
        has_drafts: bool,
        submitting: bool,
    ) -> bool {
        #[cfg(target_os = "android")]
        let _ = (has_drafts, submitting);
        ui.separator();
        ui.heading("Updates");
        ui.weak(format!("Spindle · {}", crate::version()));
        let changed = updates::releases_configured()
            && ui.checkbox(automatic, "Automatically check for updates")
                .on_hover_text("Check GitHub on startup and every six hours on this device. Downloads require a click.")
                .changed();
        let staged = self.staged.clone();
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
                        self.install(true);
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
                        if !has_drafts { self.install(false); }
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
                    self.install(false);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.job.is_none(), egui::Button::new("Check for updates"))
                .clicked()
            {
                self.run(UpdateWork::Check(1));
            }
            if updates::releases_configured() {
                if ui
                    .selectable_label(self.notes_open, "Release notes")
                    .clicked()
                {
                    if self.notes_open {
                        self.notes_open = false;
                    } else {
                        self.show_notes_for(None);
                    }
                }
                ui.hyperlink_to("GitHub Releases", updates::releases_url());
            }
        });
        if let Some(update) = self.update.clone() {
            let downloaded = staged.as_ref() == Some(&update.version);
            if staged.as_ref().is_none_or(|v| *v <= update.version)
                && (cfg!(target_os = "android") || !downloaded)
            {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Version {} available", update.version));
                    let label = if downloaded {
                        "Download again"
                    } else {
                        "Download update"
                    };
                    if ui
                        .add_enabled(self.job.is_none(), egui::Button::new(label))
                        .clicked()
                    {
                        self.run(UpdateWork::Download {
                            update: update.clone(),
                            install: false,
                        });
                    }
                    if ui.button("What's new").clicked() {
                        self.show_notes_for(Some(update.version));
                    }
                });
            }
        }
        if let Some(version) = staged.filter(|v| {
            self.update
                .as_ref()
                .is_none_or(|u| u.version < *v || (!cfg!(target_os = "android") && u.version == *v))
        }) && updates::releases_configured()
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
            self.release_notes(ui);
        }
        if self.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        changed
    }
}

impl Desktop {
    fn has_update_drafts(&self) -> bool {
        !self.draft.is_empty()
            || self
                .drafts_by_thread
                .values()
                .any(|draft| !draft.is_empty())
            || self
                .projects
                .composers
                .values()
                .any(|draft| !draft.is_empty())
            || self
                .paste_drafts
                .files
                .values()
                .any(|files| !files.is_empty())
            || !self.image_drafts.is_empty()
            || self
                .images_by_thread
                .values()
                .any(|images| !images.is_empty())
    }

    fn update_blocker(&self, discard_drafts: bool) -> Option<&'static str> {
        if self.any_submission_pending()
            || self.view.busy
            || self.view.job.is_some()
            || !self.view.searches.is_empty()
        {
            Some("Wait for running work to finish, then click Update again.")
        } else if self.voice.recording().is_some() || self.voice.transcribing() {
            Some("Finish dictation before updating.")
        } else if self.reader.has_unsaved_work()
            || self.notebook.has_unsaved_work()
            || self.message_editors.has_unsaved_work()
        {
            Some("Save or cancel your file, note or message edits before updating.")
        } else if !discard_drafts && self.has_update_drafts() {
            Some("Send or clear drafts and attachments in all chats and projects before updating.")
        } else {
            None
        }
    }

    fn update_notice(&mut self, message: impl Into<String>) {
        self.updates.status = message.into();
        self.notice = self.updates.status.clone();
        self.toast = Some((self.notice.clone(), Instant::now()));
    }

    pub(super) fn show_updates(&mut self, ui: &mut egui::Ui, automatic: &mut bool) -> bool {
        let drafts = self.has_update_drafts();
        let blocker = self.update_blocker(true);
        let changed = self.updates.show(ui, automatic, drafts, blocker.is_some());
        if self.updates.staged.is_some()
            && let Some(reason) = blocker
        {
            ui.weak(reason);
        }
        changed
    }

    pub(super) fn tick_updates(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if let Some((work, result)) = self.updates.poll(ctx) {
            self.updates.status.clear();
            if matches!(work, UpdateWork::Check(1)) {
                self.updates.next_check = Some(
                    now + if result.is_ok() {
                        CHECK_INTERVAL
                    } else {
                        RETRY_DELAY
                    },
                );
            }
            match result {
                Ok(UpdateResult::Checked(page, releases)) => {
                    self.updates.release_page(page, releases)
                }
                Ok(UpdateResult::Downloaded(version, install)) => {
                    self.updates.staged = Some(version);
                    if install {
                        self.begin_install();
                    }
                }
                #[cfg(any(windows, target_os = "linux"))]
                Ok(UpdateResult::Verified(verified, discard_drafts)) => {
                    // The user can start typing or launch another task while the worker verifies.
                    if let Some(reason) = self.update_blocker(discard_drafts) {
                        self.update_notice(reason);
                    } else if let Err(error) =
                        self.shutdown.request_update_restart(&self.tx, verified)
                    {
                        self.update_notice(format!("Couldn't restart Spindle. {error:#}"));
                    }
                }
                #[cfg(target_os = "android")]
                Ok(UpdateResult::OpenedApk) => {
                    self.update_notice("Continue in the Android installer.")
                }
                Err(error) => {
                    let message = format!("Couldn't update Spindle. {error:#}");
                    if matches!(work, UpdateWork::Check(_)) {
                        // Keep the last compatible offer through network failures. No background toast.
                        self.updates.status = message;
                    } else {
                        if matches!(work, UpdateWork::Install { .. }) {
                            self.updates.staged = None;
                        }
                        self.update_notice(message);
                    }
                }
            }
            ctx.request_repaint();
        }
        self.updates.schedule(
            ctx,
            now,
            self.view.state.preferences.auto_check_updates && updates::releases_configured(),
        );
        if self
            .updates
            .job
            .as_ref()
            .is_some_and(|job| job.incoming.is_none())
        {
            ctx.request_repaint();
        }
    }

    fn begin_install(&mut self) {
        if let Some(reason) = self.update_blocker(false) {
            self.update_notice(reason);
        } else {
            self.updates.install(false);
        }
    }

    pub(super) fn sidebar_update(&mut self, ui: &mut egui::Ui, compact: bool) {
        let Some(version) = self.updates.available() else {
            return;
        };
        let staged = self.updates.staged.as_ref() == Some(version);
        let busy = self.updates.job.is_some();
        let action = if let Some(job) = &self.updates.job {
            match &job.work {
                UpdateWork::Check(_) => "Checking…",
                UpdateWork::Download { .. } => "Downloading…",
                UpdateWork::Install { .. } => "Verifying…",
            }
        } else if staged && !cfg!(target_os = "android") {
            "Restart now"
        } else if staged {
            "Install update"
        } else {
            "Update"
        };
        let width = ui.available_width();
        let label = if compact {
            String::new()
        } else if !busy && !staged {
            let full = format!("Update · {version}");
            let required = ui.fonts(|fonts| {
                fonts
                    .layout_no_wrap(full.clone(), egui::FontId::proportional(14.), accent())
                    .size()
                    .x
            });
            if required + 42. <= width {
                full
            } else {
                action.to_owned()
            }
        } else {
            action.to_owned()
        };
        let help = if busy {
            self.updates.status.clone()
        } else if cfg!(target_os = "android") {
            format!("Update Spindle to {version} in the Android installer")
        } else {
            format!("Update Spindle to {version} and restart in this workspace")
        };
        let button = ui
            .add_enabled_ui(!busy, |ui| {
                control(
                    ui,
                    Icon::Import,
                    &label,
                    egui::vec2(
                        width,
                        if mobile_navigation(ui.ctx()) {
                            42.
                        } else {
                            35.
                        },
                    ),
                    true,
                )
            })
            .inner;
        button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, !busy, &help));
        if button
            .on_hover_text(&help)
            .on_disabled_hover_text(&help)
            .clicked()
            && !busy
        {
            if staged {
                self.begin_install();
            } else if let Some(update) = self.updates.update.clone() {
                self.updates.run(UpdateWork::Download {
                    update,
                    install: true,
                });
            }
            ui.ctx().request_repaint();
        }
    }
}
