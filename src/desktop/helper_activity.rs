use super::*;
use crate::state::{HelperRun, HelperStatus, State};
use std::collections::HashMap;

// Both lists open the same helper conversation. Receipts stay owned by the
// parent chat, including while new tool steps arrive or the chat syncs.
pub(super) fn toggle(ui: &mut egui::Ui, chat: u64, runs: &[HelperRun]) -> bool {
    if runs.is_empty() { return false; }
    let id = egui::Id::new(("nested-subagents", chat));
    let mut expanded = ui.data(|data| data.get_temp::<bool>(id).unwrap_or(false));
    let button = egui::Button::new(if expanded { "▾" } else { "▸" })
        .frame(false).min_size(egui::vec2(24., 30.));
    if ui.add(button).on_hover_text(if expanded { "Collapse subagents" } else { "Show subagents" }).clicked() {
        expanded = !expanded;
        ui.data_mut(|data| data.insert_temp(id, expanded));
    }
    expanded
}

pub(super) fn children(ui: &mut egui::Ui, chat: u64, runs: &[HelperRun]) -> Option<String> {
    let mut picked = None;
    ui.indent(("subagents", chat), |ui| {
        for group in conversations(runs) {
            if group.row(ui).clicked() {
                picked = Some(group.first.conversation_id().to_owned());
            }
        }
    });
    picked
}

impl Desktop {
    pub(super) fn open_subagent(&mut self, chat: u64, key: String) {
        self.drawer = false;
        self.page = Page::Chat;
        self.overview = None;
        self.pending_helper = None;
        if chat == self.view.state.chat_id {
            self.reader.open_helper(chat, key);
        } else {
            self.send(format!("/open {chat}"));
            self.pending_helper = Some((chat, key));
        }
    }
}

pub(super) struct Conversation<'a> {
    name: String,
    pub first: &'a HelperRun,
    pub latest: &'a HelperRun,
}

fn order(run: &HelperRun) -> (usize, i64, u64, &str) {
    run.order()
}

// Workers may share both a model and a task number. Only an explicit conversation
// ID joins tool continuations. Older receipts remain individually accessible.
pub(super) fn conversations(runs: &[HelperRun]) -> Vec<Conversation<'_>> {
    let mut by_id = HashMap::new();
    let mut names = HelperRun::names(runs);
    for run in runs {
        let group = by_id.entry(run.conversation_id()).or_insert_with(|| Conversation {
            name: names.remove(run.conversation_id()).unwrap(),
            first: run,
            latest: run,
        });
        if order(run) < order(group.first) {
            group.first = run;
        }
        if order(run) > order(group.latest) {
            group.latest = run;
        }
    }
    let mut groups: Vec<_> = by_id.into_values().collect();
    groups.sort_by(|a, b| order(a.latest).cmp(&order(b.latest)));
    groups
}

impl Conversation<'_> {
    fn title(&self) -> &str {
        self.first
            .swarm
            .as_ref()
            .map(|member| member.role.as_str())
            .or_else(|| {
                self.first
                    .assignment
                    .lines()
                    .map(str::trim)
                    .find(|s| !s.is_empty())
            })
            .unwrap_or(crate::providers::route(&self.first.model).1)
    }

    pub fn row(&self, ui: &mut egui::Ui) -> egui::Response {
        let status = self.latest.status_label();
        let title = self.title();
        let label = format!("{} · {status} · {title}", self.name);
        let preview = self.latest.result.lines().map(str::trim).find(|line| !line.is_empty())
            .map(|line| format!("Reply · {}", line.trim_start_matches('#').trim_start().chars().take(160).collect::<String>()));
        let response = ui
            .push_id(self.first.conversation_id(), |ui| {
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), if preview.is_some() { 45. } else { 30. }), egui::Sense::click(),
                );
                if response.hovered() || response.has_focus() {
                    ui.painter().rect_filled(rect, 6, hover());
                }
                let mut row = ui.new_child(egui::UiBuilder::new()
                    .max_rect(rect.shrink2(egui::vec2(5., 0.)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)));
                helper_badges::symbol(&mut row, self.first.glyph());
                row.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.;
                    ui.add(egui::Label::new(&label).truncate().selectable(false));
                    if let Some(text) = preview {
                        ui.add(egui::Label::new(egui::RichText::new(text).weak().small()).truncate().selectable(false));
                    }
                });
                response
            })
            .inner
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("Open {}’s conversation\n{} · {title}", self.name, crate::providers::route(&self.first.model).1));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
        response
    }
}

fn roster(ui: &mut egui::Ui, groups: &[Conversation<'_>]) -> Option<String> {
    let mut swarms = HashMap::<&str, Vec<&Conversation<'_>>>::new();
    for group in groups {
        if let Some(member) = &group.first.swarm {
            swarms.entry(&member.id).or_default().push(group);
        }
    }
    let mut selected = None;
    let mut entry = |ui: &mut egui::Ui, group: &Conversation<'_>| {
        if group.row(ui).clicked() {
            selected = Some(group.first.conversation_id().to_owned());
        }
    };
    for group in groups.iter().rev() {
        if let Some(member) = &group.first.swarm {
            if let Some(workers) = swarms.remove(member.id.as_str()) {
                egui::CollapsingHeader::new(format!("Swarm · {}", crate::providers::route(&member.coordinator).1))
                    .id_salt(&member.id)
                    .default_open(true)
                    .show(ui, |ui| {
                        for worker in workers {
                            entry(ui, worker);
                        }
                    });
            }
        } else {
            entry(ui, group);
        }
    }
    selected
}

