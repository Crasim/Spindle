//! The first greeting is local. Only the owner can send it, approve a
//! proposal, or turn an agreed assignment into work.
use super::*;
use crate::bobbins::{
    Form,
    pack::{MAX_ASSIGNMENTS, Preset},
};
use crate::bobbins::{Status, continuity::excerpt};

pub(super) fn assignment_fields(app: &mut Desktop, ui: &mut egui::Ui, task: &mut AssignmentDraft) {
    field(
        &mut app.android_ime,
        ui,
        "Assignment title",
        &mut task.title,
        1,
    );
    field(
        &mut app.android_ime,
        ui,
        "Instructions",
        &mut task.prompt,
        4,
    );
    field(
        &mut app.android_ime,
        ui,
        "What should the run deliver?",
        &mut task.done,
        2,
    );
}

impl Editor {
    pub(super) fn starter_fields(&mut self, app: &mut Desktop, ui: &mut egui::Ui) {
        ui.strong(format!(
            "Starter assignments · {} of {MAX_ASSIGNMENTS}",
            self.starters.len()
        ));
        ui.weak("Optional. These stay idle until you choose to run them.");
        let mut remove = None;
        for (index, task) in self.starters.iter_mut().enumerate() {
            ui.push_id(("starter", index), |ui| {
                tile(ui, |ui| {
                    assignment_fields(app, ui, task);
                    if ui.small_button("Remove assignment").clicked() {
                        remove = Some(index);
                    }
                })
            });
        }
        if let Some(index) = remove {
            self.starters.remove(index);
        }
        if self.starters.len() < MAX_ASSIGNMENTS && ui.button("Add starter assignment").clicked() {
            self.starters.push(AssignmentDraft::default());
        }
    }

    pub(super) fn select_form(&mut self, form: Form) {
        if self.draft.form == form {
            return;
        }
        self.draft.form = form;
        if !self.follow_form {
            return;
        }
        let example = match form {
            Form::Orbit => Preset::Orbit,
            Form::Bastion => Preset::Bastion,
            _ => {
                self.draft.sigil_badge = false;
                return;
            }
        };
        if let Ok((mut source, _)) = example.start(String::new(), None) {
            source.sigil.motion = self.draft.sigil.motion;
            self.draft.sigil = source.sigil;
            self.draft.color = source.color;
            self.draft.sigil_badge = true;
        }
    }

    fn preset_picker(&mut self, ui: &mut egui::Ui) {
        if self.imported
            || !self.draft.name.is_empty()
            || !self.draft.purpose.is_empty()
            || !self.draft.instructions.is_empty()
            || !self.starters.is_empty()
            || !self.follow_form
            || self.draft.avatar.is_some()
            || self.draft.picture != Picture::Companion
        {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Start with a role");
            for (preset, name) in Preset::CHOICES {
                if ui.button(name).clicked() {
                    match preset.start(self.draft.model.clone(), self.draft.project.clone()) {
                        Ok((draft, tasks)) => {
                            self.collection = companion::collection(draft.form);
                            self.draft = draft;
                            self.starters = tasks;
                            self.feedback.clear();
                        }
                        Err(e) => self.feedback = format!("Could not load {name}. {e:#}"),
                    }
                }
            }
        });
        ui.weak("Or choose any avatar and tell it what you need.");
        if !self.feedback.is_empty() {
            ui.colored_label(accent(), &self.feedback);
        }
        ui.add_space(6.);
    }

    fn introduction(&self) -> Draft {
        let mut draft = self.draft.clone();
        if draft.name.trim().is_empty() {
            draft.name = format!("{:?}", draft.form);
        }
        if draft.purpose.trim().is_empty() {
            let line = self
                .greeting
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            draft.purpose = if line.is_empty() {
                "Help me decide what to take on and agree on a first assignment.".into()
            } else {
                excerpt(&line, 240).trim().to_owned()
            };
        }
        draft
    }

    pub(super) fn welcome_panel(
        &mut self,
        screen: &mut Screen,
        app: &mut Desktop,
        ui: &mut egui::Ui,
    ) {
        self.preset_picker(ui);
        if self.draft.picture == Picture::Companion && self.draft.avatar.is_none() {
            self.form_picker(ui, &mut screen.art);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Customize appearance").clicked() {
                self.appearance = true;
            }
            if ui.button("Edit role and assignments").clicked() {
                self.welcome = false;
            }
        });
        let name = self.introduction().name;
        tile(ui, |ui| {
            ui.horizontal(|ui| {
                picture(
                    ui,
                    &self.draft,
                    &mut screen.art,
                    94.,
                    Look {
                        activity: Activity::NeedsAnswer,
                        ..Default::default()
                    },
                );
                ui.vertical(|ui| {
                    ui.heading(format!("Hi, I’m {}.", name.trim()));
                    if !self.draft.purpose.trim().is_empty() {
                        ui.label(&self.draft.purpose);
                    }
                    ui.label("What would you like me to take off your plate?");
                });
            });
            if self.imported || !self.starters.is_empty() || !self.draft.instructions.is_empty() {
                ui.strong("Instructions and starter assignments");
                if !self.draft.instructions.is_empty() {
                    ui.label(&self.draft.instructions);
                }
                for task in &self.starters {
                    ui.strong(&task.title);
                    ui.label(&task.prompt);
                    ui.weak(&task.done);
                }
                ui.weak("Review these before starting. Starter assignments stay idle.");
            }
            field(
                &mut app.android_ime,
                ui,
                "Tell me in your own words, or leave this blank and I’ll ask first",
                &mut self.greeting,
                3,
            );
            if self.greeting.trim().is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for example in [
                        "Help me plan my week",
                        "Keep track of project decisions",
                        "Help me figure out where to start",
                    ] {
                        if ui.button(example).clicked() {
                            self.greeting = example.into();
                        }
                    }
                });
            }
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui| {
                ui.label("Talk with");
                crate::widgets::InlineChoice::from_id_salt("interview-model")
                    .selected_text(label(app, &self.draft.model))
                    .width(ui.available_width().clamp(145., 400.))
                    .show_ui(ui, |ui| {
                        for model in &app.view.models {
                            ui.selectable_value(
                                &mut self.draft.model,
                                model.clone(),
                                label(app, model),
                            );
                        }
                    });
            });
            if app.view.models.is_empty() {
                ui.weak("Connect a model in Settings, then return to start.");
            }
            ui.weak("I’ll ask follow-up questions and propose an assignment for you to approve. This uses the selected model. Tools and schedules stay off during the interview.");
            let can_start =
                app.view.models.contains(&self.draft.model) && self.greeting.len() <= 6000;
            if self.greeting.len() > 6000 {
                ui.weak("Shorten your message to 6,000 bytes.");
            }
            if ui
                .add_enabled(
                    can_start,
                    egui::Button::new("Bring online and start interview"),
                )
                .clicked()
            {
                self.draft = self.introduction();
                self.starting = Some(
                    app.view
                        .state
                        .bobbins
                        .runs
                        .keys()
                        .next_back()
                        .copied()
                        .unwrap_or(0),
                );
                app.notice.clear();
                send(app, self.start_command());
            }
        });
    }

    fn start_command(&self) -> Value {
        let greeting = if self.greeting.trim().is_empty() {
            "Please ask me what I'd like you to help with first, then work with me to agree on one assignment."
        } else {
            self.greeting.as_str()
        };
        json!({"action":"save","draft":self.introduction(),"assignments":self.starters,"interview":greeting})
    }
}

