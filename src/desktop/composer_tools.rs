use super::{Desktop, Text, egui, route, settings::ComposerMenu};
use crate::widgets::{Icon, control, small, small_control_sized};

impl Desktop {
    pub(super) fn compact_composer(&self, lane_width: f32) -> bool {
        // The chat column can be narrow even with a wide window and two side panels.
        self.focus_mode.is_some() || self.view.state.preferences.compact_composer || lane_width < 640.
    }

    fn can_recover_chat(&self) -> bool {
        let state = &self.view.state;
        !state.history.is_empty() && !state.bobbins.runs.contains_key(&state.chat_id)
    }

    /// Send, stop and queue already own the right side. Never wrap this remaining lane.
    pub(super) fn composer_tools(&mut self, ui: &mut egui::Ui, compact: bool) {
        if self.focus_mode.is_some() {
            let exit = small_control_sized(ui, Icon::Focus, "Exit focus mode · Esc", true, egui::vec2(32., 32.));
            #[cfg(test)]
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("exit-focus-button"), exit.rect));
            if exit.clicked() {
                self.exit_focus_mode();
                ui.ctx().request_repaint();
            }
        }
        let width = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        let recording = self.voice.recording().is_some();
        let recover = self.can_recover_chat();
        let model = &self.view.state.model;
        let capabilities = usize::from(self.view.vision.contains(model))
            + usize::from(self.view.audio.contains(model));
        // Budget the widest response label, two meters, separator, voice and icon buttons.
        let reserved = (18. + gap) * capabilities as f32
            + 156.
            + gap
            + 2. * (26. + gap)
            + 16.
            + (32. + gap) * (if recover { 4. } else { 3. })
            + gap;
        if compact || self.focus_mode.is_some() || recording || width < reserved + 110. {
            self.attachment_menu(ui, true);
            let voice_width = if recording { 76. } else { 38. };
            let model_width = ui.available_width() - voice_width - gap;
            self.model_picker(ui, true, model_width);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.composer_voice(ui, true);
            });
        } else {
            let current = model.clone();
            self.model_picker(ui, false, width - reserved);
            self.capability_icons(ui, &current, 16., false);
            self.response_settings(ui, None);
            self.usage_rings(ui, None);
            ui.separator();
            self.attachment_menu(ui, false);
            self.composer_voice(ui, false);
            if small(ui, Icon::Swarm, "Choose swarm workers") {
                self.show_swarm();
            }
            if recover && small(ui, Icon::Undo, "Recover conversation or tracked files") {
                self.begin_recovery(None);
            }
        }
    }

    fn composer_voice(&mut self, ui: &mut egui::Ui, compact: bool) {
        if let Some(elapsed) = self.voice.recording() {
            let secs = elapsed.as_secs();
            if small(ui, Icon::Stop, "Finish dictation and insert the transcript") {
                self.voice.stop_recording(ui.ctx());
            }
            if crate::widgets::close_button(ui, "Cancel recording").clicked() {
                self.voice.cancel_recording();
            }
            if ui.available_width() >= 70. {
                ui.label(
                    Text::new(format!("● {}:{:02}", secs / 60, secs % 60))
                        .color(egui::Color32::from_rgb(220, 60, 60)),
                );
            }
        } else if self.voice.transcribing() {
            ui.add(egui::Spinner::new().size(14.))
                .on_hover_text("Writing it down…");
        } else {
            let size = if compact {
                egui::vec2(38., 38.)
            } else {
                egui::vec2(32., 30.)
            };
            if small_control_sized(
                ui,
                Icon::Mic,
                "Dictate into this message",
                false,
                size,
            )
            .clicked()
            {
                let settings=self.speech_settings();
                if let Err(e) = self.voice.start_recording(settings, self.view.state.preferences.live_dictation, Some(self.view.state.chat_id)) {
                    self.notice = format!("{e:#}");
                }
            }
        }
    }

    /// Reuse the normal popups, including their keyboard, scrolling and back behavior.
    pub(super) fn compact_tool_popup(
        &mut self,
        ui: &mut egui::Ui,
        anchor: &egui::Response,
    ) -> bool {
        let target = self
            .requested_composer_menu
            .or_else(|| ComposerMenu::current(ui.ctx()));
        match target {
            Some(ComposerMenu::ResponseSettings) => self.response_settings(ui, Some(anchor)),
            Some(ComposerMenu::PlanUsage | ComposerMenu::Budget) => {
                if anchor.clicked() {
                    ComposerMenu::dismiss(ui.ctx());
                } else {
                    self.usage_rings(ui, Some(anchor));
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn more_message_tools(&mut self, ui: &mut egui::Ui) {
        let model = &self.view.state.model;
        let scope = route(model).0;
        let plan = !crate::meter::windows(&self.view.state, model).is_empty();
        let budget = self
            .view
            .state
            .providers
            .iter()
            .any(|p| p.id == scope && p.metered());
        ui.separator();
        // Leave room for both the draft and recovery actions on a narrow desktop.
        let pair_meters = plan && budget && ui.available_width() >= 226.;
        for (menu, icon, title, available) in [
            (
                ComposerMenu::ResponseSettings,
                Icon::Brain,
                "Response settings",
                true,
            ),
            (ComposerMenu::RunOn, Icon::Screen, "Run on", true),
            (ComposerMenu::PlanUsage, Icon::Cycle, "Plan usage", plan && !pair_meters),
            (ComposerMenu::Budget, Icon::Plan, "API budget", budget && !pair_meters),
        ] {
            if available && tool_row(ui, icon, title) {
                // Open on the next frame so the tap on this row doesn't dismiss the new popup.
                ComposerMenu::dismiss(ui.ctx());
                self.requested_composer_menu = Some(menu);
                ui.ctx().request_repaint();
            }
        }
        if pair_meters {
            ui.columns(2, |cols| {
                let menu = if tool_row(&mut cols[0], Icon::Cycle, "Plan usage") {
                    ComposerMenu::PlanUsage
                } else if tool_row(&mut cols[1], Icon::Plan, "API budget") {
                    ComposerMenu::Budget
                } else {
                    return;
                };
                ComposerMenu::dismiss(cols[0].ctx());
                self.requested_composer_menu = Some(menu);
                cols[0].ctx().request_repaint();
            });
        }
        ui.separator();
        if tool_row(ui, Icon::Plan, "Worklist") {
            ComposerMenu::dismiss(ui.ctx());
            self.open_worklist();
        }
        if tool_row(ui, Icon::Swarm, "Swarm workers") {
            ComposerMenu::dismiss(ui.ctx());
            self.show_swarm();
        }
        if self.can_recover_chat() && tool_row(ui, Icon::Undo, "Recover chat or files") {
            ComposerMenu::dismiss(ui.ctx());
            self.begin_recovery(None);
        }
    }
}

pub(super) fn tool_row(ui: &mut egui::Ui, icon: Icon, title: &str) -> bool {
    control(
        ui,
        icon,
        title,
        egui::vec2(ui.available_width(), 36.),
        false,
    )
    .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{
        apply_style,
        transcript_tests::{fixture, visible_text},
    };
    use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

    fn draw(
        ctx: &egui::Context,
        app: &mut Desktop,
        width: f32,
        height: f32,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        // Keep the window wide so the test exercises the chat column, not the screen breakpoint.
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1250., height))),
            events,
            ..Default::default()
        };
        ctx.data_mut(|d| d.remove::<Rect>(egui::Id::new("composer-tools-hit-target")));
        ctx.run(input, |ctx| {
            app.composer(ctx, egui::Rangef::new(140., 140. + width));
            // The chat normally draws this window after the composer.
            app.background_draft_panel(ctx);
        })
    }

    fn tools(ctx: &egui::Context) -> Option<Rect> {
        ctx.data(|data| data.get_temp(egui::Id::new("composer-tools-hit-target")))
    }

    #[test]
    fn composer_tracks_the_lane_and_keeps_the_toolbar_on_one_row() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 2);
        apply_style(&ctx, false, 22);
        app.view.state.model = "very-long-model-name-".repeat(20);
        app.view.vision.insert(app.view.state.model.clone());
        app.view.audio.insert(app.view.state.model.clone());
        app.draft = "Unsent".into();
        for (width, force, compact) in [
            (880., false, false),
            (340., false, true),
            (280., false, true),
            (470., false, true),
            (880., true, true),
            (880., false, false),
        ] {
            app.view.state.preferences.compact_composer = force;
            draw(&ctx, &mut app, width, 480., vec![]);
            let out = draw(&ctx, &mut app, width, 480., vec![]);
            let plus = tools(&ctx);
            assert_eq!(plus.is_some(), compact, "lane {width}, pinned {force}");
            let arrow = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(r)
                        if r.rect.width() == 39. && r.fill == crate::widgets::accent() =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .expect("send button");
            assert!(arrow.right() <= 140. + width);
            if let Some(plus) = plus {
                assert!((plus.center().y - arrow.center().y).abs() <= 1.);
                assert!(plus.left() >= 140. && plus.width() >= 36.);
                assert!(visible_text(&out, &app.view.state.model).is_some());
            }
        }
        assert_eq!(app.draft, "Unsent");
    }

    #[test]
    fn compact_composer_scrolls_to_recovery_above_a_software_keyboard() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 2);
        let frame = |app: &mut Desktop, events| draw(&ctx, app, 300., 300., events);
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        let pos = tools(&ctx).unwrap().center();
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let top = frame(&mut app, vec![]);
        let files = visible_text(&top, "Files").unwrap();
        assert!(visible_text(&top, "Recover chat or files").is_none());
        for _ in 0..10 {
            frame(
                &mut app,
                vec![
                    Event::PointerMoved(files),
                    Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0., -120.),
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let bottom = frame(&mut app, vec![]);
        let recovery = visible_text(&bottom, "Recover chat or files").unwrap();
        assert!(recovery.y < pos.y && recovery.y > 0.);
        assert!(visible_text(&bottom, "Message tools").is_some());
        app.go_back(&ctx);
        assert!(ComposerMenu::current(&ctx).is_none());
    }

    #[test]
    fn compact_composer_tools_open_settings_and_meters_without_submitting() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 2);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        app.draft = "Hold this thought".into();
        app.view.state.model = "@test/small".into();
        let chat = app.view.state.chat_id;
        app.view.state.thread.project = Some("a/Waterward".into());
        crate::reporting::record(
            &mut app.view.state,
            "@test/small",
            &crate::automation::Observation { input: 4200, ..Default::default() },
            Some(chat),
        );
        app.view.state.providers.push(
            serde_json::from_value(serde_json::json!({
                "id":"test", "name":"Test", "base":"https://example.com/v1",
                "protocol":"Responses", "models":["small"]
            }))
            .unwrap(),
        );
        app.view
            .state
            .automation
            .rules
            .push(crate::automation::Rule {
                scope: "test".into(),
                period: 18000,
                cap: 10,
                percent: 90,
                used: 3,
                reset: 0,
                pause: false,
            });
        let frame = |app: &mut Desktop, events| draw(&ctx, app, 340., 650., events);
        let click = |app: &mut Desktop, pos| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            frame(app, vec![]);
            frame(app, vec![])
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        for (title, menu) in [
            ("Response settings", ComposerMenu::ResponseSettings),
            ("Plan usage", ComposerMenu::PlanUsage),
            ("API budget", ComposerMenu::Budget),
        ] {
            let plus = tools(&ctx).unwrap();
            let choices = click(&mut app, plus.center());
            if crate::computer_use::SUPPORTED {
                assert!(visible_text(&choices, "Background draft").is_some());
            }
            for item in [
                "Files",
                "Notes",
                "Another conversation",
                "Run on",
                "Worklist",
                "Swarm workers",
                "Recover chat or files",
            ] {
                let pos = visible_text(&choices, item).unwrap_or_else(|| panic!("Missing {item}"));
                assert!(pos.y < plus.top(), "{item} below menu");
            }
            let panel = click(&mut app, visible_text(&choices, title).unwrap());
            assert!(ComposerMenu::current(&ctx) == Some(menu), "{title}");
            assert!(visible_text(&panel, title).is_some());
            if matches!(menu, ComposerMenu::PlanUsage | ComposerMenu::Budget) {
                assert!(visible_text(&panel, "Waterward").is_some(), "{title}");
                assert!(visible_text(&panel, "4.2K  ·  100%").is_some(), "{title}");
            }
            app.go_back(&ctx);
            assert!(ComposerMenu::current(&ctx).is_none());
        }
        if crate::computer_use::SUPPORTED {
            let choices = click(&mut app, tools(&ctx).unwrap().center());
            click(&mut app, visible_text(&choices, "Background draft").unwrap());
            assert!(app.draft_ui.open);
            for _ in 0..10 {frame(&mut app,vec![]);}
            let opened=frame(&mut app,vec![]);
            assert!(visible_text(&opened,"Browser Link pages").is_some());
            assert!(visible_text(&opened,"Allow and start draft").is_some());
            app.go_back(&ctx);
            assert!(!app.draft_ui.open);
        }
        app.show_models();
        frame(&mut app, vec![]);
        assert!(ComposerMenu::current(&ctx) == Some(ComposerMenu::Models));
        click(&mut app, pos2(452., 15.));
        assert!(ComposerMenu::current(&ctx).is_none());
        assert_eq!(app.draft, "Hold this thought");
        assert!(commands.try_recv().is_err());
    }
}
