//! The sidebar and remote view navigate existing chats. They never install a second runnable Bobbin.
use super::*;
use crate::bobbins::continuity::{dialogue, excerpt, exchange};
use crate::sync::bobbin::Mirror;

impl Desktop {
    pub(in crate::desktop) fn bobbin_alerts(&self) -> Vec<(String, String)> {
        let mut alerts = Vec::new();
        if let Some(s) = &self.view.state.space {
            for (key, m) in &s.bobbin.mirrors {
                if m.needs_answer() && !s.bobbin.status(m).0 {
                    alerts.push((
                        key.clone(),
                        format!("{} · {} needs your answer", m.device, m.card.name),
                    ));
                }
            }
        }
        for (id, p) in &self.view.state.bobbins.profiles {
            if !p.archived
                && p.desk
                    .book
                    .pages
                    .values()
                    .any(|page| page.suggestion.is_some())
            {
                alerts.push((
                    id.clone(),
                    format!("{} · Review notebook suggestions", p.draft.name),
                ));
            }
        }
        alerts
    }

    pub(in crate::desktop) fn open_bobbin_alert(&mut self, id: &str) {
        self.bobbins.select(
            id,
            if id.contains('/') {
                Tab::Overview
            } else {
                Tab::Notebook
            },
        );
        self.navigate_to(Page::Bobbins);
    }
}

impl Screen {
    pub(super) fn tree(
        &mut self,
        ui: &mut egui::Ui,
        key: &str,
        tasks: Vec<(Option<u64>, &str, bool, bool)>,
        page: Page,
        current: u64,
    ) -> (bool, Option<u64>) {
        let mut show = false;
        let mut open = None;
        let height = if mobile_navigation(ui.ctx()) {
            40.
        } else {
            29.
        };
        for (tab, label) in [
            (Tab::Overview, "Main conversation"),
            (Tab::Notebook, "Notebook"),
        ] {
            if thread_view::thread_button(
                ui,
                Text::new(label).size(13.),
                egui::vec2(ui.available_width(), height),
                page == Page::Bobbins && self.tab == tab,
            )
            .clicked()
            {
                self.select(key, tab);
                show = true;
            }
        }
        if !tasks.is_empty() {
            egui::CollapsingHeader::new(format!("Task threads · {}", tasks.len()))
                .id_salt(("tasks", key))
                .default_open(tasks.len() <= 5)
                .show(ui, |ui| {
                    for (chat, title, running, home_only) in tasks {
                        if home_only {
                            ui.weak(format!("{title} · Home only"));
                            continue;
                        }
                        let Some(chat) = chat else {
                            ui.weak(if running { title } else { "Waiting for thread sync" });
                            continue;
                        };
                        let title = if running {
                            Text::new(title).color(accent())
                        } else {
                            Text::new(title)
                        };
                        if thread_view::thread_button(
                            ui,
                            title.size(13.),
                            egui::vec2(ui.available_width(), height),
                            page == Page::Chat && current == chat,
                        )
                        .clicked()
                        {
                            open = Some(chat);
                        }
                    }
                });
        }
        (show, open)
    }

    pub(super) fn host_settings(
        &mut self,
        app: &mut Desktop,
        ui: &mut egui::Ui,
        id: &str,
        p: &Profile,
    ) {
        let Some(s) = &app.view.state.space else {
            ui.weak("Run on · This device");
            return;
        };
        let mut enabled = s.bobbin.enabled(id);
        let mut changed = false;
        ui.horizontal_wrapped(|ui|{
            ui.weak(format!("Run on · {} (home)",s.identity.device.name));
            if !p.archived {
                changed=ui.checkbox(&mut enabled,"Sync this Bobbin").on_hover_text("Show tasks, questions and notebook pages on paired devices. Schedules and tools stay here.").changed();
            }
        });
        if enabled {
            ui.weak("Shared with your sync group. To receive replies, allow the sending device to run conversations here in Settings → Sync.");
            if s.paused
                || !s.switches.conversations
                || !s.project_conversations(p.draft.project.as_deref())
            {
                ui.weak("Waiting for conversation sync to resume.");
            }
        }
        if changed {
            send(app, json!({"action":"share","id":id,"enabled":enabled}));
        }
    }

    pub(super) fn remote_row(&mut self, ui: &mut egui::Ui, key: &str, m: &Mirror) -> bool {
        let c = &m.card;
        let mut open = false;
        ui.push_id(key, |ui| {
            ui.horizontal(|ui| {
                let d = Draft {
                    name: c.name.clone(),
                    form: c.form,
                    picture: if c.picture == Picture::Sheet {
                        Picture::Companion
                    } else {
                        c.picture
                    },
                    color: c.color,
                    ..Default::default()
                };
                picture(ui, &d, &mut self.art, 30., Look::default());
                let title = if m.needs_answer() {
                    format!("{} · Needs your answer", c.name)
                } else {
                    format!("{} · {}", c.name, m.device)
                };
                let text = Text::new(title).size(14.);
                let text = if m.needs_answer() {
                    text.color(accent())
                } else {
                    text
                };
                let size = egui::vec2(
                    ui.available_width(),
                    if mobile_navigation(ui.ctx()) {
                        42.
                    } else {
                        34.
                    },
                );
                if thread_view::thread_button(ui, text, size, self.selected.as_deref() == Some(key))
                    .on_hover_text(format!("Run on · {}", m.device))
                    .clicked()
                {
                    self.select(key, Tab::Overview);
                    open = true;
                }
            })
        });
        open
    }

