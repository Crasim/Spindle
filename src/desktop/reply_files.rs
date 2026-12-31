use super::*;
use crate::{
    edit_summary::Edit,
    state::{Applied, Attachment, State, Turn},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Location {
    #[default]
    Artifact,
    Workspace,
    Preview,
}

#[derive(Default)]
pub(super) struct File<'a> {
    location: Location,
    snapshot: Option<&'a str>,
    pub edits: Vec<&'a Edit>,
}

pub(super) struct Click {
    pub name: String,
    pub snapshot: Option<String>,
    pub action: reader::FileAction,
    pub models: Vec<String>,
    location: Location,
}

impl File<'_> {
    pub fn click(&self, name: &str, action: reader::FileAction) -> Click {
        Click {
            name: name.to_owned(),
            snapshot: self.snapshot.map(str::to_owned),
            action,
            models: vec![],
            location: self.location,
        }
    }

    pub fn primary(&self, name: &str) -> (&'static str, reader::FileAction) {
        use reader::FileAction::{Download, Open};
        if crate::documents::extension(Path::new(name)) == "apk"
            || crate::native::download_name(name).is_some()
        {
            ("Download", Download)
        } else if crate::model_preview::is_model(Path::new(name)) {
            ("View 3D", Open)
        } else if crate::html_preview::is_html(Path::new(name)) {
            ("Preview", Open)
        } else if self.location == Location::Preview {
            ("View", Open)
        } else if super::image_artifact(name) {
            ("Edit image", reader::FileAction::ImageTask(crate::comfy::Task::Edit))
        } else {
            ("Open", Open)
        }
    }

    pub fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }
}

#[derive(Default)]
pub(super) struct Summary<'a> {
    pub files: BTreeMap<&'a str, File<'a>>,
    /// Files already shown with their actions above the Files card (images).
    pub shown: std::collections::BTreeSet<String>,
    pub applied: Vec<(usize, &'a Applied)>,
}

impl<'a> Summary<'a> {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.applied.is_empty()
    }

    pub fn add_attachments(&mut self, attachments: &'a [Attachment]) {
        for file in attachments {
            self.files.entry(&file.path).or_default().snapshot = Some(&file.text);
        }
    }

    pub fn add_turn(&mut self, index: usize, turn: &'a Turn) {
        for name in &turn.files {
            self.files.entry(name).or_default();
        }
        self.add_attachments(&turn.artifacts);
        for path in turn.model_previews.iter().chain(&turn.file_previews) {
            self.files.entry(path).or_default().location = Location::Preview;
        }
        for preview in &turn.html_previews {
            let file = self.files.entry(&preview.path).or_default();
            file.location = Location::Preview;
            file.snapshot = Some(&preview.text);
        }
        for edit in &turn.edits {
            self.add_edit(edit);
        }
        if let Some(batch) = &turn.applied {
            self.applied.push((index, batch));
            for edit in &batch.edits {
                self.files.entry(&edit.path).or_default().location = Location::Workspace;
                self.add_edit(edit);
            }
        }
    }

    fn add_edit(&mut self, edit: &'a Edit) {
        let file = self.files.entry(&edit.path).or_default();
        if file.location == Location::Artifact && file.snapshot.is_none() {
            file.location = Location::Workspace;
        }
        file.edits.push(edit);
    }
}

impl Click {
    pub fn unlisted(name: String) -> Self {
        Self {
            name,
            action: reader::FileAction::Open,
            models: vec![],
            snapshot: None,
            location: Location::Preview,
        }
    }

    pub fn disk(&self, state: &State, workspace: &Path) -> Option<PathBuf> {
        let artifact = || {
            let root = state.files_root(workspace, state.chat_id);
            crate::artifacts::existing_file(&root, state.chat_id, &self.name).ok()
        };
        match self.location {
            Location::Artifact => artifact(),
            Location::Preview => preview_disk(state, workspace, &self.name).or_else(artifact),
            Location::Workspace => {
                let (root, _) = crate::engine::tool_folder(state, state.chat_id, Some(workspace))?;
                if Path::new(&self.name).is_absolute() {
                    return None;
                }
                let (path, inside) = crate::tools::resolve(&root, &self.name).ok()?;
                (inside && (path.is_file() || self.action == reader::FileAction::History))
                    .then_some(path)
            }
        }
    }
}

