use super::*;

// Budget each name independently so the destination never disappears,
// keeping suffixes such as parameter counts and quantization visible.
pub(super) fn model_label(
    ui: &egui::Ui,
    old: &str,
    new: &str,
    fallback: bool,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let prefix = if fallback { "Fallback · " } else { "" };
    let layout = |text: String| {
        ui.painter()
            .layout_no_wrap(text, egui::FontId::proportional(12.), muted())
    };
    let measure = |s: &str| layout(s.to_owned()).size().x;
    let available = (width - measure(&format!("{prefix} → "))).max(0.);
    let fit = |name: &str, budget: f32| {
        if measure(name) <= budget {
            return name.to_owned();
        }
        let chars: Vec<_> = name.chars().collect();
        let mut best = "…".to_owned();
        let mut low = 1;
        let mut high = chars.len();
        while low < high {
            let n = (low + high) / 2;
            let tail = n / 3;
            let candidate = chars[..n - tail]
                .iter()
                .chain([&'…'])
                .chain(&chars[chars.len() - tail..])
                .collect::<String>();
            if measure(&candidate) <= budget {
                best = candidate;
                low = n + 1;
            } else {
                high = n;
            }
        }
        best
    };
    let left = fit(old, available - measure(new).min(available * 0.5));
    let right = fit(new, available - measure(&left));
    layout(format!("{prefix}{left} → {right}"))
}

// A row can disappear between frames, e.g. a page is virtualized, a tool
// group folds or a different chat opens. Don't leave a hidden popup active.
const ROW_POPUP: &str = "spindle-transcript-popup";

pub(super) fn dismiss_hidden_popup(ctx: &egui::Context) {
    let key = egui::Id::new(ROW_POPUP);
    if let Some((id, pass)) = ctx.data(|d| d.get_temp::<(egui::Id, u64)>(key))
        && pass != ctx.cumulative_pass_nr()
    {
        ctx.data_mut(|d| d.remove::<(egui::Id, u64)>(key));
        ctx.memory_mut(|mem| {
            if mem.is_popup_open(id) {
                mem.close_popup();
            }
        });
    }
}

pub(super) fn popup<R>(
    ui: &egui::Ui,
    id: egui::Id,
    button: &egui::Response,
    width: f32,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    if !ui.is_rect_visible(button.rect) || !ui.memory(|mem| mem.is_popup_open(id)) {
        return None;
    }
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::new(ROW_POPUP), (id, pass)));
    let screen = ui.ctx().screen_rect();
    let above = button.rect.top() - screen.top();
    let below = screen.bottom() - button.rect.bottom();
    let side = if above > below {
        egui::AboveOrBelow::Above
    } else {
        egui::AboveOrBelow::Below
    };
    egui::popup_above_or_below_widget(
        ui,
        id,
        button,
        side,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_width(width.min(screen.width() - 28.).max(1.));
            ui.spacing_mut().item_spacing.y = 2.;
            egui::ScrollArea::vertical()
                .max_height((above.max(below) - 20.).max(40.))
                .auto_shrink([false, true])
                .show(ui, body)
                .inner
        },
    )
}

impl Desktop {
    fn enter_focus_mode(&mut self) {
        let chat = self.view.state.chat_id;
        self.overview = None;
        self.focus_mode = Some((chat, std::mem::take(&mut self.reader.open)));
        self.reader.preview.hide();
        self.reader.browser.hide();
    }

    pub(super) fn exit_focus_mode(&mut self) {
        if let Some((chat, restore_reader)) = self.focus_mode.take()
            && self.page == Page::Chat
            && self.view.state.chat_id == chat
        {
            self.reader.open |= restore_reader;
        }
    }

