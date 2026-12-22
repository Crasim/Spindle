//! Worklist draft and execution controls live with the chat on both platforms.
use super::*;
use crate::engine::worklist::{Phase, Plan, Step, Worklist};

#[derive(Default)]
pub(super) struct Panel {
    chat: Option<u64>,
    pub(super) open: bool,
    phase: Option<(Phase, bool)>,
    brief: String,
    count: usize,
    files: bool,
    editor: Option<Editor>,
    clarification: String,
    review: bool,
    inspect: Option<usize>,
    confirm_clear: bool,
}

struct Editor {
    shared: String,
    items: String,
    steps: Vec<Step>,
    omit: std::collections::BTreeSet<String>,
}

impl Editor {
    fn new(list: &Worklist) -> Self {
        let mut steps = list.plan.steps.clone();
        if steps.is_empty() {
            steps.push(Step::default());
        }
        Self {
            shared: list.plan.shared.clone(),
            omit: Default::default(),
            items: if list.files {
                String::new()
            } else {
                list.plan.items.join("\n")
            },
            steps,
        }
    }

    fn edit(&mut self, ui: &mut egui::Ui, w: &Worklist, review: &mut bool) -> Option<String> {
        ui.strong("What needs to be covered?");
        let count = if w.files {
            let selected = w.plan.items.len().saturating_sub(self.omit.len());
            ui.label(format!(
                "{} of {} files selected for audit",
                selected,
                w.plan.items.len()
            ));
            ui.collapsing("Included files", |ui| {
                ui.weak("Uncheck any files you want to keep out of this audit.");
                egui::ScrollArea::vertical()
                    .max_height(140.)
                    .id_salt("inventory")
                    .show_rows(
                        ui,
                        ui.spacing().interact_size.y,
                        w.plan.items.len(),
                        |ui, range| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            for i in range {
                                let name = &w.plan.items[i];
                                let mut included = !self.omit.contains(name);
                                if ui
                                    .checkbox(&mut included, name)
                                    .on_hover_text(name)
                                    .changed()
                                {
                                    if included {
                                        self.omit.remove(name);
                                    } else {
                                        self.omit.insert(name.clone());
                                    }
                                }
                            }
                        },
                    );
            });
            selected
        } else {
            ui.add(
                egui::TextEdit::multiline(&mut self.items)
                    .hint_text("One item per line")
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            self.items
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count()
        };
        ui.label("Shared requirements");
        ui.add(
            egui::TextEdit::multiline(&mut self.shared)
                .desired_rows(2)
                .hint_text("Constraints for every assignment")
                .desired_width(f32::INFINITY),
        );
        ui.strong("What should happen for each item?");
        ui.weak("Give each step one deliverable and a way to check it.");
        let mut remove = None;
        let mut up = None;
        let len = self.steps.len();
        for (i, step) in self.steps.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Step {}", i + 1));
                    if i > 0 && ui.small_button("Move up").clicked() {
                        up = Some(i);
                    }
                    if len > 1 && ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                ui.add(
                    egui::TextEdit::multiline(&mut step.task)
                        .desired_rows(1)
                        .hint_text("Assignment")
                        .desired_width(f32::INFINITY),
                );
                ui.add(
                    egui::TextEdit::multiline(&mut step.check)
                        .desired_rows(1)
                        .hint_text("Done when…")
                        .desired_width(f32::INFINITY),
                );
            });
        }
        if let Some(index) = remove {
            self.steps.remove(index);
        }
        if let Some(index) = up {
            self.steps.swap(index, index - 1);
        }
        if len < 64 && ui.button("+ Add step").clicked() {
            self.steps.push(Step::default());
        }
        ui.separator();
        ui.checkbox(review, "Review each result");
        if *review {
            ui.weak("The model checks each result in a fresh request. It can ask for one revision before pausing.");
        }
        let total = count * self.steps.len();
        ui.label(format!(
            "{} items × {} steps · at least {} model requests",
            count,
            self.steps.len(),
            total * if *review { 2 } else { 1 }
        ));
        ui.weak("Runs one assignment at a time. Tool calls and revisions can add requests. Your run and account limits apply.");
        let matches = w.expected.is_none_or(|n| count == n);
        if let Some(n) = w.expected.filter(|_| !matches) {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Expected {n} items. Check the list before starting."),
            );
        }
        let ready = count > 0
            && matches
            && self
                .steps
                .iter()
                .all(|s| !s.task.trim().is_empty() && !s.check.trim().is_empty());
        if ui
            .add_enabled(ready, egui::Button::new("Start worklist"))
            .clicked()
        {
            let plan = Plan {
                shared: self.shared.trim().into(),
                items: self
                    .items
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
                steps: self.steps.clone(),
            };
            return Some(format!(
                "/worklist begin {}",
                serde_json::to_string(&(*review, plan, &self.omit)).unwrap()
            ));
        }
        None
    }
}

