//! An agent's messages, notebook and small in-app presence share the same
//! state as the run log. No separate timers or synthetic work events.
use super::*;
use crate::bobbins::{
    Status,
    continuity::{excerpt, exchange},
};

pub(super) fn needs_attention(activity: Activity) -> bool {
    matches!(activity, Activity::NeedsAnswer | Activity::NeedsApproval)
}

pub(super) fn deliveries(view: &View) -> impl Iterator<Item = (&str, u64, Activity)> {
    view.state.unread.iter().rev().filter_map(move |&chat| {
        let run = view.state.bobbins.runs.get(&chat)?;
        matches!(
            run.status,
            Status::Done | Status::Interrupted | Status::Failed
        )
        .then(|| (run.bobbin.as_str(), chat, run_activity(view, chat, run)))
    })
}

/// Pick one click target consistently across Messages, the roster and the dock.
/// An open question outranks an approval, then unread work, then active work.
pub(super) fn attention(view: &View) -> BTreeMap<&str, (usize, Option<(u64, Activity)>)> {
    let mut agents = BTreeMap::<&str, (usize, Option<(u64, Activity)>)>::new();
    for (&chat, run) in view.state.bobbins.active_runs() {
        let (count, focus) = agents.entry(&run.bobbin).or_default();
        *count += 1;
        let activity = run_activity(view, chat, run);
        if focus.is_none_or(|(_, current)| activity > current) {
            *focus = Some((chat, activity));
        }
    }
    for (id, chat, activity) in deliveries(view) {
        let (_, focus) = agents.entry(id).or_default();
        if focus.is_none_or(|(_, current)| !in_inbox(current)) {
            *focus = Some((chat, activity));
        }
    }
    agents
}

pub(super) fn in_inbox(activity: Activity) -> bool {
    needs_attention(activity) || matches!(activity, Activity::Complete | Activity::Failed)
}

fn inbox<'a>(view: &'a View, id: &'a str) -> impl Iterator<Item = (u64, Activity)> + 'a {
    let registry = &view.state.bobbins;
    let mut requests = registry
        .active_runs()
        .filter(move |(_, r)| r.bobbin == id)
        .map(move |(&chat, r)| (chat, run_activity(view, chat, r)))
        .filter(|(_, activity)| needs_attention(*activity))
        .collect::<Vec<_>>();
    requests.sort_by_key(|(_, a)| std::cmp::Reverse(*a));
    requests.into_iter().chain(
        deliveries(view).filter_map(move |(owner, chat, a)| (id == owner).then_some((chat, a))),
    )
}

pub(super) fn focus(view: &View, id: &str) -> Option<(u64, Activity)> {
    attention(view).get(id).and_then(|(_, focus)| *focus)
}

pub(super) fn headline(view: &View, chat: u64, activity: Activity) -> String {
    let run = &view.state.bobbins.runs[&chat];
    if activity == Activity::Sleeping
        && let Some(at) = run.check_back_at
    {
        return format!(
            "Checking back {} · {}",
            crate::automation::local_time(at),
            run.title
        );
    }
    if activity == Activity::NeedsAnswer
        && let Some(q) = view
            .state
            .thread_data(chat)
            .and_then(|(t, _)| t.questions.first())
    {
        return q.prompt.clone();
    }
    let label = match activity {
        Activity::Complete => "Delivery ready",
        Activity::Failed => "Needs review",
        _ => activity.label(),
    };
    format!("{label} · {}", run.title)
}

pub(super) fn open_run(app: &mut Desktop, chat: u64) {
    app.send(format!("/open {chat}"));
    app.drawer = false;
    app.page = Page::Chat;
}

pub(super) fn turn(ui: &mut egui::Ui, name: &str, user: bool, text: &str) {
    crate::desktop::message_row(ui, user, |ui| {
        if user { ui.weak("You"); } else { ui.colored_label(accent(), name); }
        ui.add(egui::Label::new(text).wrap());
    });
    ui.add_space(7.);
}