    pub(super) fn update_conversation_mode(&mut self, ctx: &egui::Context) {
        let chat = self.view.state.chat_id;
        let available = self.page == Page::Chat && !self.drawer && !self.has_detail_panel();
        if !available || self.overview != Some(chat) {
            self.overview = None;
        }
        if !available
            || self.reader.open
            || self.focus_mode.is_some_and(|(id, _)| id != chat)
            || self.view.state.bobbins.runs.contains_key(&chat)
        {
            self.focus_mode = None;
        }
        if !available || ctx.memory(|mem| mem.any_popup_open()) {
            return;
        }
        let shortcut = ctx.input_mut(|i| {
            i.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::Space,
            )
        });
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if self.focus_mode.is_some() && (shortcut || escape) {
            self.exit_focus_mode();
        } else if shortcut
            && !self.view.state.bobbins.runs.contains_key(&chat)
            && !(narrow(ctx) && self.reader.open)
        {
            self.enter_focus_mode();
        } else if escape {
            self.overview = None;
        }
    }

    pub(super) fn conversation_overview(&mut self, ui: &mut egui::Ui) {
        if self.focus_mode.is_some() {
            return;
        }
        let chat = self.view.state.chat_id;
        let bobbin = self.view.state.bobbins.runs.contains_key(&chat);
        let open = self.overview == Some(chat);
        let running = self
            .view
            .state
            .thread
            .helper_runs
            .iter()
            .any(|run| run.status == crate::state::HelperStatus::Running);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.spacing_mut().interact_size.y = 32.;
            let (rect, overview) =
                ui.allocate_exact_size(egui::vec2(91., 32.), egui::Sense::click());
            let fill = if open {
                highlight()
            } else if overview.hovered() || overview.has_focus() {
                hover()
            } else {
                raised()
            };
            ui.painter().rect_filled(rect, 9, fill);
            let mut row = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(egui::vec2(9., 0.)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            disclosure(&mut row, open, if open { accent() } else { muted() });
            row.painter().text(
                row.cursor().left_center(),
                egui::Align2::LEFT_CENTER,
                "Overview",
                egui::FontId::proportional(14.),
                ink(),
            );
            overview.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Overview")
            });
            let overview = overview
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Conversation summary, branches and helper activity");
            if running {
                ui.painter().circle_filled(
                    overview.rect.right_top() + egui::vec2(-3., 3.),
                    4.,
                    accent(),
                );
            }
            if overview.clicked() {
                self.overview = (!open).then_some(chat);
            }
            if !bobbin {
                let focus = small_control(ui, Icon::Focus, "Focus mode · Ctrl+Shift+Space", false);
                #[cfg(test)]
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::new("focus-mode-button"), focus.rect));
                if focus.clicked() {
                    self.enter_focus_mode();
                    ui.ctx().request_repaint();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.run_on_picker(ui)
                });
            }
        });
        if self.overview == Some(chat) {
            egui::Frame::new()
                .fill(panel())
                .corner_radius(10)
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt(("conversation-overview", chat))
                        .max_height((ui.available_height() * 0.45).clamp(56., 340.))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().interact_size.y = 32.;
                                ui.spacing_mut().button_padding.x = 7.;
                                ui.spacing_mut().item_spacing.x = 6.;
                                if ui
                                    .button("Summary")
                                    .on_hover_text("Open this session’s plan and activity")
                                    .clicked()
                                {
                                    self.reader.open = true;
                                    self.reader.tab = side_tabs::Tab::Plan;
                                    self.overview = None;
                                }
                                self.branch_picker(ui);
                                if !bobbin && ui.button("Worklist").clicked() {
                                    self.open_worklist();
                                }
                                if ui
                                    .button("Details")
                                    .on_hover_text("Session details")
                                    .clicked()
                                {
                                    self.details = true;
                                    self.overview = None;
                                }
                            });
                            if let Some(step) =
                                self.view.state.thread.steps.iter().find(|s| !s.done)
                            {
                                ui.add(egui::Label::new(&step.text).truncate())
                                    .on_hover_text(&step.text);
                            }
                            if let Some(id) =
                                helper_activity::show(ui, chat, &self.view.state.thread.helper_runs)
                            {
                                self.reader.open_helper(chat, id);
                                self.overview = None;
                            }
                            self.branch_conflicts(ui);
                        });
                });
        }
        self.build_outputs(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_model_transitions_keep_both_names_on_one_line() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for width in [185., 245., 380.] {
                    for fallback in [false, true] {
                        let label = model_label(
                            ui,
                            "inkling-2-mini-long-name-q4_k_m",
                            "different-model-with-long-name:cloud",
                            fallback,
                            width,
                        );
                        assert!(label.size().x <= width + 1., "{}", label.text());
                        assert_eq!(label.rows.len(), 1);
                        let (a, b) = label.text().split_once(" → ").unwrap();
                        assert!(a.contains("in") && b.starts_with("di"), "{}", label.text());
                    }
                }
            });
        });
    }
}