impl Panel {
    fn select(&mut self, chat: u64) {
        if self.chat != Some(chat) {
            *self = Self {
                chat: Some(chat),
                ..Default::default()
            };
        }
    }

    fn body(
        &mut self,
        ui: &mut egui::Ui,
        w: Option<&Worklist>,
        project: bool,
        jump: &mut Option<usize>,
    ) -> Option<String> {
        ui.spacing_mut().interact_size.y = 30.;
        let Some(w) = w else {
            ui.strong("Plan first, then work through each item");
            ui.label("What would you like to accomplish?");
            ui.add(
                egui::TextEdit::multiline(&mut self.brief)
                    .desired_rows(3)
                    .hint_text("For example, invent eight creatures for a fictional world.")
                    .desired_width(f32::INFINITY),
            );
            if project {
                ui.checkbox(&mut self.files, "Read-only audit of project files");
                if self.files {
                    ui.weak("Spindle lists the files locally. Review the scope before the model reads them.");
                }
            }
            if !self.files || !project {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Number of items");
                    ui.add(
                        egui::DragValue::new(&mut self.count)
                            .range(0..=20_000)
                            .custom_formatter(|n, _| {
                                if n == 0. {
                                    "Auto".into()
                                } else {
                                    format!("{}", n as usize)
                                }
                            }),
                    );
                });
            }
            if ui
                .add_enabled(
                    !self.brief.trim().is_empty(),
                    egui::Button::new("Draft worklist"),
                )
                .clicked()
            {
                return Some(format!(
                    "/worklist {} {}",
                    if self.files && project {
                        "files".to_owned()
                    } else if self.count > 0 {
                        format!("--count {}", self.count)
                    } else {
                        "new".to_owned()
                    },
                    self.brief.trim()
                ));
            }
            ui.weak("You’ll review the items and steps before work starts.");
            return None;
        };
        if !w.reason.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &w.reason);
        }
        if w.phase == Phase::Plan && w.active.is_some() {
            ui.label("Preparing items and acceptance checks. No assignments have started.");
            return None;
        }
        if w.files {
            ui.weak(format!(
                "Uses project export rules. {} hidden or private paths excluded.",
                w.excluded
            ));
            if !w.omitted.is_empty() {
                ui.collapsing(format!("Outside audit scope ({})", w.omitted.len()), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("omissions")
                        .max_height(120.)
                        .show_rows(
                            ui,
                            ui.text_style_height(&egui::TextStyle::Body),
                            w.omitted.len(),
                            |ui, range| {
                                for line in &w.omitted[range] {
                                    ui.add(egui::Label::new(line).truncate())
                                        .on_hover_text(line);
                                }
                            },
                        );
                });
            }
        }
        if matches!(w.phase, Phase::Ready | Phase::Plan) {
            if w.phase == Phase::Plan {
                ui.add(
                    egui::TextEdit::multiline(&mut self.clarification)
                        .desired_rows(2)
                        .hint_text("Clarify what the list should cover")
                        .desired_width(f32::INFINITY),
                );
                if ui
                    .button(if self.clarification.trim().is_empty() {
                        "Retry planning"
                    } else {
                        "Update the plan"
                    })
                    .clicked()
                {
                    return Some(if self.clarification.trim().is_empty() {
                        "/worklist resume".into()
                    } else {
                        format!("/worklist answer {}", self.clarification.trim())
                    });
                }
            }
            let editor = self.editor.get_or_insert_with(|| Editor::new(w));
            if let Some(cmd) = editor.edit(ui, w, &mut self.review) {
                return Some(cmd);
            }
        } else {
            if let Some((name, step)) = w.current() {
                ui.strong(name);
                ui.label(&step.task);
                ui.weak(format!("Done when · {}", step.check));
                if w.active.is_none() {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.clarification)
                            .desired_rows(1)
                            .hint_text("Optional instructions for retry")
                            .desired_width(f32::INFINITY),
                    );
                    if ui.button("Resume here").clicked() {
                        return Some(format!("/worklist resume {}", self.clarification.trim()));
                    }
                } else if w.pause_after {
                    ui.weak("Pausing after this step.");
                } else if ui.button("Pause after step").clicked() {
                    return Some("/worklist pause".into());
                }
            }
            let (item, _) = w.position();
            let last = w.plan.items.len().saturating_sub(1);
            let mut at = self.inspect.unwrap_or(item).min(last);
            ui.horizontal(|ui| {
                if ui.add_enabled(at > 0, egui::Button::new("‹")).clicked() {
                    at -= 1;
                }
                ui.label(format!("Item {} of {}", at + 1, w.plan.items.len()));
                if ui.add_enabled(at < last, egui::Button::new("›")).clicked() {
                    at += 1;
                }
                if at != item.min(last) && ui.small_button("Current").clicked() {
                    at = item.min(last);
                }
            });
            self.inspect = (at != item.min(last)).then_some(at);
            if let Some(name) = w.plan.items.get(at) {
                ui.strong(name);
                for (i, step) in w.plan.steps.iter().enumerate() {
                    if let Some(result) = w.receipts.get(at * w.plan.steps.len() + i) {
                        if ui
                            .link(format!("✓ {}", step.task))
                            .on_hover_text(&result.handoff)
                            .clicked()
                        {
                            *jump = Some(result.row);
                            self.open = false;
                        }
                    } else {
                        ui.weak(format!("○ {}", step.task));
                    }
                }
            }
        }
        if w.active.is_none() {
            ui.separator();
            if self.confirm_clear {
                ui.weak("Forget the checklist? Messages and files will stay in the chat.");
                let clear = ui
                    .horizontal(|ui| {
                        if ui.button("Keep").clicked() {
                            self.confirm_clear = false;
                        }
                        ui.button("Clear worklist").clicked()
                    })
                    .inner;
                if clear {
                    self.open = false;
                    return Some("/worklist clear".into());
                }
            } else if ui.small_button("Close worklist…").clicked() {
                self.confirm_clear = true;
            }
        }
        None
    }
}

