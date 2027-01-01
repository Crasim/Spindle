use super::*;
use crate::state::{HelperRun, HelperStatus, State};
use std::collections::HashMap;

mod replies;
mod sections;
#[cfg(test)]
mod tests;
pub(super) use replies::Quote;

// A trailing disclosure keeps the beginning of every sibling title aligned.
pub(super) fn toggle(ui: &mut egui::Ui, chat: u64, runs: &[HelperRun], open_by_default: bool) -> bool {
    if runs.is_empty() {
        return false;
    }
    // The menu can appear between pointer-down and pointer-up. Use a stable
    // target even when the number of earlier widgets in the row changes.
    let (_, rect) = ui.allocate_space(egui::vec2(20., 30.));
    let response = ui.interact(rect, ui.make_persistent_id(("toggle-helpers", chat)), egui::Sense::click());
    // A compact sidebar should never hide the task list on the project page.
    let id = ui.make_persistent_id(("nested-subagents", chat));
    let mut expanded = ui.data(|data| data.get_temp::<bool>(id).unwrap_or(open_by_default));
    let hint = if expanded {
        "Collapse subagents"
    } else {
        "Show subagents"
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, hint));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        if expanded { "▾" } else { "▸" },
        egui::FontId::proportional(15.),
        if response.hovered() || response.has_focus() {
            accent()
        } else {
            muted()
        },
    );
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
    {
        expanded = !expanded;
        ui.data_mut(|data| data.insert_temp(id, expanded));
    }
    expanded
}

pub(super) fn children(
    ui: &mut egui::Ui,
    chat: u64,
    runs: &[HelperRun],
    selection: Option<&(u64, String)>,
    tasks: bool,
) -> Option<String> {
    let active = selection
        .filter(|(owner, _)| *owner == chat)
        .map(|(_, key)| key.as_str());
    let mut picked = None;
    ui.indent(("subagents", chat), |ui| {
        for group in conversations(runs) {
            if group
                .conversation_row(ui, active == Some(group.first.conversation_id()), tasks)
                .clicked()
            {
                picked = Some(group.first.conversation_id().to_owned());
            }
        }
    });
    picked
}

impl Desktop {
    pub(super) fn open_subagent(&mut self, chat: u64, key: String) {
        self.navigate_to(Page::Subagent);
        self.overview = None;
        if matches!(
            self.reader.tab,
            side_tabs::Tab::Helpers | side_tabs::Tab::Plan
        ) {
            self.close_reader();
        }
        self.main_helper = Some((chat, key));
        if chat != self.view.state.chat_id {
            self.send(format!("/open {chat}"));
        }
    }

