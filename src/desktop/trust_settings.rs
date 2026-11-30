//! Settings › Sandbox › Model trust: the trust levels, each model's level, project limits and
//! what blocked models tried. Also the chat bar that asks whether a chat's extra trust carries
//! over to a newly chosen model.

use super::*;
use crate::trust::{self, Capability, Permit};

/// A chat that trusted its model more asks, after a model switch, whether that carries over.
pub(super) fn switch_bar(ui: &mut egui::Ui, state: &crate::state::State) -> Option<String> {
    let bump = state.thread.trust_bump.as_ref()?;
    let new = bump.question.as_ref()?;
    let levels = &state.preferences.trust_levels;
    let raised = trust::find(levels, &bump.level).name;
    let own = trust::find(levels, &trust::model_level(state, new)).name;
    let mut choice = None;
    ui.add_space(10.);
    egui::Frame::new()
        .fill(raised_fill())
        .stroke(egui::Stroke::new(1.5_f32, accent()))
        .corner_radius(12)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(720.));
            ui.horizontal(|ui| {
                symbol(ui, Icon::Shield, accent());
                ui.label(Text::new("Keep this chat's extra trust?").strong().size(15.).color(ink()));
            });
            ui.label(format!(
                "This chat trusted {} as {raised}. You switched to {}, whose own level is {own}. Until you choose, {} uses {own}.",
                route(&bump.model).1, route(new).1, route(new).1
            ));
            ui.horizontal_wrapped(|ui| {
                if ui.button(format!("Keep {raised} for {}", route(new).1)).clicked() {
                    choice = Some("/trust keep".into());
                }
                if ui.button(format!("Use {own}")).clicked() {
                    choice = Some("/trust revert".into());
                }
            });
        });
    choice
}

fn raised_fill() -> egui::Color32 {
    raised()
}

fn mark(permit: Permit) -> &'static str {
    match permit {
        Permit::Deny => "—",
        Permit::Ask => "Ask",
        Permit::Chat => "Chat",
        Permit::Allow => "✓",
    }
}

fn next(permit: Permit) -> Permit {
    let at = Permit::ALL.iter().position(|p| *p == permit).unwrap_or(0);
    Permit::ALL[(at + 1) % Permit::ALL.len()]
}

fn lines(patterns: &[String]) -> String {
    patterns.join("\n")
}

fn patterns(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).take(200).collect()
}