impl Desktop {
    pub(super) fn open_worklist(&mut self) {
        self.exit_focus_mode();
        self.overview = None;
        self.worklist_ui.select(self.view.state.chat_id);
        self.worklist_ui.open = true;
    }

    pub(super) fn worklist_panel(&mut self, ui: &mut egui::Ui) {
        let state = &self.view.state;
        let chat = state.chat_id;
        let panel_state = &mut self.worklist_ui;
        panel_state.select(chat);
        let list = state.worklists.get(&chat).map(|l| l.as_ref());
        let phase = list.map(|w| (w.phase, w.active.is_some()));
        if phase != panel_state.phase {
            panel_state.phase = phase;
            panel_state.editor = None;
            panel_state.clarification.clear();
            panel_state.confirm_clear = false;
            panel_state.open = list.is_some_and(|w| w.active.is_none() && w.phase != Phase::Done);
        }
        if self.focus_mode.is_some()
            || self.overview.is_some()
            || (list.is_none() && !panel_state.open)
        {
            return;
        }
        let title = list.map_or_else(|| "New worklist".to_owned(), Worklist::status);
        let row = ui
            .horizontal(|ui| {
                disclosure(ui, panel_state.open, accent());
                ui.add(
                    egui::Label::new(Text::new(&title).strong())
                        .truncate()
                        .selectable(false),
                );
            })
            .response
            .interact(egui::Sense::click());
        if row.on_hover_text(&title).clicked() {
            panel_state.open = !panel_state.open;
        }
        if let Some(w) = list.filter(|w| w.total() > 0) {
            ui.add(
                egui::ProgressBar::new(w.receipts.len() as f32 / w.total() as f32)
                    .desired_height(3.),
            );
        }
        if !panel_state.open {
            return;
        }
        let command = egui::Frame::new()
            .fill(panel())
            .inner_margin(9)
            .corner_radius(9)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt(("worklist", chat, phase.map(|p| p.0 as u8)))
                    .max_height((ui.available_height() * 0.65).clamp(85., 510.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        panel_state.body(
                            ui,
                            list,
                            state.thread.project.is_some(),
                            &mut self.transcript.rail.jump,
                        )
                    })
                    .inner
            })
            .inner;
        if let Some(cmd) = command {
            self.send(cmd);
        }
    }
}
