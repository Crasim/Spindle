//! Compact navigation above the project and chat lists.
use super::*;

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub(super) enum Tab {
    Bobbins,
    #[default]
    Chats,
    Projects,
    Misc,
}
const TABS: [(Tab, Icon, &str); 4] = [
    (Tab::Bobbins, Icon::Swarm, "Bobbins"),
    (Tab::Chats, Icon::Chat, "Chats"),
    (Tab::Projects, Icon::Folder, "Projects"),
    (Tab::Misc, Icon::More, "Misc"),
];

const MISC: [(Page, Icon, &str); 5] = [
    (Page::Connected, Icon::Chat, "Connected chats"),
    (Page::Queue, Icon::Queue, "Work queue"),
    (Page::Notes, Icon::Memory, "Notes"),
    (Page::Automations, Icon::Clock, "Automations"),
    (Page::Usage, Icon::Cycle, "Usage"),
];

fn button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    size: egui::Vec2,
    count: usize,
) -> bool {
    let title = if count > 0 {
        format!("{label} · {count}")
    } else {
        label.to_owned()
    };
    let response = small_control_sized(ui, icon, &title, selected, size);
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::new(("sidebar-button", label)), response.rect));
    badge(ui, &response, count);
    response.clicked()
}

fn badge(ui: &mut egui::Ui, response: &egui::Response, count: usize) {
    if count > 0 {
        let text = if count > 9 {
            "9+".into()
        } else {
            count.to_string()
        };
        let width = if count > 9 { 17. } else { 13. };
        let badge = egui::Rect::from_min_size(
            response.rect.right_top() - egui::vec2(width, 0.),
            egui::vec2(width, 13.),
        );
        ui.painter().rect_filled(badge, 7, accent());
        ui.painter().text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(10.),
            Color::BLACK,
        );
    }
}

#[cfg(test)]
pub(super) fn target(ctx: &egui::Context, label: &str) -> egui::Rect {
    ctx.data(|d| d.get_temp(egui::Id::new(("sidebar-button", label))))
        .unwrap_or_else(|| panic!("Missing {label}"))
}

impl Desktop {
    pub(super) fn sidebar_header(&mut self, ui: &mut egui::Ui, compact: bool, drawer: bool) {
        if compact {
            ui.vertical_centered(|ui| {
                ui.image((self.logo.texture.id(), egui::vec2(32., 32.)));
                if button(
                    ui,
                    Icon::Sidebar,
                    "Expand sidebar (Ctrl+B)",
                    false,
                    egui::vec2(38., 32.),
                    0,
                ) {
                    self.toggle_sidebar();
                }
                if button(
                    ui,
                    Icon::New,
                    "New chat outside any project (Ctrl+N)",
                    false,
                    egui::vec2(38., 34.),
                    0,
                ) {
                    self.send("/new");
                    self.page = Page::Chat;
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let size = egui::Vec2::splat(if mobile_navigation(ui.ctx()) {
                40.
            } else {
                32.
            });
            ui.image((self.logo.texture.id(), egui::vec2(32., 32.)));
            let room = ui.available_width() - 2. * (size.x + ui.spacing().item_spacing.x);
            if room >= 60. {
                ui.label(
                    Text::new("Spindle")
                        .size(if room >= 80. { 21. } else { 16. })
                        .strong()
                        .color(ink()),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if drawer {
                    if crate::widgets::close_button(ui, "Close sidebar").clicked() {
                        self.go_back(ui.ctx());
                    }
                } else if button(
                    ui,
                    Icon::Sidebar,
                    "Collapse sidebar (Ctrl+B)",
                    false,
                    size,
                    0,
                ) {
                    self.toggle_sidebar();
                }
                self.sidebar_search(ui, size);
            });
        });
    }

    fn sidebar_search(&mut self, ui: &mut egui::Ui, size: egui::Vec2) {
        if button(
            ui,
            Icon::Search,
            "Search chats",
            self.page == Page::ChatSearch,
            size,
            0,
        ) {
            self.page = Page::ChatSearch;
            self.chat_search.activate();
            self.drawer = false;
        }
    }

    pub(super) fn sidebar_navigation(&mut self, ui: &mut egui::Ui, compact: bool) {
        if compact {
            egui::ScrollArea::vertical()
                .id_salt("sidebar-rail")
                .show(ui, |ui| {
                    self.sidebar_search(ui, egui::vec2(ui.available_width(), 34.));
                    self.sidebar_tabs(ui, true);
                    self.sidebar_attention(ui, true);
                });
            return;
        }
        self.sidebar_tabs(ui, false);
        self.sidebar_attention(ui, false);
        if self.sidebar_tab == Tab::Misc
            && self.page == Page::Connected
            && self.connected.has_selection()
            && !narrow(ui.ctx())
        {
            if ui.link("← Back to tools").clicked() {
                self.page = Page::Chat;
            }
            self.connected
                .list(ui, &self.view.state.libraries, &self.tx, "side");
            return;
        }
        let tab = self.sidebar_tab;
        egui::ScrollArea::vertical()
            .id_salt(("sidebar-list", tab, self.threads.archived))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !mobile_navigation(ui.ctx()) {
                    ui.spacing_mut().item_spacing.y = 3.;
                }
                ui.push_id(tab, |ui| match tab {
                    Tab::Chats | Tab::Projects => self.thread_list(ui, tab == Tab::Projects),
                    Tab::Bobbins => self.bobbin_sidebar(ui),
                    Tab::Misc => self.misc_sidebar(ui),
                });
            });
    }