    pub(super) fn remote(&mut self, app: &mut Desktop, ui: &mut egui::Ui, key: &str) {
        if ui.button("Back to Bobbins").clicked() {
            self.selected = None;
            return;
        }
        let state = &app.view.state;
        let Some(sync) = state.space.as_ref() else {
            ui.weak("Disconnected");
            return;
        };
        let Some(m) = sync.bobbin.mirrors.get(key) else {
            ui.weak("No longer shared by the home device.");
            return;
        };
        let c = &m.card;
        ui.heading(&c.name);
        ui.weak(format!("Run on · {} (home) · Last synced view", m.device));
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (Tab::Overview, "Main conversation"),
                (Tab::Runs, "Task threads"),
                (Tab::Notebook, "Notebook"),
            ] {
                ui.selectable_value(&mut self.tab, tab, label);
            }
        });
        ui.separator();
        if self.tab == Tab::Notebook {
            ui.weak("Notebook pages are read-only here. Review suggestions and shared notes on the home device.");
            for (title, text) in &m.pages {
                ui.collapsing(title, |ui| {
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                });
            }
            return;
        }
        let (pending, status) = sync.bobbin.status(m);
        if let Some(text) = status {
            ui.colored_label(accent(), text);
        }
        let enabled = !pending && !c.paused && !sync.paused && sync.switches.conversations;
        if !enabled && !pending {
            ui.weak("Sync or this Bobbin is paused.");
        }
        let mut action = None;
        let mut open = None;
        let local = |task: &crate::sync::bobbin::Task| {
            crate::sync::thread_live::start_chat(state, &task.chat)
        };
        if self.tab == Tab::Runs {
            for t in &c.tasks {
                if t.home_only {
                    ui.weak(format!("{} · {} · Open on {}", t.title, t.status.label(), m.device));
                    continue;
                }
                if let Some(chat) = local(t) {
                    if ui
                        .link(format!("{} · {}", t.title, t.status.label()))
                        .clicked()
                    {
                        open = Some(chat);
                    }
                } else {
                    ui.weak(format!("{} · {}", t.title, if t.status.active() { t.status.label() } else { "Waiting for chat sync" }));
                }
            }
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("mirror", key))
                .stick_to_bottom(true)
                .max_height((ui.clip_rect().height() * 0.4).clamp(120., 620.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for t in c.tasks.iter().take(12).rev() {
                        if t.home_only {
                            ui.weak(format!("{} · {} · Open on {}", t.title, t.status.label(), m.device));
                            continue;
                        }
                        if let Some(chat) = local(t) {
                            if t.assignment {
                                if ui
                                    .link(format!("↳ {} · {}", t.title, t.status.label()))
                                    .clicked()
                                {
                                    open = Some(chat);
                                }
                                continue;
                            }
                            for (user, line) in dialogue(state, chat) {
                                desk::turn(ui, &c.name, user, excerpt(line, 1300));
                            }
                            if let Some((_, answer)) = exchange(state, chat) {
                                desk::turn(ui, &c.name, false, excerpt(answer, 1800));
                            }
                            if ui
                                .small_button(format!("Open thread · {}", t.status.label()))
                                .clicked()
                            {
                                open = Some(chat);
                            }
                        } else {
                            ui.weak(format!("{} · {}", t.title, if t.status.active() { t.status.label() } else { "Waiting for chat sync" }));
                        }
                    }
                });
            for t in c.tasks.iter().filter(|t| t.question.is_some()) {
                let (id, text, choices) = t.question.as_ref().unwrap();
                ui.push_id(&t.run,|ui|{
                    desk::turn(ui,&c.name,false,text);
                    if enabled && let Some((value,finish))=desk::compose_reply(ui,&mut app.android_ime,&t.run,*id,choices,t.interview){
                        action=Some(json!({"kind":"answer","run":t.run,"question":id,"value":value,"finish":finish}));
                    }
                });
            }
            if !m.needs_answer() {
                field(&mut app.android_ime, ui, "Message", &mut self.message, 3);
                if ui
                    .add_enabled(
                        enabled && !self.message.trim().is_empty() && self.message.len() <= 6000,
                        egui::Button::new("Send to home device"),
                    )
                    .clicked()
                {
                    action = Some(json!({"kind":"message","text":self.message}));
                    self.message.clear();
                }
            }
        }
        if let Some(request) = action {
            send(app, json!({"action":"remote","key":key,"request":request}));
        }
        if let Some(chat) = open {
            desk::open_run(app, chat);
        }
    }
}