    pub(super) fn subagent_page(&mut self, ui: &mut egui::Ui) {
        let Some((owner, _)) = self.main_helper.as_ref() else {
            self.page = Page::Chat;
            return;
        };
        let owner = *owner;
        let state = &self.view.state;
        let data = state.thread_data(owner);
        let project = data.filter(|(t, _)| t.project_lead).and_then(|(t, _)| t.project.as_deref());
        let (parent, tasks) = ui.horizontal_wrapped(|ui| {
            let parent = ui.button(if project.is_some() { "← Main thread" } else { "← Parent chat" });
            let tasks = project.filter(|_| ui.button("All project tasks").clicked());
            (parent.clicked(), tasks.map(Path::to_owned))
        }).inner;
        if parent {
            self.navigate_to(Page::Chat);
            return;
        }
        if let Some(path) = tasks {
            self.open_project(&path);
            return;
        }
        let Some((thread, history)) = data else {
            ui.weak("The parent conversation is unavailable.");
            return;
        };
        ui.add(egui::Label::new(Text::new(thread.label(history)).weak()).truncate());
        match viewer(ui, state, &mut self.main_helper, true) {
            Some(side_tabs::Pick::HelperGlyph { id, badge }) => {
                self.send(format!(
                    "/helper-glyph {owner} {id} {} {}",
                    badge.shape, badge.color
                ));
            }
            Some(side_tabs::Pick::ReplyToHelper { owner, run }) => {
                self.reply_to_helper(ui.ctx(), owner, &run)
            }
            _ => {}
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
        let group = by_id
            .entry(run.conversation_id())
            .or_insert_with(|| Conversation {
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
        self.conversation_row(ui, false, false)
    }

    fn preview(&self) -> Option<String> {
        self.latest
            .result
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| {
                if let Some(info) = line
                    .strip_prefix("```")
                    .or_else(|| line.strip_prefix("~~~"))
                {
                    if let Some(file) = reader::code_filename(info) {
                        return format!("File · {}", file.chars().take(160).collect::<String>());
                    }
                    return if info.trim() == "spindle-tool" {
                        "Tool request"
                    } else {
                        "Code reply"
                    }
                    .to_owned();
                }
                let title = line.trim_start_matches(['#', '*', ' ']);
                format!("Reply · {}", title.chars().take(160).collect::<String>())
            })
    }

    fn conversation_row(&self, ui: &mut egui::Ui, selected: bool, task: bool) -> egui::Response {
        let status = self.latest.status_label();
        let title = self.title();
        let label = format!("{} · {status} · {title}", self.name);
        // Task names stay readable even in the narrow Projects sidebar.
        let preview = if task {
            Some(format!("{status} · {}", self.name))
        } else {
            self.preview()
        };
        let response = ui
            .push_id(self.first.conversation_id(), |ui| {
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(
                        ui.available_width(),
                        if preview.is_some() { 45. } else { 30. },
                    ),
                    egui::Sense::click(),
                );
                if selected || response.hovered() || response.has_focus() {
                    ui.painter()
                        .rect_filled(rect, 6, if selected { highlight() } else { hover() });
                }
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.shrink2(egui::vec2(5., 0.)))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                helper_badges::symbol(&mut row, self.first.glyph());
                row.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.;
                    ui.add(egui::Label::new(if task { title } else { &label }).truncate().selectable(false));
                    if let Some(text) = preview {
                        ui.add(
                            egui::Label::new(egui::RichText::new(text).weak().small())
                                .truncate()
                                .selectable(false),
                        );
                    }
                });
                response
            })
            .inner
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "Open {}’s conversation\n{} · {title}",
                self.name,
                crate::providers::route(&self.first.model).1
            ));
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
                egui::CollapsingHeader::new(format!(
                    "Swarm · {}",
                    crate::providers::route(&member.coordinator).1
                ))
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

fn reply(ui: &mut egui::Ui, run: &HelperRun, outline: &mut sections::Outline, turn: usize) -> bool {
    if run.result.trim().is_empty() {
        ui.weak("No reply was recorded for this run.");
        return false;
    }
    let (text, call) = crate::tools::extract(&run.result);
    if let Some(Ok(envelope)) = call {
        if !text.trim().is_empty() {
            outline.body(ui, turn, &text);
        }
        egui::CollapsingHeader::new(envelope.call.summary())
            .id_salt("tool-request")
            .show(ui, |ui| {
                if let Ok(raw) = serde_json::to_string(&envelope.call) {
                    tool_activity::request_payload(ui, &raw);
                }
            });
        !text.trim().is_empty()
    } else {
        outline.body(ui, turn, &run.result);
        call.is_none()
    }
}

pub(super) fn panel(
    ui: &mut egui::Ui,
    state: &State,
    selected: &mut Option<(u64, String)>,
) -> Option<side_tabs::Pick> {
    viewer(ui, state, selected, false)
}