    fn sidebar_attention(&mut self, ui: &mut egui::Ui, compact: bool) {
        let width = ui.available_width();
        let height = if mobile_navigation(ui.ctx()) {
            44.
        } else {
            34.
        };
        let waiting = crate::attention::waiting(&self.view).len();
        if waiting != 0 || self.page == Page::Attention {
            let size = egui::vec2(width, height);
            let clicked = if compact || width < 165. {
                button(
                    ui,
                    Icon::Shield,
                    "Needs attention",
                    self.page == Page::Attention,
                    size,
                    waiting,
                )
            } else {
                control(
                    ui,
                    Icon::Shield,
                    &format!("Needs attention · {waiting}"),
                    size,
                    self.page == Page::Attention,
                )
                .clicked()
            };
            if clicked {
                self.page = Page::Attention;
                self.drawer = false;
            }
        }
    }

    fn sidebar_tabs(&mut self, ui: &mut egui::Ui, compact: bool) {
        let width = ui.available_width();
        let cell = if compact {
            width
        } else {
            width / TABS.len() as f32
        };
        let captions = !compact && cell >= 46.;
        let height = if captions { 46. } else { 34. };
        let layout = if compact {
            egui::Layout::top_down(egui::Align::Center)
        } else {
            egui::Layout::left_to_right(egui::Align::Center)
        };
        ui.allocate_ui_with_layout(
            egui::vec2(
                width,
                if compact {
                    height * TABS.len() as f32
                } else {
                    height
                },
            ),
            layout,
            |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                for (tab, icon, name) in TABS {
                    let selected = self.sidebar_tab == tab;
                    let count = if tab == Tab::Misc {
                        self.view.state.queue.len()
                    } else {
                        0
                    };
                    let title = if count > 0 {
                        format!("Misc · {count} queued")
                    } else {
                        name.to_owned()
                    };
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(cell, height), egui::Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            selected,
                            &title,
                        )
                    });
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new(("sidebar-button", name)), rect));
                    if selected || response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(
                            rect,
                            7,
                            if selected { highlight() } else { hover() },
                        );
                    }
                    let tint = if selected { accent() } else { muted() };
                    let center = rect.center() - egui::vec2(0., if captions { 7. } else { 0. });
                    draw(
                        ui,
                        icon,
                        egui::Rect::from_center_size(center, egui::Vec2::splat(18.)),
                        tint,
                    );
                    if captions {
                        ui.painter().text(
                            rect.center_bottom() - egui::vec2(0., 6.),
                            egui::Align2::CENTER_BOTTOM,
                            name,
                            egui::FontId::proportional(11.),
                            if selected { ink() } else { muted() },
                        );
                    }
                    if selected && !compact {
                        ui.painter().hline(
                            rect.x_range().shrink(7.),
                            rect.bottom() - 1.,
                            egui::Stroke::new(2_f32, accent()),
                        );
                    }
                    badge(ui, &response, count);
                    if response
                        .on_hover_text(title)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        if self.sidebar_tab != tab {
                            self.sidebar_tab = tab;
                            self.threads.archived = false;
                        }
                        if compact {
                            self.toggle_sidebar();
                        }
                    }
                }
            },
        );
    }

    fn misc_sidebar(&mut self, ui: &mut egui::Ui) {
        let size = egui::vec2(
            ui.available_width(),
            if mobile_navigation(ui.ctx()) {
                44.
            } else {
                36.
            },
        );
        for (page, icon, label) in MISC {
            let count = if page == Page::Queue {
                self.view.state.queue.len()
            } else {
                0
            };
            let text = if page == Page::Connected && size.x < 150. {
                "Connected"
            } else {
                label
            };
            let response = control(ui, icon, text, size, self.page == page);
            badge(ui, &response, count);
            let hint = if count > 0 {
                format!("{label} · {count}")
            } else {
                label.into()
            };
            if response.on_hover_text(hint).clicked() {
                self.page = page;
                self.drawer = false;
                if page == Page::Connected {
                    self.connected.activate(&self.tx);
                }
                if page == Page::Usage {
                    crate::reporting::FOREGROUND.notify_one();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::transcript_tests::{fixture, visible_text};
    use egui::{Event, Pos2, Rect, vec2};

    fn pointer(pos: Pos2, pressed: bool) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]
    }

    #[test]
    fn tabs_filter_the_sidebar_without_opening_a_page_or_losing_the_draft() {
        let dir = tempfile::tempdir().unwrap();
        for (screen, width) in [
            (1280., 220),
            (1000., 160),
            (720., 184),
            (360., 360),
            (280., 280),
        ] {
            let (ctx, mut app) = fixture(dir.path(), 0);
            apply_style(&ctx, false, 18);
            app.view.state.preferences.sidebar_width = Some(width);
            app.page = Page::Chat;
            app.drawer = screen < NARROW;
            app.draft = "unsent".into();
            let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
            app.tx = tx;
            for id in 10..31 {
                let mut chat = crate::state::Conversation::default();
                chat.thread.title = format!("Chat {id}");
                if id == 30 {
                    chat.thread.project = Some("Plans".into());
                }
                app.view.state.chats.insert(id, chat);
            }
            app.view.state.bobbins.profiles.insert(
                "test".into(),
                crate::bobbins::Profile {
                    revision: 1,
                    draft: crate::bobbins::Draft {
                        name: "Ash".into(),
                        ..Default::default()
                    },
                    paused: false,
                    archived: false,
                    pinned: false,
                    nearby: false,
                    desk: Default::default(),
                    assignments: Default::default(),
                },
            );
            let draw = |app: &mut Desktop, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(screen, 640.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.sidebar(ctx),
                )
            };
            let click = |app: &mut Desktop, pos| {
                for pressed in [true, false] {
                    draw(app, pointer(pos, pressed));
                }
                draw(app, vec![])
            };
            draw(&mut app, vec![]);
            let out = draw(&mut app, vec![]);
            assert_eq!(app.sidebar_tab, Tab::Chats);
            assert!(
                visible_text(&out, "Chat 24").is_some(),
                "six recent chats at {width}"
            );
            assert!(visible_text(&out, "Chat 30").is_none());
            let top = target(&ctx, "Chats").top();
            for (tab, _, name) in TABS {
                let r = target(&ctx, name);
                assert!(
                    r.left() >= 0. && r.right() <= width as f32 + 1. && (r.top() - top).abs() < 1.
                );
                let out = click(&mut app, r.center());
                assert_eq!(app.sidebar_tab, tab);
                assert_eq!(app.page, Page::Chat);
                assert_eq!(app.drawer, screen < NARROW);
                assert_eq!(visible_text(&out, "Chat 29").is_some(), tab == Tab::Chats);
                assert_eq!(
                    visible_text(&out, "Chat 30").is_some(),
                    tab == Tab::Projects
                );
                assert_eq!(visible_text(&out, "Ash").is_some(), tab == Tab::Bobbins);
                assert_eq!(visible_text(&out, "Usage").is_some(), tab == Tab::Misc);
                assert_eq!(app.draft, "unsent");
            }
            assert!(commands.try_recv().is_err());
            let out = draw(&mut app, vec![]);
            click(&mut app, visible_text(&out, "Usage").unwrap());
            assert_eq!(app.page, Page::Usage);
            assert!(!app.drawer);
            let out = click(&mut app, target(&ctx, "Bobbins").center());
            click(&mut app, visible_text(&out, "Ash").unwrap());
            assert_eq!(app.page, Page::Bobbins);
            assert_eq!(app.draft, "unsent");
        }
    }

    #[test]
    fn collapsed_rail_expands_the_selected_tab_without_changing_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        app.view.state.preferences.compact_sidebar = true;
        app.page = Page::Chat;
        app.draft = "draft before expanding".into();
        let draw = |app: &mut Desktop, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 720.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.sidebar(ctx),
            )
        };
        draw(&mut app, vec![]);
        draw(&mut app, vec![]);
        let projects = target(&ctx, "Projects");
        assert!(projects.right() <= 60. && projects.top() >= target(&ctx, "Chats").bottom());
        for pressed in [true, false] {
            draw(&mut app, pointer(projects.center(), pressed));
        }
        let cmd = commands.try_recv().unwrap();
        let prefs: crate::state::Preferences =
            serde_json::from_str(cmd.strip_prefix("/preferences ").unwrap()).unwrap();
        assert!(!prefs.compact_sidebar);
        assert_eq!(app.sidebar_tab, Tab::Projects);
        assert_eq!(app.page, Page::Chat);
        assert_eq!(app.draft, "draft before expanding");
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn skills_tab_keeps_the_library_and_can_start_a_chat_command() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        app.open_settings();
        let draw = |app: &mut Desktop, width, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 950.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.settings_tabs(ui);
                        if app.integration_tab == Some(settings::IntegrationTab::Skills) {
                            app.settings(ui);
                        }
                        assert!(ui.min_rect().width() <= width);
                    });
                },
            )
        };
        let out = draw(&mut app, 1000., vec![]);
        let pos = visible_text(&out, "Skills").unwrap();
        for pressed in [true, false] {
            draw(&mut app, 1000., pointer(pos, pressed));
        }
        assert!(app.integration_tab == Some(settings::IntegrationTab::Skills));
        for width in [1000., 320.] {
            let out = draw(&mut app, width, vec![]);
            for text in [
                "Create skill",
                "Install from workspace",
                "Built-in",
                "Ask council",
            ] {
                assert!(
                    visible_text(&out, text).is_some(),
                    "missing {text} at {width}"
                );
            }
        }
        let out = draw(&mut app, 320., vec![]);
        let pos = visible_text(&out, "Ask council").unwrap();
        for pressed in [true, false] {
            draw(&mut app, 320., pointer(pos, pressed));
        }
        assert_eq!(app.page, Page::Chat);
        assert_eq!(app.draft, "/council ");
    }
}
