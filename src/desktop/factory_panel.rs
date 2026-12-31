use super::{Desktop, egui};
use crate::factory::Device;
use anyhow::Result;
use std::sync::mpsc;

#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Export {
    #[default]
    Both,
    Chats,
    Notes,
    Markdown,
}

impl Export {
    fn label(self) -> &'static str {
        match self {
            Self::Both => "Export chats and notes…",
            Self::Chats => "Export chats…",
            Self::Notes => "Export notes…",
            Self::Markdown => "Export Markdown ZIP…",
        }
    }
    fn file(self) -> (&'static str, &'static str) {
        match self {
            Self::Both => ("data", "json"),
            Self::Chats => ("chats", "json"),
            Self::Notes => ("notes", "json"),
            Self::Markdown => ("notes", "zip"),
        }
    }
}

#[derive(Default)]
pub(super) struct Panel {
    export: Export,
    confirm: Option<usize>,
    phrase: String,
    status: String,
    pending: Option<mpsc::Receiver<Result<String>>>,
}

impl Panel {
    pub(super) fn cancel(&mut self) {
        self.confirm = None;
        self.phrase.clear();
    }
    fn ready(&self) -> bool {
        self.confirm.is_some() && self.phrase == "RESET" && self.pending.is_none()
    }
}

#[cfg(test)]
#[test]
fn factory_reset_requires_review_and_explicit_confirmation() {
    let mut panel = Panel::default();
    panel.phrase = "RESET".into();
    assert!(!panel.ready());
    panel.confirm = Some(1);
    assert!(panel.ready());
    panel.cancel();
    assert!(!panel.ready() && panel.phrase.is_empty());
    panel.confirm = Some(1);
    panel.phrase = "reset".into();
    assert!(!panel.ready());
}