pub(super) fn rows(
    ui: &mut egui::Ui,
    name: &str,
    file: &File<'_>,
    selected: &mut Option<String>,
    counts: Option<[egui::RichText; 2]>,
) -> Option<Click> {
    use reader::FileAction::*;
    let (label, primary) = file.primary(name);
    let html = crate::html_preview::is_html(Path::new(name));
    let readable = crate::documents::readable(name);
    let editable = crate::editing::editable(Path::new(name));
    let image = super::image_artifact(name);
    let text_width = |text: egui::WidgetText, style| {
        text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style).size().x
    };
    let gap = ui.spacing().item_spacing.x;
    let button_width = |label: &str| {
        text_width(label.into(), egui::TextStyle::Button) + 2. * ui.spacing().button_padding.x
    };
    let width = ui.available_width();
    let action_width = button_width(label) + button_width("More") + gap;
    let counts_width = counts.as_ref().map_or(0., |counts| {
        counts.iter().map(|count| text_width(count.clone().into(), egui::TextStyle::Body) + gap).sum()
    });
    let details_width = counts_width + ui.spacing().interact_size.x;
    let stacked = width < action_width + gap + details_width;
    let counts_below = width < details_width;
    let compact = width < action_width;
    let primary_text = match (compact, primary) {
        (true, Download) => "↓",
        (true, ImageTask(_)) => "✎",
        (true, _) => "↗",
        (false, _) => label,
    };
    let more_text = if compact { "…" } else { "More" };
    let split_actions = compact && width < button_width(primary_text) + button_width(more_text) + gap;

    let left = egui::Layout::left_to_right(egui::Align::Center);
    let right = egui::Layout::right_to_left(egui::Align::Center);
    let line_height = ui.spacing().interact_size.y;
    let line_size = egui::vec2(width, line_height);
    let show_counts = |ui: &mut egui::Ui| {
        for count in counts.iter().flatten() {
            ui.label(count.clone());
        }
    };
    let details = |ui: &mut egui::Ui| {
        let reserved = if counts_below { 0. } else { counts_width };
        let name_width = (ui.available_width() - reserved).max(0.);
        ui.allocate_ui_with_layout(egui::vec2(name_width, line_height), left, |ui| {
            ui.add(egui::Label::new(name).truncate()).on_hover_text(name);
        });
        if !counts_below {
            show_counts(ui);
        }
    };
    if stacked {
        ui.allocate_ui_with_layout(line_size, left, details);
        if counts_below {
            ui.horizontal_wrapped(show_counts);
        }
    }
    let action_button = |text: &str| {
        egui::Button::new(text.to_owned()).wrap_mode(egui::TextWrapMode::Extend)
    };
    let mut chosen = None;
    let show_primary = |ui: &mut egui::Ui, chosen: &mut Option<_>| {
        let button = ui.add(action_button(primary_text));
        if compact {
            button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label));
        }
        if button.on_hover_text(format!("{label} {name}")).clicked() {
            *chosen = Some(primary);
        }
    };
    if split_actions {
        ui.allocate_ui_with_layout(line_size, right, |ui| show_primary(ui, &mut chosen));
    }
    ui.allocate_ui_with_layout(line_size, right, |ui| {
        let more = egui::menu::menu_custom_button(ui, action_button(more_text), |ui| {
            if !file.edits.is_empty() && ui.button("View changes").clicked() {
                *selected = Some(name.to_owned());
                ui.close_menu();
            }
            for (label, action, show) in [
                ("Download…", Download, primary != Download),
                ("Open image", Open, image),
                ("View source", Source, readable || html),
                ("Edit", Edit, editable),
                ("File history", History, primary != Download),
                ("Show in folder", Reveal, true),
                ("Copy path", CopyPath, true),
                ("Save a copy", SaveCopy, file.has_snapshot()),
            ] {
                if show && ui.button(label).clicked() {
                    chosen = Some(action);
                    ui.close_menu();
                }
            }
            if image {
                use crate::comfy::Task;
                ui.separator();
                for (label, task) in [
                    ("Remove background", Task::RemoveBackground),
                    ("Upscale 2×", Task::Upscale),
                    ("Extend (outpaint)…", Task::Outpaint),
                    ("Inpaint a painted area…", Task::Inpaint),
                ] {
                    if ui.button(label).clicked() {
                        chosen = Some(ImageTask(task));
                        ui.close_menu();
                    }
                }
            }
        }).response;
        if compact {
            more.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "More"));
        }
        more.on_hover_text(format!("More actions for {name}"));
        if !split_actions {
            show_primary(ui, &mut chosen);
        }
        if !stacked {
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), line_height), left, details);
        }
    });
    chosen.map(|action| file.click(name, action))
}