pub(in crate::desktop) fn compose_reply(
    ui: &mut egui::Ui, ime: &mut android_ime::ComposerIme, run: &str,
    question: u64, choices: &[String], interview: bool,
) -> Option<(Value, bool)> {
    let key = ui.make_persistent_id(("reply", run, question));
    let mut draft = ui.data(|d| d.get_temp::<String>(key).unwrap_or_default());
    let mut result = None;
    ui.horizontal_wrapped(|ui| {
        for (i, choice) in choices.iter().take(4).enumerate() {
            if ui.add(egui::Button::new(choice).wrap()).clicked() { result = Some((json!(i), false)); }
        }
    });
    let (send, edit) = egui::ScrollArea::vertical().id_salt(key).max_height(125.).show(ui, |ui| {
        let send = !mobile_navigation(ui.ctx()) && ui.memory(|m| m.has_focus(ui.make_persistent_id(key)))
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let response = ime.multiline(ui, key, &mut draft, |edit| edit.hint_text("Your reply…")
            .desired_width(f32::INFINITY).desired_rows(2).char_limit(4000));
        if response.changed() { ui.data_mut(|d| d.insert_temp(key, draft.clone())); }
        (send, response)
    }).inner;
    let ready = !draft.trim().is_empty() && draft.trim().len() <= 4000;
    if draft.trim().len() > 4000 { ui.weak("Keep your answer under 4,000 bytes."); }
    let buttons = ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(ready,egui::Button::new("Send")).clicked() || ready && send { result = Some((json!(draft.trim()), false)); }
        if interview && ui.button("Draft brief now").on_hover_text("Finish with this reply or skip this question if the box is empty").clicked()
            && draft.trim().len() <= 4000 {
            result = Some((if ready { json!(draft.trim()) } else { Value::Null }, true));
        }
        if ui.small_button("Skip").clicked() { result = Some((Value::Null, false)); }
    });
    super::follow_input(ui, &edit, buttons.response.rect.bottom() + 6.);
    result
}

pub(super) fn quick_reply(
    ui: &mut egui::Ui,
    ime: &mut android_ime::ComposerIme,
    state: &crate::state::State,
    id: &str,
    chat: u64,
) -> Option<Value> {
    let q = state.thread_data(chat)?.0.questions.first()?;
    if state.bobbins.runs.get(&chat)?.interview {
        return crate::desktop::notes::interview_reply(ui, ime, state, chat, q, id);
    }
    let value = crate::desktop::notes::question_reply_in(ui, state, chat, q)?;
    Some(json!({"action":"answer","id":id,"chat":chat,"question":q.id,"value":value}))
}

pub(super) struct Handoff {
    from: u64,
    to: Option<(String, u64)>,
    text: String,
    sending: Option<u64>,
}

impl Handoff {
    pub(super) fn new(state: &crate::state::State, from: u64) -> Self {
        let text = exchange(state, from).map_or(String::new(), |(_, reply)| {
            let name = &state.bobbins.runs[&from].configuration.name;
            format!(
                "Please review this result from {name} and suggest the next step.\n\n{}",
                excerpt(reply, 4200)
            )
        });
        Self {
            from,
            to: None,
            text,
            sending: None,
        }
    }

    pub(super) fn render(&mut self, app: &mut Desktop, ui: &mut egui::Ui) -> bool {
        let registry = &app.view.state.bobbins;
        if let Some(prior) = self.sending {
            if registry
                .runs
                .range(prior.saturating_add(1)..)
                .any(|(_, r)| {
                    r.handed_from == Some(self.from)
                        && self.to.as_ref().is_some_and(|(id, _)| id == &r.bobbin)
                })
            {
                ui.ctx().request_repaint();
                return false;
            }
            if app.notice.starts_with("Error:") {
                self.sending = None;
            }
        }
        if ui.button("Back").clicked() {
            return false;
        }
        let Some(source) = registry.runs.get(&self.from) else {
            return false;
        };
        ui.heading(format!("Hand off from {}", source.configuration.name));
        ui.label("Only the message below goes to the other Bobbin. It uses its own model, memory and access.");
        let mut choices = 0;
        ui.add_enabled_ui(self.sending.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (id, p) in &registry.profiles {
                    if id == &source.bobbin || p.paused || p.archived {
                        continue;
                    }
                    choices += 1;
                    ui.selectable_value(
                        &mut self.to,
                        Some((id.clone(), p.revision)),
                        &p.draft.name,
                    );
                }
            });
        });
        if choices == 0 {
            ui.weak("Create or resume another Bobbin to receive this handoff.");
            return true;
        }
        if exchange(&app.view.state, self.from).is_some_and(|(_, reply)| reply.len() > 4200) {
            ui.weak(
                "Only the beginning of the result was copied. Review the excerpt before sending.",
            );
        }
        ui.add_enabled_ui(self.sending.is_none(), |ui| {
            field(
                &mut app.android_ime,
                ui,
                "Message to pass along",
                &mut self.text,
                8,
            );
        });
        ui.weak(format!("{} / 6,000 bytes", self.text.len()));
        let Some((id, revision)) = &self.to else {
            return true;
        };
        let Some(p) = registry
            .profiles
            .get(id)
            .filter(|p| p.revision == *revision && !p.paused && !p.archived)
        else {
            ui.weak("The recipient changed. Select a Bobbin again to review its access.");
            return true;
        };
        ui.strong(label(app, &p.draft.model));
        access(ui, &p.draft);
        let online = app.view.models.contains(&p.draft.model);
        if !online {
            ui.weak("Connect the recipient’s model to continue.");
        }
        let ready = online
            && self.sending.is_none()
            && !self.text.trim().is_empty()
            && self.text.len() <= 6000;
        if ui
            .add_enabled(
                ready,
                egui::Button::new(format!("Send to {}", p.draft.name)),
            )
            .clicked()
        {
            self.sending = Some(registry.runs.keys().next_back().copied().unwrap_or(0));
            app.notice.clear();
            send(
                app,
                json!({"action":"handoff","from":self.from,"to":id,"revision":revision,"text":self.text}),
            );
        }
        true
    }
}