impl Desktop {
    fn start_export(&mut self) -> Result<()> {
        let device = Device::local()?;
        let selection = self.factory.export;
        let (topic, ext) = selection.file();
        let name = format!(
            "Spindle-{topic}-{}.{ext}",
            chrono::Utc::now().format("%Y%m%d-%H%M%S%.3f")
        );
        #[cfg(windows)]
        let Some(path) = rfd::FileDialog::new()
            .set_title(selection.label())
            .set_file_name(&name)
            .add_filter("Spindle export", &[ext])
            .save_file()
        else {
            return Ok(());
        };
        #[cfg(not(any(windows, target_os = "android")))]
        let path = {
            let folder = std::path::PathBuf::from(
                std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("No home folder"))?,
            )
            .join("Downloads");
            std::fs::create_dir_all(&folder)?;
            folder.join(&name)
        };
        #[cfg(not(target_os = "android"))]
        device.check_export(&path)?;
        let snapshot = if matches!(selection, Export::Both | Export::Chats) {
            Some((
                crate::state::Store::directory(&self.root)?,
                self.view.state.clone(),
            ))
        } else {
            None
        };
        let (tx, rx) = mpsc::channel();
        self.factory.cancel();
        self.factory.pending = Some(rx);
        self.factory.status.clear();
        std::thread::spawn(move || {
            let _ = tx.send((|| {
                let (parts, chats, notes) = if selection == Export::Markdown {
                    device.markdown_zip()?
                } else {
                    device.export(
                        snapshot.as_ref().map(|(dir, s)| (dir.as_path(), s)),
                        selection != Export::Chats,
                    )?
                };
                let count = parts.len();
                let mut first = String::new();
                for (i, bytes) in parts.into_iter().enumerate() {
                    #[cfg(target_os = "android")]
                    let name = if count == 1 {
                        name.clone()
                    } else {
                        format!("{}-{:03}.json", name.trim_end_matches(".json"), i + 1)
                    };
                    #[cfg(target_os = "android")]
                    let location = crate::android::download_file(&name, &bytes)?;
                    #[cfg(not(target_os = "android"))]
                    let location = {
                        let path = if count == 1 {
                            path.clone()
                        } else {
                            path.with_file_name(format!(
                                "{}-{:03}.json",
                                path.file_stem().unwrap_or_default().to_string_lossy(),
                                i + 1
                            ))
                        };
                        crate::tools::write_generated(&path, &bytes, false)?;
                        path.display().to_string()
                    };
                    if i == 0 {
                        first = location;
                    }
                }
                Ok(format!(
                    "Exported {chats} chats and {notes} notes · {count} file(s) starting at {first}"
                ))
            })());
        });
        Ok(())
    }

    pub(super) fn factory_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Export data");
        ui.label(
            "Save a copy at any time. Import it later from Settings → Imports → Import a file.",
        );
        ui.add_enabled_ui(self.factory.pending.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (kind, label) in [
                    (Export::Both, "Chats and notes"),
                    (Export::Chats, "Chats only"),
                    (Export::Notes, "Notes only"),
                    (Export::Markdown, "Markdown ZIP"),
                ] {
                    if ui
                        .selectable_value(&mut self.factory.export, kind, label)
                        .changed()
                    {
                        self.factory.cancel();
                        self.factory.status.clear();
                    }
                }
            });
        });
        ui.label(match self.factory.export {
            Export::Both => "JSON · Chat text from all local workspaces and all saved Spindle notes.",
            Export::Chats => "JSON · Chat text from all local workspaces. Notes stay out of the export.",
            Export::Notes => "JSON · All saved Spindle notes. Chats and external vaults stay out of the export.",
            Export::Markdown => "ZIP · One .md file per saved Spindle note. Open these files in any Markdown editor.",
        });
        ui.weak("Exports are unencrypted. Keep them private. They exclude account keys, settings, tool logs, attachments and project files.");
        ui.collapsing("Export an individual item or project", |ui| {
            ui.label("Note → Export Markdown");
            ui.label("Chat menu → Export conversation");
            #[cfg(not(target_os = "android"))]
            ui.label("Projects → Export project for a Spindle ZIP or Open WebUI chat JSON");
            ui.label("Bobbins → Export to share a template");
        });
        if let Some(pending) = &self.factory.pending {
            match pending.try_recv() {
                Ok(result) => {
                    self.factory.status =
                        result.unwrap_or_else(|e| format!("Export failed · {e:#}"));
                    self.factory.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.factory.status = "Export stopped before it finished.".into();
                    self.factory.pending = None;
                }
                Err(_) => {
                    ui.spinner();
                    ui.label("Exporting…");
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(150));
                }
            }
        }
        if ui
            .add_enabled(
                self.factory.pending.is_none(),
                egui::Button::new(self.factory.export.label()),
            )
            .clicked()
            && let Err(e) = self.start_export()
        {
            self.factory.status = format!("Export failed · {e:#}");
        }
        if !self.factory.status.is_empty() {
            ui.label(&self.factory.status);
        }
        ui.add_space(12.);
        ui.separator();
        ui.heading("Factory reset this device");
        ui.label("Clear all local Spindle workspaces, including chats, notes, project listings, Bobbins, history, settings, model connections and device pairings.");
        ui.label("Other devices and the shared sync pool keep their data. Project folders, external vaults and original exports stay on disk. Pairing again can bring shared data back.");
        ui.weak("Close other Spindle instances first. This cannot be undone. Export anything you want to keep before continuing.");
        let blocked = self.update_blocker(true).map(|reason| {
            reason
                .replace("click Update again", "try again")
                .replace("updating", "resetting")
        });
        if let Some(reason) = blocked {
            self.factory.cancel();
            ui.weak(reason);
            return;
        }
        if self.factory.pending.is_some() {
            return;
        }
        if let Some(count) = self.factory.confirm {
            ui.add_space(6.);
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Erase {count} local workspace(s) and all Spindle notes on this device?"),
            );
            ui.label("Type RESET to confirm. Unsaved drafts and queued work will be discarded.");
            ui.add(egui::TextEdit::singleline(&mut self.factory.phrase).desired_width(160.));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Cancel").clicked() {
                    self.factory.cancel();
                }
                let label = if cfg!(target_os = "android") {
                    "Reset and close"
                } else {
                    "Reset and restart"
                };
                if ui
                    .add_enabled(
                        self.factory.ready(),
                        egui::Button::new(
                            egui::RichText::new(label).color(ui.visuals().error_fg_color),
                        ),
                    )
                    .clicked()
                {
                    self.factory.cancel();
                    if let Err(e) = self.shutdown.request_reset(&self.tx, count) {
                        self.factory.status = e.to_string();
                    }
                }
            });
        } else if ui.button("Review factory reset…").clicked() {
            match Device::local().and_then(|d| d.count()) {
                Ok(n) => self.factory.confirm = Some(n),
                Err(e) => self.factory.status = format!("Cannot review local data · {e:#}"),
            }
        }
    }
}