impl Screen {
    pub(super) fn meeting(
        &mut self,
        app: &mut Desktop,
        ui: &mut egui::Ui,
        id: &str,
        p: &Profile,
    ) -> bool {
        let state = &app.view.state;
        let Some((&chat, run)) = state
            .bobbins
            .runs
            .iter()
            .rev()
            .find(|(_, r)| r.bobbin == id && r.interview)
        else {
            return false;
        };
        if run.brief_saved
            || p.archived
            || (!run.status.active()
                && (run.status != Status::Done || run.generation != p.desk.generation))
        {
            self.brief = None;
            return false;
        }
        self.sent_chat = None;
        self.message.clear();
        let mut command = None;
        let mut open = false;
        ui.push_id(("interview", chat), |ui| {
            let question = state.thread_data(chat).and_then(|(t, _)| t.questions.first());
            egui::ScrollArea::vertical().id_salt("turns").stick_to_bottom(true)
                .max_height((ui.clip_rect().bottom() - ui.cursor().top() - 186.).clamp(110., 620.))
                .auto_shrink([false, true]).show(ui, |ui| {
                for (user, text) in crate::bobbins::continuity::dialogue(state, chat) {
                    desk::turn(ui, &p.draft.name, user, text);
                }
                if let Some(q) = question {
                    desk::turn(ui, &p.draft.name, false, &q.prompt);
                }
            });
            ui.add_space(10.);
            if let Some(q) = question.filter(|_| run.awaiting_answer.is_some()) {
                if let Some((value, finish)) = desk::compose_reply(ui, &mut app.android_ime, &run.id, q.id, &q.choices, true) {
                    command = Some(json!({"action":"answer","id":id,"chat":chat,"question":q.id,"value":value,"finish":finish}));
                }
            } else if run.status.active() {
                ui.label(if run.held_task.is_some() {
                    "Interview paused"
                } else {
                    "Thinking about your answer…"
                });
            } else if let Some((_, reply)) = crate::bobbins::continuity::exchange(state, chat) {
                if self
                    .brief
                    .as_ref()
                    .is_none_or(|(previous, _)| *previous != chat)
                {
                    self.brief = Some((chat, reply.into()));
                }
                let (_, text) = self.brief.as_mut().unwrap();
                field(
                    &mut app.android_ime,
                    ui,
                    "Here’s what I understood. What should I change?",
                    text,
                    5,
                );
                ui.weak("Edit the brief before saving it as a reusable assignment. A recurring schedule needs separate approval in Assignments.");
                access(ui, &p.draft);
                let ready = !p.paused && !text.trim().is_empty() && text.len() <= 6000;
                if text.len() > 6000 {
                    ui.weak("Shorten this brief to 6,000 bytes.");
                }
                ui.horizontal_wrapped(|ui|{
                    for (start,label) in [(false,"Save assignment"),(true,"Save and run once")]{
                        if ui.add_enabled(ready && (!start||app.view.models.contains(&p.draft.model)),egui::Button::new(label)).clicked(){
                            command=Some(json!({"action":"agree","revision":p.revision,"chat":chat,"text":text,"start":start}));
                        }
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                open = ui.small_button("Open conversation").clicked();
                if run.status.active() {
                    if ui.small_button("Stop interview").clicked() {
                        command = Some(json!({"action":"cancel","chat":chat}));
                    }
                } else if ui.small_button("Dismiss proposal").clicked() {
                    command = Some(json!({"action":"discard_brief","chat":chat}));
                }
            });
        });
        if open {
            desk::open_run(app, chat);
        }
        if let Some(command) = command {
            send(app, command);
        }
        true
    }
}
