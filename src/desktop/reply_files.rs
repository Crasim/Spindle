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
    location: Location,
}

impl File<'_> {
    pub fn click(&self, name: &str, action: reader::FileAction) -> Click {
        Click {
            name: name.to_owned(),
            snapshot: self.snapshot.map(str::to_owned),
            action,
            location: self.location,
        }
    }

    pub fn primary(&self, name: &str) -> (&'static str, reader::FileAction) {
        use reader::FileAction::{Download, Open};
        if crate::documents::extension(Path::new(name)) == "apk"
            || crate::native::download_name(name).is_some()
        {
            ("Download", Download)
        } else if crate::html_preview::is_html(Path::new(name)) {
            ("Preview", Open)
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
    counts: impl FnOnce(&mut egui::Ui),
) -> Option<Click> {
    use reader::FileAction::*;
    let (label, primary) = file.primary(name);
    let html = crate::html_preview::is_html(Path::new(name));
    let readable = crate::documents::readable(name);
    let editable = crate::editing::editable(Path::new(name));
    let mut chosen = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.menu_button("More", |ui| {
            if !file.edits.is_empty() && ui.button("View changes").clicked() {
                *selected = Some(name.to_owned());
                ui.close_menu();
            }
            for (label, action, show) in [
                ("Download…", Download, primary != Download),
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
        })
        .response
        .on_hover_text(format!("More actions for {name}"));
        if ui
            .button(label)
            .on_hover_text(format!("{label} {name}"))
            .clicked()
        {
            chosen = Some(primary);
        }
        ui.horizontal(counts);
        let remaining = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(remaining, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(name);
            },
        );
    });
    chosen.map(|action| file.click(name, action))
}
