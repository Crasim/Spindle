//! Only a reviewed template leaves Spindle. Never export the working profile.
use super::*;
use crate::bobbins::pack;
use std::collections::BTreeSet;

pub(super) struct Export {
    id: String,
    revision: u64,
    name: String,
    purpose: String,
    include_instructions: bool,
    instructions: String,
    selected: BTreeSet<String>,
    #[cfg(not(windows))]
    path: String,
    result: String,
}

impl Export {
    fn new(id: &str, profile: &Profile) -> Self {
        Self {
            id: id.into(),
            revision: profile.revision,
            name: profile.draft.name.clone(),
            purpose: profile.draft.purpose.clone(),
            include_instructions: false,
            instructions: profile.draft.instructions.clone(),
            selected: BTreeSet::new(),
            #[cfg(not(windows))]
            path: String::new(),
            result: String::new(),
        }
    }

    fn save(&self, profile: &Profile, path: &std::path::Path) -> anyhow::Result<()> {
        anyhow::ensure!(
            profile.revision == self.revision,
            "This Bobbin changed. Check the export again."
        );
        let mut draft = profile.draft.clone();
        draft.name = self.name.clone();
        draft.purpose = self.purpose.clone();
        draft.instructions = if self.include_instructions {
            self.instructions.clone()
        } else {
            String::new()
        };
        let tasks = profile
            .assignments
            .iter()
            .filter(|(id, _)| self.selected.contains(*id))
            .map(|(_, a)| a.draft.clone())
            .collect::<Vec<_>>();
        let data = pack::export(&draft, &tasks)?;
        pack::write_export(path, &data)
    }

    #[cfg(windows)]
    fn choose_path(&self) -> Option<PathBuf> {
        let base = self
            .name
            .trim()
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let path = rfd::FileDialog::new()
            .set_file_name(format!("{base}.bobbin.json"))
            .add_filter("Bobbin template", &["json"])
            .save_file()?;
        let lower = path.to_string_lossy().to_lowercase();
        if lower.ends_with(".bobbin.json") {
            return Some(path);
        }
        if lower.ends_with(".json") {
            return Some(path.with_extension("bobbin.json"));
        }
        let mut file = path.into_os_string();
        file.push(".bobbin.json");
        Some(file.into())
    }

    #[cfg(not(windows))]
    fn choose_path(&self) -> Option<PathBuf> {
        Some(self.path.trim().into())
    }
}

impl Screen {
    pub(super) fn export_panel(
        &mut self,
        app: &mut Desktop,
        ui: &mut egui::Ui,
        id: &str,
        profile: &Profile,
    ) {
        if self
            .export
            .as_ref()
            .is_none_or(|form| form.id != id || form.revision != profile.revision)
        {
            self.export = Some(Export::new(id, profile));
        }
        let form = self.export.as_mut().unwrap();
        tile(ui, |ui| {
            ui.strong("Share a copy");
            if !profile.draft.checklist_id.is_empty() {
                ui.weak(format!("Includes the setup checklist ({} tools). Copies in the same sync pool can share later checklist changes. Connection grants stay here.", profile.draft.requirements.len()));
            }
            ui.label("Your avatar and visible sigil go with the copy. Check the text for private details. Edits here only affect the exported file.");
            ui.weak("Your model, home device, access, project settings, conversations, memory and schedules stay here.");
            field(&mut app.android_ime, ui, "Shared name", &mut form.name, 1);
            field(
                &mut app.android_ime,
                ui,
                "Shared purpose",
                &mut form.purpose,
                1,
            );
            if !profile.draft.instructions.is_empty() {
                ui.checkbox(
                    &mut form.include_instructions,
                    "Include standing instructions",
                );
                if form.include_instructions {
                    field(
                        &mut app.android_ime,
                        ui,
                        "Shared instructions",
                        &mut form.instructions,
                        4,
                    );
                }
            }
            if !profile.assignments.is_empty() {
                ui.strong(format!(
                    "Include assignments · {} of {}",
                    form.selected.len(),
                    pack::MAX_ASSIGNMENTS
                ));
                ui.weak(
                    "Selected prompts and completion criteria will be readable by the recipient.",
                );
                for (key, a) in &profile.assignments {
                    ui.push_id(key, |ui| {
                        let mut checked = form.selected.contains(key);
                        if ui
                            .add_enabled(
                                checked || form.selected.len() < pack::MAX_ASSIGNMENTS,
                                egui::Checkbox::new(&mut checked, &a.draft.title),
                            )
                            .changed()
                        {
                            if checked {
                                form.selected.insert(key.clone());
                            } else {
                                form.selected.remove(key);
                            }
                        }
                        if checked {
                            ui.label(&a.draft.prompt);
                            ui.weak(&a.draft.done);
                        }
                    });
                }
            }
            ui.add_space(8.);
            #[cfg(not(windows))]
            field(
                &mut app.android_ime,
                ui,
                "New file path ending in .bobbin.json",
                &mut form.path,
                1,
            );
            if ui.button("Export Bobbin…").clicked()
                && let Some(path) = form.choose_path()
            {
                form.result = match form.save(profile, &path) {
                    Ok(()) => format!("Saved a copy to {}", path.display()),
                    Err(e) => format!("Could not export. {e:#}"),
                };
            }
            if !form.result.is_empty() {
                ui.label(&form.result);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sharing_only_includes_selected_material() -> anyhow::Result<()> {
        use crate::bobbins::{Assignment, pack::Preset};
        let (draft, tasks) = Preset::Forge.start("local".into(), None)?;
        let mut profile = Profile {
            draft,
            revision: 1,
            pinned: false,
            archived: false,
            paused: false,
            nearby: true,
            desk: Default::default(),
            assignments: Default::default(),
        };
        profile.assignments.insert(
            "task".into(),
            Assignment {
                draft: tasks[0].clone(),
                schedule: None,
                edited_at_revision: 1,
            },
        );
        let tmp = tempfile::tempdir()?;
        let mut form = Export::new("test", &profile);
        form.purpose = "Shared purpose".into();
        let path = tmp.path().join("bare.bobbin.json");
        form.save(&profile, &path)?;
        let (copy, tasks) = pack::import(&path)?;
        assert_eq!(copy.purpose, "Shared purpose");
        assert_ne!(copy.purpose, profile.draft.purpose);
        assert!(copy.instructions.is_empty() && tasks.is_empty());
        form.selected.insert("task".into());
        form.include_instructions = true;
        let path = tmp.path().join("full.bobbin.json");
        form.save(&profile, &path)?;
        let (copy, tasks) = pack::import(&path)?;
        assert_eq!(copy.instructions, profile.draft.instructions);
        assert_eq!(tasks.len(), 1);
        profile.revision += 1;
        assert!(
            form.save(&profile, &tmp.path().join("changed.bobbin.json"))
                .is_err()
        );
        Ok(())
    }
}