impl Screen {
    pub(super) fn mail(&mut self, app: &mut Desktop, ui: &mut egui::Ui, id: &str, p: &Profile) {
        let state = &app.view.state;
        let mut open = None;
        let mut cancel = None;
        let mut answer = None;
        for (chat, activity) in inbox(&app.view, id).take(4) {
            ui.push_id(("mail", chat), |ui| {
                tile(ui, |ui| {
                    if activity == Activity::NeedsAnswer {
                        ui.weak(format!("Run #{chat} · {}", state.bobbins.runs[&chat].title));
                        if let Some(command) = quick_reply(ui, &mut app.android_ime, state, id, chat) {
                            answer = Some(command);
                        }
                    } else {
                        ui.colored_label(accent(), headline(&app.view, chat, activity));
                    }
                    let label = match activity {
                        Activity::NeedsAnswer => "Open full run",
                        Activity::NeedsApproval => "Review request",
                        Activity::Complete => "Read delivery",
                        _ => "Review run",
                    };
                    if ui.button(label).clicked() {
                        open = Some(chat);
                    }
                })
            });
        }
        let recent = state
            .bobbins
            .runs
            .iter()
            .rev()
            .filter(|(chat, run)| run.bobbin == id && state.thread_data(**chat).is_some_and(|(t,_)|!t.archived))
            .take(12)
            .collect::<Vec<_>>();
        if recent.is_empty() {
            ui.label(format!("What would you like {} to work on?", p.draft.name));
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("messages", id))
                .max_height(360.)
                .auto_shrink([false, true])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for (&chat, run) in recent.into_iter().rev() {
                        if run.assignment.is_some() || run.handed_from.is_some() {
                            if ui.link(format!("↳ {} · {}",run.title,run.status.label())).clicked() {
                                open=Some(chat);
                            }
                            continue;
                        }
                        ui.push_id(("direct", chat), |ui| {
                            let activity = run_activity(&app.view, chat, run);
                            let pair = exchange(state, chat);
                            let dialogue = crate::bobbins::continuity::dialogue(state, chat);
                            if dialogue.is_empty() {ui.weak(&run.title);}
                            for (user, text) in dialogue {
                                turn(ui, &run.configuration.name, user, excerpt(text, 1300));
                            }
                            ui.add_space(5.);
                            ui.horizontal(|ui| {
                                picture(
                                    ui,
                                    &run.configuration,
                                    &mut self.art,
                                    36.,
                                    Look {
                                        activity,
                                        ..Default::default()
                                    },
                                );
                                ui.strong(&run.configuration.name);
                                if ui.small_button("Open run").clicked() {
                                    open = Some(chat);
                                }
                                if run.status.active() && ui.small_button("Stop").clicked() {
                                    cancel = Some(chat);
                                }
                            });
                            if run.status.active() {
                                ui.colored_label(
                                    accent(),
                                    if activity == Activity::Sleeping {
                                        headline(&app.view, chat, activity)
                                    } else {
                                        activity.label().to_owned()
                                    },
                                );
                            } else if run.status == Status::Done
                                && let Some((_, text)) = pair
                            {
                                let preview = excerpt(text, 900);
                                ui.label(preview);
                                if ui.small_button("Hand off…").clicked() {
                                    self.handoff = Some(Handoff::new(state, chat));
                                    app.notice.clear();
                                }
                                if preview.len() < text.len()
                                    && ui.link("Read full reply").clicked()
                                {
                                    open = Some(chat);
                                }
                            } else {
                                ui.label(&run.outcome);
                            }
                            ui.separator();
                        });
                    }
                });
        }
        if let Some(chat) = open {
            open_run(app, chat);
        }
        if let Some(chat) = cancel {
            send(app, json!({"action":"cancel","chat":chat}));
        }
        if let Some(command) = answer {
            send(app, command);
        }
    }

    pub(super) fn memory(&mut self, app: &mut Desktop, ui: &mut egui::Ui, id: &str, p: &Profile) {
        ui.heading("Memory");
        if !p.draft.continuity {
            ui.weak(
                "Each run starts fresh. Turn on Remember recent work in Settings to use memory.",
            );
        }
        if !p.desk.note_enabled && !p.desk.note.is_empty() {
            ui.weak("This note is inactive. Review and save it again to share it with the current model.");
        }
        if self
            .notebook
            .as_ref()
            .is_none_or(|(rev, _)| *rev != p.revision)
        {
            self.notebook = Some((p.revision, p.desk.note.clone()));
        }
        let (_, note) = self.notebook.as_mut().unwrap();
        field(
            &mut app.android_ime,
            ui,
            "Facts and preferences for direct messages",
            note,
            4,
        );
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{} / 2,000 bytes", note.len()));
            if ui
                .add_enabled(
                    !p.archived && p.draft.continuity && note.len() <= 2000,
                    egui::Button::new("Save note"),
                )
                .clicked()
            {
                send(
                    app,
                    json!({"action":"notebook","id":id,"revision":p.revision,"text":note}),
                );
            }
        });
        ui.add_space(12.);
        ui.strong("Recent context");
        ui.weak("Up to six completed exchanges per conversation. Each assignment has its own history. Tool receipts stay in the original run.");
        let mut open = None;
        let mut lane = |name: &str, chats: &[u64]| {
            ui.add_space(6.);
            ui.strong(name);
            if chats.is_empty() {
                ui.weak("No exchanges yet");
            }
            for &chat in chats.iter().rev() {
                if let Some(run) = app
                    .view
                    .state
                    .bobbins
                    .runs
                    .get(&chat)
                    .filter(|run| run.bobbin == id)
                    && ui.link(format!("#{chat} · {}", run.title)).clicked()
                {
                    open = Some(chat);
                }
            }
        };
        lane("Messages", &p.desk.messages);
        for (key, chats) in &p.desk.routines {
            if let Some(a) = p.assignments.get(key) {
                lane(&a.draft.title, chats);
            }
        }
        if let Some(chat) = open {
            open_run(app, chat);
        }
        ui.add_space(12.);
        if self.reset_memory {
            ui.label(
                "Clear the notebook and all recent context? The run chats will stay available.",
            );
            ui.horizontal(|ui| {
                if ui.button("Clear memory").clicked() {
                    send(
                        app,
                        json!({"action":"reset_context","id":id,"revision":p.revision}),
                    );
                    self.reset_memory = false;
                }
                if ui.button("Cancel").clicked() {
                    self.reset_memory = false;
                }
            });
        } else if ui.button("Start fresh…").clicked() {
            self.reset_memory = true;
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn nearby_bobbins(&mut self, ctx: &egui::Context) {
        if !matches!(
            self.page,
            Page::Chat | Page::Notes | Page::Projects | Page::Project
        ) || self.drawer
            || narrow(ctx)
            || self.has_detail_panel()
        {
            return;
        }
        if !self
            .view
            .state
            .bobbins
            .profiles
            .values()
            .any(|p| p.nearby && !p.archived)
        {
            return;
        }
        let activity = attention(&self.view);
        let mut list = self
            .view
            .state
            .bobbins
            .profiles
            .iter()
            .filter(|(_, p)| p.nearby && !p.archived)
            .map(|(id, p)| (id, p, activity.get(id.as_str()).and_then(|(_, f)| *f)))
            .collect::<Vec<_>>();
        if list.is_empty() {
            return;
        }
        list.sort_by_key(|(_, p, f)| {
            (
                !f.is_some_and(|(_, a)| needs_attention(a)),
                !f.is_some_and(|(_, a)| in_inbox(a)),
                f.is_none(),
                !p.pinned,
            )
        });
        let mut selected = None;
        let mut open = None;
        let mut hide = None;
        let mut answer = None;
        let mut all = false;
        let pos = ctx.screen_rect().right_top() + egui::vec2(-94., 96.);
        egui::Area::new(egui::Id::new("nearby-bobbins"))
            .movable(true)
            .constrain(true)
            .default_pos(pos)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_width(74.);
                for (id, p, focus) in list.iter().take(3) {
                    ui.push_id(id, |ui| {
                        let activity =
                            focus.map_or_else(|| idle_activity(&self.view, p), |(_, a)| a);
                        let response = ui
                            .vertical_centered(|ui| {
                                picture(
                                    ui,
                                    &p.draft,
                                    &mut self.bobbins.art,
                                    62.,
                                    Look {
                                        activity,
                                        ..Default::default()
                                    },
                                );
                                let label = match activity {
                                    Activity::NeedsApproval | Activity::NeedsAnswer => "Review",
                                    Activity::Complete => "Delivery",
                                    Activity::Failed => "Check run",
                                    _ => &p.draft.name,
                                };
                                ui.add(
                                    egui::Label::new(
                                        Text::new(label).small().background_color(panel()),
                                    )
                                    .truncate(),
                                );
                            })
                            .response;
                        let button = response.interact(egui::Sense::click());
                        let button = button.on_hover_ui(|ui| {
                            ui.strong(&p.draft.name);
                            if let Some((chat, activity)) = focus {
                                ui.label(headline(&self.view, *chat, *activity));
                            } else {
                                ui.label(activity.label());
                            }
                            ui.weak("Drag to move · Right-click for options");
                        });
                        if button.clicked() {
                            if let Some((chat, _)) = focus {
                                open = Some(*chat);
                            } else {
                                selected = Some((*id).clone());
                            }
                        }
                        button.context_menu(|ui| {
                            if let Some((chat, Activity::NeedsAnswer)) = focus {
                                ui.set_max_width(310.);
                                ui.strong(&p.draft.name);
                                if let Some(command) = quick_reply(ui, &mut self.android_ime, &self.view.state, id, *chat)
                                {
                                    answer = Some(command);
                                    ui.close_menu();
                                }
                                ui.separator();
                            }
                            if ui.button("Messages").clicked() {
                                selected = Some((*id).clone());
                                ui.close_menu();
                            }
                            if ui.button("Tuck away").clicked() {
                                hide = Some((*id).clone());
                                ui.close_menu();
                            }
                        });
                    });
                }
                if list.len() > 3 && ui.button(format!("+{} more", list.len() - 3)).clicked() {
                    all = true;
                }
            });
        if let Some(chat) = open {
            open_run(self, chat);
        }
        if let Some(id) = selected {
            self.bobbins.editor = None;
            self.bobbins.select(&id, Tab::Overview);
            self.page = Page::Bobbins;
        }
        if all {
            self.bobbins.selected = None;
            self.bobbins.editor = None;
            self.bobbins.handoff = None;
            self.page = Page::Bobbins;
        }
        if let Some(id) = hide {
            send(self, json!({"action":"nearby","id":id,"show":false}));
        }
        if let Some(command) = answer {
            send(self, command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn messages_notebook_and_nearby_render_on_wide_and_narrow_screens() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.bobbins.projects = Some(vec![]);
        app.view.state.bobbins.profiles.insert("pip".into(),serde_json::from_value(json!({
            "revision":1,"draft":{"name":"Pip","purpose":"Collect decisions","model":"one","picture":"Companion","continuity":true},
            "paused":false,"archived":false,"pinned":false,"nearby":true,"assignments":{}
        })).unwrap());
        for w in [390., 1100.] {
            let draw = |app: &mut Desktop, nearby: bool| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, 780.),
                    )),
                    ..Default::default()
                };
                ctx.run(input, |ctx| {
                    if nearby {
                        app.page = Page::Chat;
                        app.nearby_bobbins(ctx);
                    } else {
                        app.page = Page::Bobbins;
                        egui::CentralPanel::default().show(ctx, |ui| app.bobbins_page(ui));
                    }
                })
            };
            app.bobbins.selected = None;
            draw(&mut app, false);
            for tab in [
                Tab::Overview,
                Tab::Notebook,
                Tab::Memory,
                Tab::Assignments,
                Tab::Runs,
                Tab::Appearance,
            ] {
                app.bobbins.select("pip", tab);
                draw(&mut app, false);
                assert!(!draw(&mut app, false).shapes.is_empty());
            }
            app.bobbins.editor = None;
            draw(&mut app, true);
            assert_eq!(!draw(&mut app, true).shapes.is_empty(), w > 500.);
        }
    }
}