impl Desktop {
    pub(super) fn trust_settings(&mut self, ui: &mut egui::Ui) {
        let state = &self.view.state;
        let mut prefs = state.preferences.clone();
        let mut changed = false;
        let mut commands: Vec<String> = Vec::new();
        let levels = trust::all(&prefs.trust_levels);
        let edit_id = egui::Id::new("trust-edit-level");
        let mut editing: Option<String> = ui.data(|d| d.get_temp(edit_id));
        egui::Frame::new().fill(panel()).inner_margin(16).corner_radius(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                symbol(ui, Icon::Shield, accent());
                ui.label(Text::new("Model trust").size(19.).strong());
            });
            ui.label("Each model has a trust level that decides what it may do on this device without asking. New models start Untrusted: they can chat, and anything else they try is blocked and listed below so you can check it.");
            ui.weak("Sending messages or changing accounts always asks. Models can never change trust levels or Spindle's permissions.");
            ui.add_space(10.);
            // The levels side by side. Built-in levels are fixed; click a cell of your own level
            // to change it.
            egui::ScrollArea::horizontal().id_salt("trust-grid").show(ui, |ui| {
                egui::Grid::new("trust-levels").striped(true).spacing([14., 6.]).show(ui, |ui| {
                    ui.label(Text::new("Capability").strong());
                    for level in &levels {
                        let label = ui.add(egui::Label::new(Text::new(&level.name).strong()).sense(egui::Sense::click()))
                            .on_hover_text(level.describe());
                        if !level.builtin() && label.clicked() {
                            editing = Some(level.id.clone());
                        }
                    }
                    ui.end_row();
                    for capability in Capability::ALL {
                        let unavailable = capability.unavailable();
                        let row = ui.label(capability.label());
                        if let Some(note) = unavailable {
                            row.on_hover_text(note);
                        }
                        for level in &levels {
                            let permit = level.permits.get(&capability).copied().unwrap_or(Permit::Deny);
                            let text = Text::new(mark(permit)).color(match permit {
                                Permit::Allow => accent(),
                                Permit::Deny => muted(),
                                _ => ink(),
                            });
                            if unavailable.is_some() {
                                ui.add_enabled(false, egui::Label::new(text));
                            } else if level.builtin() {
                                ui.label(text).on_hover_text(permit.label());
                            } else if ui.add(egui::Button::new(text).small()).on_hover_text(format!("{} · click to change", permit.label())).clicked()
                                && let Some(custom) = prefs.trust_levels.iter_mut().find(|l| l.id == level.id)
                            {
                                custom.permits.insert(capability, next(permit));
                                changed = true;
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            ui.weak("✓ Allowed · Chat: ask once per chat · Ask: ask first · — Not allowed");
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                crate::widgets::InlineChoice::from_id_salt("trust-new-level")
                    .selected_text("New level from…")
                    .show_ui(ui, |ui| {
                        for source in &levels {
                            if ui.selectable_label(false, &source.name).clicked() {
                                let n = (1..).find(|n| !levels.iter().any(|l| l.id == format!("custom-{n}"))).unwrap_or(1);
                                let mut copy = source.clone();
                                copy.id = format!("custom-{n}");
                                copy.name = format!("{} (custom)", source.name);
                                prefs.trust_levels.push(copy);
                                editing = Some(format!("custom-{n}"));
                                changed = true;
                            }
                        }
                    });
                let custom: Vec<_> = prefs.trust_levels.iter().map(|l| (l.id.clone(), l.name.clone())).collect();
                if !custom.is_empty() {
                    let shown = editing.as_ref().and_then(|id| custom.iter().find(|(i, _)| i == id)).map_or("Edit a level…".to_owned(), |(_, n)| format!("Editing {n}"));
                    crate::widgets::InlineChoice::from_id_salt("trust-edit-pick")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for (id, name) in &custom {
                                if ui.selectable_label(editing.as_ref() == Some(id), name).clicked() {
                                    editing = Some(id.clone());
                                }
                            }
                        });
                }
            });
            if let Some(id) = editing.clone()
                && let Some(at) = prefs.trust_levels.iter().position(|l| l.id == id)
            {
                ui.add_space(6.);
                let level = &mut prefs.trust_levels[at];
                ui.horizontal(|ui| {
                    ui.label("Name");
                    let mut name = level.name.clone();
                    if ui.add(egui::TextEdit::singleline(&mut name).desired_width(220.).char_limit(40)).changed() && !name.trim().is_empty() {
                        level.name = name;
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Ranks like");
                    crate::widgets::InlineChoice::from_id_salt("trust-based-on")
                        .selected_text(trust::find(&[], &level.based_on).name)
                        .show_ui(ui, |ui| {
                            for b in trust::builtins() {
                                if ui.selectable_label(level.based_on == b.id, &b.name).clicked() {
                                    level.based_on = b.id;
                                    changed = true;
                                }
                            }
                        });
                }).response.on_hover_text("Where this level sits between Untrusted and Full control: projects compare levels by this, and it sets how broad standing approvals may be.");
                ui.label(Text::new("Shell commands allowed without asking").strong());
                ui.weak("One pattern per line, * matches anything, e.g. git status* or Get-ChildItem*. Only single commands match: anything chained, piped or redirected still asks.");
                let allow_id = egui::Id::new(("trust-allow", &id));
                let mut allow: String = ui.data(|d| d.get_temp(allow_id)).unwrap_or_else(|| lines(&level.shell_allow));
                let response = ui.add(egui::TextEdit::multiline(&mut allow).desired_rows(3).desired_width(f32::INFINITY));
                if response.lost_focus() {
                    level.shell_allow = patterns(&allow);
                    changed = true;
                    ui.data_mut(|d| d.remove::<String>(allow_id));
                } else if response.changed() {
                    ui.data_mut(|d| d.insert_temp(allow_id, allow));
                }
                ui.label(Text::new("Shell commands never allowed").strong());
                let deny_id = egui::Id::new(("trust-deny", &id));
                let mut deny: String = ui.data(|d| d.get_temp(deny_id)).unwrap_or_else(|| lines(&level.shell_deny));
                let response = ui.add(egui::TextEdit::multiline(&mut deny).desired_rows(3).desired_width(f32::INFINITY).hint_text("*Remove-Item*-Recurse*"));
                if response.lost_focus() {
                    level.shell_deny = patterns(&deny);
                    changed = true;
                    ui.data_mut(|d| d.remove::<String>(deny_id));
                } else if response.changed() {
                    ui.data_mut(|d| d.insert_temp(deny_id, deny));
                }
                if ui.button("Delete this level").on_hover_text("Models using it become Untrusted").clicked() {
                    prefs.trust_levels.remove(at);
                    editing = None;
                    changed = true;
                }
            }
        });
        ui.add_space(12.);
        // Each model's level.
        let state = &self.view.state;
        let levels = trust::all(&prefs.trust_levels);
        egui::Frame::new().fill(panel()).inner_margin(16).corner_radius(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(Text::new("Models").size(16.).strong());
            ui.weak("A suggestion from the model's size is shown, but never applied for you.");
            let mut models = self.view.models.clone();
            models.extend(state.tuning.iter().filter(|(_, t)| t.trust_level.is_some()).map(|(m, _)| m.clone()));
            models.sort();
            models.dedup();
            for model in &models {
                let current = trust::model_level(state, model);
                let blocked = state.actions.iter().filter(|a| a.model == *model && a.decision.starts_with("Blocked")).count();
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Label::new(route(model).1).truncate()).on_hover_text(model);
                    crate::widgets::InlineChoice::from_id_salt(("trust-model", model))
                        .selected_text(trust::find(&prefs.trust_levels, &current).name)
                        .show_ui(ui, |ui| {
                            for level in &levels {
                                if ui.selectable_label(level.id == current, &level.name).on_hover_text(level.describe()).clicked() {
                                    commands.push(format!("/trust model {model} {}", level.id));
                                }
                            }
                        });
                    let suggested = match crate::policy::default_trust(model, None, crate::automation::now()) {
                        crate::policy::Trust::Restricted => "Low",
                        crate::policy::Trust::Standard => "Medium",
                        crate::policy::Trust::Trusted => "High",
                    };
                    ui.weak(format!("Suggested: {suggested}"));
                    if blocked > 0 {
                        ui.label(Text::new(format!("{blocked} blocked")).color(accent()))
                            .on_hover_text("Listed under What blocked models tried");
                    }
                });
            }
        });
        ui.add_space(12.);
        // Project limits, kept on this device.
        egui::Frame::new().fill(panel()).inner_margin(16).corner_radius(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(Text::new("Projects").size(16.).strong());
            ui.weak("Cap trust in a sensitive project, or raise it for a throwaway one. Applies to every model working in that project.");
            let mut projects: Vec<std::path::PathBuf> = state.chats.values().filter_map(|c| c.thread.project.clone())
                .chain(state.thread.project.clone())
                .chain(prefs.project_trust.keys().cloned())
                .collect();
            projects.sort();
            projects.dedup();
            if projects.is_empty() {
                ui.weak("No projects yet.");
            }
            for project in projects {
                let mut rule = prefs.project_trust.get(&project).cloned().unwrap_or_default();
                let before = rule.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Label::new(crate::projects::display_path(&project)).truncate());
                    for (label, slot) in [("At most", &mut rule.at_most), ("At least", &mut rule.at_least)] {
                        ui.weak(label);
                        crate::widgets::InlineChoice::from_id_salt((label, &project))
                            .selected_text(slot.as_deref().map_or("No limit".to_owned(), |id| trust::find(&prefs.trust_levels, id).name))
                            .show_ui(ui, |ui| {
                                if ui.selectable_label(slot.is_none(), "No limit").clicked() {
                                    *slot = None;
                                }
                                for level in &levels {
                                    if ui.selectable_label(slot.as_deref() == Some(&level.id), &level.name).clicked() {
                                        *slot = Some(level.id.clone());
                                    }
                                }
                            });
                    }
                });
                if rule != before {
                    if rule == Default::default() {
                        prefs.project_trust.remove(&project);
                    } else {
                        prefs.project_trust.insert(project, rule);
                    }
                    changed = true;
                }
            }
        });
        ui.add_space(12.);
        // What blocked models tried.
        egui::Frame::new().fill(panel()).inner_margin(16).corner_radius(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(Text::new("What blocked models tried").size(16.).strong());
            let blocked: Vec<_> = state.actions.iter().rev().filter(|a| a.decision.starts_with("Blocked")).take(50).collect();
            if blocked.is_empty() {
                ui.weak("Nothing yet. When a model tries something its level doesn't allow, it's recorded here.");
            }
            for record in blocked {
                egui::CollapsingHeader::new(format!("{} · {} · {}", route(&record.model).1, record.tool, record.summary))
                    .id_salt(("blocked", record.id))
                    .show(ui, |ui| {
                        ui.weak(crate::automation::local_time(record.time));
                        ui.weak(&record.decision);
                        if !record.outcome.is_empty() {
                            egui::Frame::new().fill(surface()).corner_radius(6).inner_margin(8).show(ui, |ui| {
                                egui::ScrollArea::vertical().max_height(200.).id_salt(("tried", record.id)).show(ui, |ui| {
                                    ui.add(egui::Label::new(Text::new(&record.outcome).monospace()).wrap());
                                });
                            });
                        }
                    });
            }
        });
        ui.add_space(12.);
        ui.data_mut(|d| match editing {
            Some(id) => d.insert_temp(edit_id, id),
            None => d.remove::<String>(edit_id),
        });
        for command in commands {
            self.send(command);
        }
        if changed {
            self.send(format!("/preferences {}", serde_json::to_string(&prefs).unwrap()));
        }
    }
}
