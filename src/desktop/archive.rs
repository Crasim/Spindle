//! A project archive hides a folder as a unit without rewriting its chats.
//! Only independently archived conversations qualify for batch cleanup.
use super::{Desktop, Page, project_view::ProjectMenu, thread_view};
use crate::{projects::display_path, state::State, threads::Action};
use eframe::egui;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Panel {
    filter: String,
    selected: BTreeSet<u64>,
    confirm: bool,
    everywhere: bool,
}

#[derive(Default)]
struct Entries {
    projects: BTreeMap<PathBuf, Vec<u64>>,
    chats: Vec<u64>,
}

impl Entries {
    fn collect(state: &State) -> Self {
        let mut result = Self::default();
        for path in &state.archived_projects {
            result.projects.insert(path.clone(), Vec::new());
        }
        for id in std::iter::once(state.chat_id).chain(state.chats.keys().rev().copied()) {
            let Some((thread, _)) = state.thread_data(id) else {
                continue;
            };
            if let Some(ids) = thread
                .project
                .as_ref()
                .and_then(|p| result.projects.get_mut(p))
            {
                ids.push(id);
            }
            if thread.archived {
                result.chats.push(id);
            }
        }
        result
    }
}

impl Desktop {
    pub(super) fn set_project_archive(&mut self, path: &Path, archive: bool) {
        self.send(format!(
            "/project-archive {}",
            serde_json::json!([path, archive])
        ));
        if archive
            && self.page == Page::Project
            && self.projects.home.as_ref().is_some_and(|p| p.path == path)
        {
            self.navigate_to(Page::Projects);
        }
    }