pub(super) fn show(ui: &mut egui::Ui, chat: u64, runs: &[HelperRun]) -> Option<String> {
    if runs.is_empty() {
        return None;
    }
    let groups = conversations(runs);
    let running = groups
        .iter()
        .filter(|g| g.latest.status == HelperStatus::Running)
        .count();
    let title = if running > 0 {
        format!("Helper activity · {running} running")
    } else {
        format!("Helper activity · {}", groups.len())
    };
    let mut selected = None;
    egui::CollapsingHeader::new(title)
        .id_salt(("helper-activity", chat))
        .default_open(true)
        .show_unindented(ui, |ui| {
            // The overview already bounds the roster and owns vertical swipes.
            selected = roster(ui, &groups);
        });
    selected
}

fn reply(ui: &mut egui::Ui, run: &HelperRun) {
    if run.result.trim().is_empty() {
        ui.weak("No reply was recorded for this run.");
    } else if run.conversation.is_some()
        && let (text, Some(Ok(envelope))) = crate::tools::extract(&run.result)
    {
        if !text.is_empty() {
            reader::markdown(ui, &text, false);
        }
        egui::CollapsingHeader::new(envelope.call.summary())
            .id_salt("tool-request")
            .show(ui, |ui| {
                if let Ok(raw) = serde_json::to_string(&envelope.call) {
                    tool_activity::request_payload(ui, &raw);
                }
            });
    } else {
        reader::markdown(ui, &run.result, false);
    }
}

pub(super) fn panel(
    ui: &mut egui::Ui,
    state: &State,
    selected: &mut Option<(u64, String)>,
) -> Option<side_tabs::Pick> {
    let chat = state.chat_id;
    let key = selected
        .as_ref()
        .filter(|(owner, _)| *owner == chat)
        .map(|(_, key)| key.as_str());
    let mut runs: Vec<_> = state
        .thread
        .helper_runs
        .iter()
        .filter(|r| Some(r.conversation_id()) == key)
        .collect();
    runs.sort_by(|a, b| order(a).cmp(&order(b)));
    let Some(&first) = runs.first() else {
        *selected = None;
        ui.strong("Subagents");
        egui::ScrollArea::vertical()
            .id_salt(("helper-index", chat))
            .show(ui, |ui| {
                if let Some(key) = roster(ui, &conversations(&state.thread.helper_runs)) {
                    *selected = Some((chat, key));
                }
            });
        return None;
    };
    let mut back = false;
    let names = HelperRun::names(&state.thread.helper_runs);
    let name = &names[first.conversation_id()];
    let mut badge = first.glyph();
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        back = ui
            .small_button("‹")
            .on_hover_text("Back to subagents")
            .clicked();
        if helper_badges::picker(ui, &mut badge) {
            pick = Some(side_tabs::Pick::HelperGlyph {
                id: first.id.clone(),
                badge,
            });
        }
        ui.strong(name);
        let latest = runs.last().unwrap();
        let status = ui.weak(latest.status_label());
        if let Some(end) = latest.finished {
            status.on_hover_text(format!("Finished {}", crate::automation::local_time(end)));
        }
    });
    if back {
        *selected = None;
        return None;
    }
    ui.weak(state.model_label(&first.model));
    if let Some(s) = &first.swarm {
        ui.weak(format!("{} · Coordinator {}", s.role, state.model_label(&s.coordinator)));
    }
    if let Some(trust) = &first.trust {
        ui.weak(format!(
            "{} trust · Called by {}",
            trust.level, state.model_label(&trust.caller)
        ));
    }
    ui.separator();
    let single_finished = runs.len() == 1 && first.status != HelperStatus::Running;
    egui::ScrollArea::vertical()
        .id_salt(("helper-transcript", chat, first.conversation_id()))
        .auto_shrink([false, false])
        .stick_to_bottom(!single_finished)
        .show(ui, |ui| {
            for run in runs {
                ui.push_id(&run.id, |ui| {
                    let input_label = if run.tool_input { "Tool result" } else { "Assignment" };
                    let input = |ui: &mut egui::Ui| {
                        if run.tool_input {
                            tool_activity::standalone_result(ui, &run.assignment);
                        } else {
                            reader::markdown(ui, &run.assignment, false);
                        }
                    };
                    if single_finished {
                        egui::CollapsingHeader::new(input_label).id_salt("input").show(ui, input);
                    } else {
                        ui.weak(input_label).on_hover_text(crate::automation::local_time(run.started));
                        input(ui);
                    }
                    ui.add_space(8.);
                    if let Some(choice) = &run.cli_model {
                        let choice = if choice == "default" { "CLI default" } else { choice.as_str() };
                        ui.weak(format!("Requested model · {choice}"));
                    }
                    if let Some(model) = &run.reported_model { ui.weak(format!("Reported model · {model}")); }
                    if !run.work_log.is_empty() {
                        egui::CollapsingHeader::new(format!("Work log · {}", run.work_log.len()))
                            .id_salt("work-log").show(ui, |ui| {
                                for entry in &run.work_log { ui.label(entry); }
                            });
                    }
                    ui.strong(if single_finished { "Reply" } else { name });
                    if run.status == HelperStatus::Running {
                        let preview = state
                            .helper_previews
                            .get(&run.id)
                            .map(|receiver| {
                                crate::engine::helper_activity::public_text(&receiver.borrow().text)
                            })
                            .unwrap_or_default();
                        if preview.is_empty() {
                            ui.spinner();
                        } else {
                            reader::markdown(ui, &preview, false);
                        }
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(120));
                    } else {
                        reply(ui, run);
                        if let Some(reason) = &run.verification {
                            ui.weak("Accepted by lead");
                            reader::markdown(ui, reason, false);
                        }
                    }
                    ui.add_space(12.);
                });
            }
        });
    pick
}
