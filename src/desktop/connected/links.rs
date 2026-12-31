use super::{Action, Library, Session, Tx, egui, issue, label};
use crate::projects::{Project, display_path};
use std::collections::{BTreeMap, BTreeSet};

const HELP: &str = "Group chats from this folder across connected apps on this device. Files, permissions and sync settings stay separate.";

pub(super) fn picker(ui: &mut egui::Ui, lib: &Library, row: &Session, recent: &[Project], tx: &Tx) {
    let Some(folder) = row.folder_key() else {
        return;
    };
    let linked = lib.linked_project(row);
    ui.menu_button(
        linked.map_or_else(
            || "Link project…".to_owned(),
            |p| format!("Linked · {}", p.name),
        ),
        |ui| {
            ui.set_max_width(380.);
            ui.label(&row.folder);
            ui.weak(HELP);
            if let Some(p) = linked {
                ui.small(display_path(&p.path));
                if ui.button("Unlink folder").clicked() {
                    issue(tx, Action::LinkProject(folder.clone(), None));
                    ui.close_menu();
                }
            }
            ui.separator();
            if recent.is_empty() {
                ui.weak("Create or open a Spindle project first.");
            }
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for p in recent {
                        if linked.is_some_and(|v| v.path == p.path) {
                            continue;
                        }
                        let name = if linked.is_some() {
                            format!("Relink to {}", p.name)
                        } else {
                            p.name.clone()
                        };
                        if ui
                            .button(format!("{}\n{}", name, display_path(&p.path)))
                            .clicked()
                        {
                            issue(
                                tx,
                                Action::LinkProject(folder.clone(), Some(p.path.clone())),
                            );
                            ui.close_menu();
                        }
                    }
                });
        },
    );
}

pub(in crate::desktop) fn project_links(
    ui: &mut egui::Ui,
    lib: &Library,
    project: &Project,
    tx: &Tx,
) -> Option<String> {
    if lib.index.entries.is_empty() && lib.project_links.is_empty() {
        return None;
    }
    let mut linked: Vec<_> = lib
        .index
        .entries
        .values()
        .filter(|s| {
            !s.archived
                && lib
                    .linked_project(s)
                    .is_some_and(|p| p.path == project.path)
        })
        .collect();
    let mut open = None;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("Connected chats · {}", linked.len()));
        ui.menu_button("Link folders…", |ui| {
            ui.set_max_width(420.);
            ui.weak(HELP);
            let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
            for s in lib.index.entries.values() {
                if let Some(folder) = s.folder_key() {
                    groups.entry(folder).or_default().insert(label(&s.kind));
                }
            }
            for (folder, p) in &lib.project_links {
                if p.path == project.path {
                    groups.entry(folder.clone()).or_default();
                }
            }
            if groups.is_empty() {
                ui.weak("Connect a local source in Connected chats first.");
            }
            egui::ScrollArea::vertical()
                .max_height(330.)
                .show(ui, |ui| {
                    for (folder, sources) in groups {
                        let target = lib.project_links.get(&folder);
                        let here = target.is_some_and(|p| p.path == project.path);
                        let action = match target {
                            Some(_) if here => "Unlink".to_owned(),
                            Some(p) => format!("Relink from {}", p.name),
                            None => "Link".to_owned(),
                        };
                        let names = sources.into_iter().collect::<Vec<_>>().join(", ");
                        if ui.button(format!("{action} · {names}\n{folder}")).clicked() {
                            issue(
                                tx,
                                Action::LinkProject(folder, (!here).then(|| project.path.clone())),
                            );
                            ui.close_menu();
                        }
                    }
                });
        });
    });
    if let Some(err) = &lib.error {
        ui.weak(err);
    }
    if !linked.is_empty() {
        linked.sort_by_key(|s| std::cmp::Reverse(s.updated));
        egui::ScrollArea::vertical()
            .id_salt(("linked-chats", &project.path))
            .max_height(200.)
            .show_rows(ui, 27., linked.len(), |ui, range| {
                for row in &linked[range] {
                    ui.horizontal(|ui| {
                        super::super::source_badge::Badge::connected(
                            row,
                            lib.permits_send(&row.key),
                        )
                        .show(ui);
                        if ui
                            .add_sized(
                                [ui.available_width(), 27.],
                                egui::Button::new(&row.title).frame(false).truncate(),
                            )
                            .on_hover_text(format!("{}\n{}", label(&row.kind), row.folder))
                            .clicked()
                        {
                            open = Some(row.key.clone());
                        }
                    });
                }
            });
    }
    open
}
