use super::*;
use crate::file_history::{Comparison, History, label};

pub(super) mod recorded;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Revisions,
    Chat,
    Patches,
}

#[derive(Default)]
struct DiffView {
    text: String,
    lines: Vec<(usize, notes::DiffTone)>,
}

impl DiffView {
    fn new(text: String) -> Self {
        let mut offset = 0;
        let lines = notes::diff_lines(&text)
            .map(|(line, tone)| {
                let start = offset;
                offset += line.len();
                (start, tone)
            })
            .collect();
        Self { text, lines }
    }

    fn show(&self, ui: &mut egui::Ui, id: egui::Id) {
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false])
            .show_rows(ui, height, self.lines.len(), |ui, range| {
                for i in range {
                    let (from, tone) = self.lines[i];
                    let to = self.lines.get(i + 1).map_or(self.text.len(), |line| line.0);
                    let line = self.text[from..to].trim_end_matches(['\r', '\n']);
                    ui.add(
                        egui::Label::new(Text::new(line).monospace().color(tone.color()))
                            .extend()
                            .selectable(true),
                    );
                }
            });
    }
}

pub(super) struct Pane {
    source: Source,
    index: usize,
    restore_mode: bool,
    patches: Vec<PathBuf>,
    recorded: Vec<recorded::Patch>,
    step: DiffView,
    caption: String,
    history: History,
    versions: Vec<(String, String)>,
    selected: Option<String>,
    comparison: Option<Comparison>,
    confirming: bool,
    restored: bool,
    just_restored: bool,
    pub(super) status: String,
}

impl Pane {
    pub(super) fn open(
        path: &Path,
        state: &crate::state::State,
        root: &Path,
    ) -> anyhow::Result<Self> {
        let history = History::for_path(path)?;
        let mut pane = Self {
            source: Source::Revisions,
            index: 0,
            restore_mode: false,
            patches: vec![],
            recorded: recorded::patches(state, root, path),
            step: DiffView::default(),
            caption: String::new(),
            history,
            versions: vec![],
            selected: None,
            comparison: None,
            confirming: false,
            restored: false,
            just_restored: false,
            status: String::new(),
        };
        if let Err(error) = pane.refresh() {
            pane.status = format!("{error:#}");
        }
        Ok(pane)
    }