    pub(super) fn archive_page(&mut self, ui: &mut egui::Ui) {
        let mut project_action = None;
        let mut open = None;
        let mut cleanup = None;
        let state = &self.view.state;
        let archive = &mut self.archive;
        let entries = Entries::collect(state);
        let title = |id| state.thread_data(id).map_or("", |(t, h)| t.label(h));
        let project_name = |path: &Path| {
            self.projects
                .recent
                .iter()
                .find(|p| p.path == path)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
        };
        ui.set_max_width(ui.available_width().min(800.));
        ui.heading("Archive");
        if entries.projects.is_empty() && entries.chats.is_empty() {
            archive.selected.clear();
            archive.confirm = false;
            ui.label("Nothing archived. Open a project or chat menu and choose Archive.");
            return;
        }
        let width = ui.available_width();
        self.android_ime.field(
            ui,
            "archive-filter",
            &mut archive.filter,
            Default::default(),
            |f| {
                f.hint_text("Find a project or chat")
                    .desired_width((width - 14.).max(60.))
            },
        );
        let query = archive.filter.trim().to_lowercase();
        let matches = |value: &str| query.is_empty() || value.to_lowercase().contains(&query);
        let chats: Vec<_> = entries
            .chats
            .into_iter()
            .filter(|&id| {
                matches(title(id))
                    || state
                        .thread_data(id)
                        .and_then(|(t, _)| t.project.as_deref())
                        .is_some_and(|p| matches(&project_name(p)))
            })
            .collect();
        // Never act on rows hidden by search, newly restored, or now busy.
        let eligible = |id| state.thread_work(id) == (0, 0) && !self.view.working_in(id);
        let eligible_ids: BTreeSet<_> = chats.iter().copied().filter(|&id| eligible(id)).collect();
        let before = archive.selected.len();
        archive.selected.retain(|id| eligible_ids.contains(id));
        if before != archive.selected.len() || before == 0 {
            archive.confirm = false;
        }
        if !chats.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .small_button("Select idle chats")
                    .on_hover_text(
                        "Select matching archived chats without active work or schedules",
                    )
                    .clicked()
                {
                    archive.selected = eligible_ids.clone();
                    archive.confirm = false;
                }
                if !archive.selected.is_empty() {
                    let count = archive.selected.len();
                    ui.strong(format!("{count} selected"));
                    if ui.small_button("Clear").clicked() {
                        archive.selected.clear();
                        archive.confirm = false;
                    }
                    if ui.small_button("Restore selected").clicked() {
                        for &id in &archive.selected {
                            thread_view::action(&self.tx, id, Action::Archive(false));
                        }
                        archive.selected.clear();
                        archive.confirm = false;
                    }
                    if ui.small_button("Delete selected…").clicked() {
                        archive.everywhere = false;
                        archive.confirm = true;
                    }
                }
            });
        }
        if archive.confirm {
            egui::Frame::group(ui.style()).show(ui,|ui|{
                ui.strong(format!("Permanently delete {} selected chats?",archive.selected.len()));
                ui.label("Saved files and earlier encrypted revisions stay on disk.");
                let scope=if archive.selected.iter().all(|&id|state.delete_scope(id)==crate::threads::DeleteScope::Origin) {
                    crate::threads::DeleteScope::Origin
                } else if archive.selected.len()==1 {
                    state.delete_scope(*archive.selected.first().unwrap())
                } else {
                    ui.weak("To delete everywhere, select only chats originally synced from this device.");
                    crate::threads::DeleteScope::Local
                };
                thread_view::deletion_scope(ui,scope,&mut archive.everywhere);
                ui.horizontal_wrapped(|ui|{
                    if ui.button("Cancel").clicked(){archive.confirm=false;}
                    let label=if archive.everywhere {"Delete on all devices"} else {"Delete chats"};
                    if ui.button(egui::RichText::new(label).color(ui.visuals().error_fg_color)).clicked(){
                        cleanup=Some(std::mem::take(&mut archive.selected));
                        archive.confirm=false;
                    }
                });
            });
        }
        egui::ScrollArea::vertical().id_salt("archive-items").show(ui,|ui|{
            ui.set_width(ui.available_width());
            let mut found=false;
            for (path,ids) in &entries.projects {
                let name=project_name(path);
                let folder=display_path(path);
                let folder_match=matches(&name)||matches(&folder);
                if !folder_match && !ids.iter().any(|&id|matches(title(id))){continue;}
                if !found {
                    ui.heading("Projects");
                    ui.weak("Hidden on this device. Files, sync and each chat’s archive status stay unchanged.");
                }
                found=true;
                ui.push_id(path,|ui|{
                    ui.separator();
                    ui.strong(&name);
                    ui.add(egui::Label::new(&folder).truncate()).on_hover_text(&folder);
                    ui.horizontal_wrapped(|ui|{
                        for (label,choice) in [("Open",ProjectMenu::Open),("Restore project",ProjectMenu::Archive),("Delete project…",ProjectMenu::Delete)] {
                            if ui.button(label).clicked(){project_action=Some((path.clone(),choice));}
                        }
                    });
                    if !ids.is_empty(){
                        egui::CollapsingHeader::new(format!("Conversations · {}",ids.len()))
                        .id_salt(("contents",!folder_match)).default_open(!folder_match).show(ui,|ui|{
                            for &id in ids{
                                if (folder_match||matches(title(id))) && ui.link(title(id)).clicked(){open=Some(id);}
                            }
                        });
                    }
                });
            }
            if !chats.is_empty(){
                found=true;
                ui.add_space(10.);
                ui.heading(format!("Archived chats · {}",chats.len()));
                ui.weak("Restoring a chat keeps its project’s archive setting.");
            }
            for id in chats {
                ui.push_id(id,|ui|{
                    ui.separator();
                    let (t,_)=state.thread_data(id).unwrap();
                    ui.horizontal(|ui|{
                        let mut selected=archive.selected.contains(&id);
                        if ui.add_enabled(eligible_ids.contains(&id),egui::Checkbox::without_text(&mut selected))
                            .on_hover_text("Select for cleanup").on_disabled_hover_text("Has active work or schedules").changed(){
                            archive.confirm=false;
                            if selected{archive.selected.insert(id);}else{archive.selected.remove(&id);}
                        }
                        if ui.add(egui::Button::new(title(id)).frame(false).truncate()).on_hover_text(title(id)).clicked(){open=Some(id);}
                    });
                    ui.horizontal_wrapped(|ui|{
                        if ui.small_button("Restore").clicked(){
                            archive.confirm=false;
                            thread_view::action(&self.tx,id,Action::Archive(false));
                        }
                        if ui.add_enabled(eligible_ids.contains(&id),egui::Button::new("Delete…").small()).clicked(){
                            archive.selected=BTreeSet::from([id]);
                            archive.everywhere=false;
                            archive.confirm=true;
                            ui.ctx().request_repaint();
                        }
                        ui.weak(format!("#{id}"));
                        if let Some(path)=&t.project{ui.weak(project_name(path));}
                    });
                });
            }
            if !found{ui.weak("No matching projects or chats.");}
        });
        if let Some(ids) = cleanup {
            let cmd = if self.archive.everywhere {
                "/archive-cleanup-everywhere"
            } else {
                "/archive-cleanup"
            };
            self.send(format!("{cmd} {}", serde_json::json!(ids)));
        } else if let Some((path, choice)) = project_action {
            if matches!(choice, ProjectMenu::Archive) {
                self.set_project_archive(&path, false);
            } else {
                self.project_menu(&path, choice);
            }
        } else if let Some(id) = open {
            self.open_conversation(id);
        }
    }
}