fn viewer(
    ui: &mut egui::Ui,
    state: &State,
    selected: &mut Option<(u64, String)>,
    main: bool,
) -> Option<side_tabs::Pick> {
    // Render the chosen parent's transcript even while its /open reply is in flight.
    // A Summary panel always follows the active chat.
    let chat = if main {
        selected.as_ref()?.0
    } else {
        state.chat_id
    };
    let (thread, _) = state.thread_data(chat)?;
    let key = selected
        .as_ref()
        .filter(|(owner, _)| *owner == chat)
        .map(|(_, key)| key.as_str());
    let mut runs: Vec<_> = thread
        .helper_runs
        .iter()
        .filter(|r| Some(r.conversation_id()) == key)
        .collect();
    runs.sort_by(|a, b| order(a).cmp(&order(b)));
    let Some(&first) = runs.first() else {
        if main {
            ui.weak("This subagent conversation is unavailable.");
            return None;
        }
        *selected = None;
        ui.strong("Subagents");
        egui::ScrollArea::vertical()
            .id_salt(("helper-index", chat))
            .show(ui, |ui| {
                if let Some(key) = roster(ui, &conversations(&thread.helper_runs)) {
                    *selected = Some((chat, key));
                }
            });
        return None;
    };
    let mut back = false;
    let names = HelperRun::names(&thread.helper_runs);
    let name = &names[first.conversation_id()];
    let mut badge = first.glyph();
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        back = !main
            && ui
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
    let single = runs.len() == 1;
    let latest = *runs.last().unwrap();
    let live = latest.status == HelperStatus::Running;
    let scope = ui.make_persistent_id(("helper-transcript", main, chat, first.conversation_id()));
    let mut menu = None;
    ui.horizontal_wrapped(|ui| {
        ui.weak(state.model_label(&latest.model));
        if !single {
            ui.small(format!("{} turns", runs.len()));
        }
        menu = Some(
            ui.small_button("Sections")
                .on_hover_text("Jump to a turn, heading or file"),
        );
        if first.trust.is_some() || first.swarm.is_some() {
            ui.menu_button("Details", |ui| {
                if let Some(s) = &first.swarm {
                    ui.label(format!(
                        "{} · Coordinator {}",
                        s.role,
                        state.model_label(&s.coordinator)
                    ));
                }
                if let Some(trust) = &first.trust {
                    ui.label(format!(
                        "{} trust · Called by {}",
                        trust.level,
                        state.model_label(&trust.caller)
                    ));
                }
            });
        }
    });
    ui.separator();
    sections::transcript(ui, scope, live, menu, |ui, outline| {
        for (index, run) in runs.iter().enumerate() {
            let turn = index + 1;
            ui.push_id(&run.id, |ui| {
                if index > 0 {
                    ui.separator();
                }
                let input_label = if run.tool_input {
                    "Tool result"
                } else {
                    "Assignment"
                };
                let preview = if run.tool_input {
                    input_label.to_string()
                } else {
                    format!(
                        "Assignment · {}",
                        run.assignment.lines().next().unwrap_or_default()
                    )
                };
                outline.mark(turn, ui.cursor().top(), &preview);
                if !single {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!("Turn {turn}"));
                        if run.needs_lead() || run.status == HelperStatus::Failed {
                            ui.colored_label(ui.visuals().warn_fg_color, run.status_label());
                        } else {
                            ui.weak(run.status_label());
                        }
                        ui.small(crate::automation::local_time(run.started));
                        if run.model != latest.model {
                            ui.weak(state.model_label(&run.model));
                        }
                    });
                }
                if run.tool_input {
                    egui::CollapsingHeader::new("Tool result")
                        .id_salt("input")
                        .show(ui, |ui| {
                            tool_activity::standalone_result(ui, &run.assignment);
                        });
                } else if single && !live && !main {
                    egui::CollapsingHeader::new(input_label)
                        .id_salt("input")
                        .show(ui, |ui| {
                            reader::markdown(ui, &run.assignment, false);
                        });
                } else {
                    ui.weak(input_label)
                        .on_hover_text(crate::automation::local_time(run.started));
                    reader::markdown(ui, &run.assignment, false);
                }
                ui.add_space(6.);
                if let Some(choice) = &run.cli_model {
                    let choice = if choice == "default" {
                        "CLI default"
                    } else {
                        choice.as_str()
                    };
                    ui.weak(format!("Requested model · {choice}"));
                }
                if let Some(model) = &run.reported_model {
                    ui.weak(format!("Reported model · {model}"));
                }
                if !run.work_log.is_empty() {
                    egui::CollapsingHeader::new(format!("Work log · {}", run.work_log.len()))
                        .id_salt("work-log")
                        .show(ui, |ui| {
                            for entry in &run.work_log {
                                ui.label(entry);
                            }
                        });
                }
                let reply_label = if run.status == HelperStatus::Completed && !run.needs_lead() {
                    "Reply"
                } else {
                    run.status_label()
                };
                outline.mark(turn, ui.cursor().top(), reply_label);
                ui.strong(if single && !live { "Reply" } else { name });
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
                        outline.body(ui, turn, &preview);
                    }
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(120));
                } else {
                    let can_quote = reply(ui, run, outline, turn);
                    if let Some(reason) = &run.verification {
                        ui.weak("Accepted by lead");
                        reader::markdown(ui, reason, false);
                    }
                    if can_quote
                        && ui
                            .add_enabled(
                                chat == state.chat_id,
                                egui::Button::new("Reply in parent").small(),
                            )
                            .on_hover_text(
                                "Quote this reply in the parent chat. Review it before sending.",
                            )
                            .clicked()
                    {
                        pick = Some(side_tabs::Pick::ReplyToHelper {
                            owner: chat,
                            run: run.id.clone(),
                        });
                    }
                }
                ui.add_space(10.);
            });
        }
    });
    pick
}