    fn refresh(&mut self) -> anyhow::Result<()> {
        self.versions = self
            .history
            .versions()?
            .into_iter()
            .map(|id| {
                let title = label(&id);
                (id, title)
            })
            .collect();
        let selection = self
            .selected
            .clone()
            .filter(|id| self.versions.iter().any(|(listed, _)| listed == id))
            .or_else(|| self.versions.first().map(|(id, _)| id.clone()));
        self.selected = selection;
        self.comparison = None;
        self.confirming = false;
        let path = &self.history.path;
        self.patches = path
            .parent()
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let candidate = entry.path();
                (crate::file_history::patch_target(&candidate).as_ref() == Some(path)
                    && entry.file_type().is_ok_and(|t| t.is_file()))
                .then_some(candidate)
            })
            .collect();
        self.patches.sort_unstable_by(|a, b| b.cmp(a));
        if crate::file_history::is_patch(path) {
            self.patches.insert(0, path.clone());
        }
        if self.count(self.source) == 0 {
            self.source = [Source::Revisions, Source::Chat, Source::Patches]
                .into_iter()
                .find(|s| self.count(*s) > 0)
                .unwrap_or(Source::Revisions);
        }
        if self.restore_mode
            && let Some(id) = self.selected.clone()
        {
            return self.select(id);
        }
        self.index = self.index.min(self.count(self.source).saturating_sub(1));
        self.load_step()
    }

    fn count(&self, source: Source) -> usize {
        match source {
            Source::Revisions => self.versions.len(),
            Source::Chat => self.recorded.len(),
            Source::Patches => self.patches.len(),
        }
    }

    fn load_step(&mut self) -> anyhow::Result<()> {
        self.step = DiffView::default();
        self.caption.clear();
        if self.count(self.source) == 0 {
            return Ok(());
        }
        let i = self.index;
        let text = match self.source {
            Source::Revisions => {
                let (id, title) = &self.versions[i];
                let next = i.checked_sub(1).map(|newer| &self.versions[newer]);
                self.caption = format!(
                    "{title} → {}",
                    next.map_or("Current file", |(_, t)| t.as_str())
                );
                self.history
                    .adjacent_diff(id, next.map(|(id, _)| id.as_str()))?
            }
            Source::Chat => {
                self.caption.clone_from(&self.recorded[i].title);
                Some(self.recorded[i].text.clone())
            }
            Source::Patches => {
                use std::io::Read;
                let path = &self.patches[i];
                self.caption = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let file = std::fs::File::open(path)?;
                const LIMIT: u64 = 4 * 1024 * 1024;
                let mut bytes = vec![];
                file.take(LIMIT + 1).read_to_end(&mut bytes)?;
                anyhow::ensure!(
                    bytes.len() as u64 <= LIMIT,
                    "Patch is larger than the 4 MiB preview limit."
                );
                Some(String::from_utf8(bytes)?)
            }
        };
        self.step =
            DiffView::new(text.unwrap_or_else(|| {
                "Text diff unavailable for these binary or large versions.".into()
            }));
        Ok(())
    }

    fn show_steps(&mut self, ui: &mut egui::Ui) {
        let mut reload = false;
        ui.horizontal_wrapped(|ui| {
            let sources = [
                (Source::Revisions, "Revisions"),
                (Source::Chat, "Chat edits"),
                (Source::Patches, "Patch files"),
            ];
            for (source, title) in sources {
                if self.count(source) > 0
                    && ui.selectable_label(self.source == source, title).clicked()
                {
                    self.source = source;
                    self.index = 0;
                    reload = true;
                }
            }
            if !self.versions.is_empty() && ui.small_button("Restore…").clicked() {
                self.restore_mode = true;
                let i = if self.source == Source::Revisions {
                    self.index
                } else {
                    0
                };
                let id = self.versions[i].0.clone();
                self.status = self
                    .select(id)
                    .err()
                    .map_or_else(String::new, |e| format!("{e:#}"));
            }
        });
        let count = self.count(self.source);
        if count == 0 {
            ui.weak("No recorded diffs or saved versions for this file.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(count > 1, egui::Button::new("‹"))
                .on_hover_text("Previous diff")
                .clicked()
            {
                self.index = (self.index + 1) % count;
                reload = true;
            }
            ui.label(format!("Diff {} of {count}", count - self.index));
            if ui
                .add_enabled(count > 1, egui::Button::new("›"))
                .on_hover_text("Next diff")
                .clicked()
            {
                self.index = (self.index + count - 1) % count;
                reload = true;
            }
        });
        if reload {
            self.status = self
                .load_step()
                .err()
                .map_or_else(String::new, |e| format!("{e:#}"));
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak(&self.caption);
            if self.status.is_empty() && self.step.text.starts_with("--- ") {
                if small(ui, Icon::Copy, "Copy this diff") {
                    ui.ctx().copy_text(self.step.text.clone());
                }
                if small(ui, Icon::Import, "Save this diff") {
                    let name = self
                        .history
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy();
                    let filename = if self.source == Source::Revisions {
                        format!("{name}-{}.diff", self.versions[self.index].0)
                    } else {
                        format!("{name}.diff")
                    };
                    if let Err(error) = super_download(&filename, None, &self.step.text) {
                        self.status = format!("{error:#}");
                    }
                }
            }
        });
        if !self.status.is_empty() {
            ui.label(&self.status);
        } else if self.step.text.is_empty() {
            ui.weak("No text changes between these versions.");
        } else {
            self.step.show(
                ui,
                egui::Id::new((
                    "revision-diff",
                    &self.history.path,
                    self.source as u8,
                    self.index,
                )),
            );
        }
    }

    fn select(&mut self, id: String) -> anyhow::Result<()> {
        self.confirming = false;
        self.comparison = None;
        self.selected = Some(id.clone());
        self.comparison = Some(self.history.compare(&id)?);
        Ok(())
    }

    pub(super) fn restored_path(self) -> Option<PathBuf> {
        self.restored.then_some(self.history.path)
    }

    pub(super) fn take_restored(&mut self) -> Option<&Path> {
        std::mem::take(&mut self.just_restored).then_some(self.history.path.as_path())
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        can_restore: bool,
        state: &crate::state::State,
        root: &Path,
    ) -> bool {
        let mut close = false;
        let mut refresh = false;
        ui.horizontal_wrapped(|ui| {
            close = crate::widgets::close_button(ui, "Close file history").clicked();
            ui.label(
                Text::new(if self.restore_mode {
                    "Restore a file version"
                } else {
                    "File diffs"
                })
                .strong(),
            );
            refresh = ui.small_button("Refresh").clicked();
        });
        let name = self
            .history
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        ui.add(egui::Label::new(&name).truncate())
            .on_hover_text(crate::projects::display_path(&self.history.path));
        ui.separator();
        if refresh {
            self.recorded = recorded::patches(state, root, &self.history.path);
            self.status = self
                .refresh()
                .err()
                .map_or_else(String::new, |e| format!("{e:#}"));
        }
        if !self.restore_mode {
            self.show_steps(ui);
            return close;
        }
        if ui.small_button("Back to diffs").clicked() {
            self.confirming = false;
            self.restore_mode = false;
            self.status = self
                .load_step()
                .err()
                .map_or_else(String::new, |e| format!("{e:#}"));
            return close;
        }
        if self.versions.is_empty() {
            ui.weak("Previous versions appear here after Spindle changes this file.");
        }
        let mut select = None;
        egui::ScrollArea::vertical()
            .id_salt("saved-file-versions")
            .max_height(130.)
            .show(ui, |ui| {
                for (id, title) in &self.versions {
                    if ui
                        .selectable_label(self.selected.as_ref() == Some(id), title)
                        .clicked()
                    {
                        select = Some(id.clone());
                    }
                }
            });
        if let Some(id) = select {
            self.status = self
                .select(id)
                .err()
                .map_or_else(String::new, |e| format!("{e:#}"));
        }
        if let (Some(id), Some(comparison)) = (&self.selected, &self.comparison) {
            ui.label(Text::new("Saved version → current file").strong());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        can_restore && !comparison.matches_current,
                        egui::Button::new("Restore this version"),
                    )
                    .on_disabled_hover_text(if can_restore {
                        "This version is already current"
                    } else {
                        "Wait for the current task to finish"
                    })
                    .clicked()
                {
                    self.confirming = true;
                }
                if let Some(diff) = comparison.diff.as_ref().filter(|diff| !diff.is_empty()) {
                    if ui.small_button("Copy diff").clicked() {
                        ui.ctx().copy_text(diff.clone());
                    }
                    if ui.small_button("Save .diff…").clicked() {
                        self.status = match super_download(&format!("{name}-{id}.diff"), None, diff)
                        {
                            Ok(Some(path)) => {
                                format!("Saved {}", crate::projects::display_path(&path))
                            }
                            Ok(None) => String::new(),
                            Err(e) => format!("Could not save the diff: {e:#}"),
                        };
                    }
                }
            });
            let mut restore = false;
            if self.confirming {
                ui.label("Restore the selected version? Spindle saves the current contents first.");
                ui.horizontal_wrapped(|ui| {
                    restore = ui
                        .add_enabled(can_restore, egui::Button::new("Restore"))
                        .clicked();
                    if ui.button("Cancel").clicked() {
                        self.confirming = false;
                    }
                });
            }
            if restore {
                self.confirming = false;
                self.status = match self.history.restore(id, comparison) {
                    Ok(()) => {
                        self.restored = true;
                        self.just_restored = true;
                        self.refresh().map_or_else(
                            |e| format!("Restored. Could not refresh: {e:#}"),
                            |()| "Version restored".into(),
                        )
                    }
                    Err(e) => format!("{e:#}"),
                };
            }
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
        if let Some(comparison) = &self.comparison {
            let description = comparison.description();
            let end = description.floor_char_boundary(description.len().min(24_000));
            egui::ScrollArea::both()
                .id_salt("file-version-diff")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(notes::diff_text(&description[..end]))
                            .extend()
                            .selectable(true),
                    );
                    if end < description.len() {
                        ui.weak("Copy or save the complete diff.");
                    }
                });
        }
        close
    }
}
