use super::*;

#[cfg(test)]
mod tests;
use egui::{RichText, Ui};

#[derive(Default)]
pub(in crate::desktop) struct Panel {
    popup: Option<Popup>,
    capture: Option<Action>,
    conflict: Option<(Action, Action, String)>,
    filter: String,
    feedback: String,
    reset: bool,
}

#[derive(Default)]
struct Popup {
    guide: bool,
    all: bool,
    query: String,
    selected: usize,
    focus: bool,
    previous: Option<egui::Id>,
}

impl Panel {
    pub(in crate::desktop) fn active(&self) -> bool {
        self.popup.is_some() || self.capture.is_some() || self.conflict.is_some()
    }
    pub(in crate::desktop) fn dismiss(&mut self) -> bool {
        let active = self.active();
        self.popup = None;
        self.cancel_edit();
        active
    }
    fn cancel_edit(&mut self) {
        self.capture = None;
        self.conflict = None;
        self.reset = false;
        self.feedback.clear();
    }
}

fn matches(query: &str, title: &str, keys: &str, terms: &str) -> bool {
    let search = format!("{title} {keys} {terms}").to_lowercase();
    query.split_whitespace().all(|q| search.contains(q))
}

fn clear_keys(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            !matches!(
                e,
                Event::Key { .. }
                    | Event::Text(_)
                    | Event::Paste(_)
                    | Event::Copy
                    | Event::Cut
                    | Event::Ime(_)
            )
        })
    });
}

fn reference(p: &Preferences) -> [(&'static str, &'static str); 11] {
    [
        (
            "Send while idle",
            if p.enter_sends {
                "Enter or Ctrl+Enter"
            } else {
                "Ctrl+Enter"
            },
        ),
        (
            "New line",
            if p.enter_sends {
                "Shift+Enter"
            } else {
                "Enter or Shift+Enter"
            },
        ),
        (
            if p.enhancement_workflows {
                "Send follow-up"
            } else {
                "Steer active task"
            },
            if p.enter_steers {
                "Enter"
            } else {
                "Ctrl+Enter"
            },
        ),
        (
            "Queue while working",
            if p.enter_steers {
                "Ctrl+Enter"
            } else {
                "Enter"
            },
        ),
        ("Select all", "Ctrl+A"),
        ("Copy selection", "Ctrl+C"),
        ("Paste", "Ctrl+V"),
        ("Zoom in or out", "Ctrl+Plus / Minus"),
        ("Zoom with mouse", "Ctrl+Scroll"),
        ("Navigate results", "↑ ↓ · Enter"),
        ("Dismiss or stop computer use", "Esc"),
    ]
}

impl Desktop {
    pub(in crate::desktop) fn open_commands(&mut self, ctx: &egui::Context, guide: bool) {
        let previous = ctx.memory_mut(|m| {
            m.close_popup();
            m.focused()
        });
        self.shortcuts.cancel_edit();
        self.shortcuts.popup = Some(Popup {
            guide,
            focus: true,
            previous,
            ..Default::default()
        });
        ctx.request_repaint();
    }

    // Called before any normal accelerators, including full exit. The
    // emergency computer-use Escape handler always runs before this.
    pub(in crate::desktop) fn keyboard_input(&mut self, ctx: &egui::Context) {
        if self.page != Page::Settings
            || self.settings_nav.index
            || self.settings_nav.section != Section::Shortcuts
        {
            self.shortcuts.cancel_edit();
        }
        if self.shortcuts.capture.is_some() || self.shortcuts.conflict.is_some() {
            self.capture_input(ctx);
            clear_keys(ctx);
            return;
        }
        if self.shortcuts.popup.is_none() {
            let editing = ctx.wants_keyboard_input() || ctx.memory(|m| m.any_popup_open());
            let pressed = ctx.input(|i| {
                i.events.iter().find_map(|event| {
                    let Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        repeat: false,
                        ..
                    } = event
                    else {
                        return None;
                    };
                    let chord = Chord::new(*key, *modifiers);
                    if !chord.ctrl
                        && !chord.alt
                        && !matches!(key, Key::ArrowLeft | Key::ArrowRight)
                        && !(Key::F1..=Key::F12).contains(key)
                    {
                        return None;
                    }
                    let a = Action::owner(&self.view.state.preferences, chord)?;
                    // Leave lifecycle commands, editing and widget navigation to their owners.
                    if matches!(a, Action::Quit | Action::Focus | Action::ZoomReset)
                        || a.scope() == Scope::Review && editing
                    {
                        return None;
                    }
                    Some(a)
                })
            });
            if let Some(a) = pressed
                && self.available(ctx, a)
                && self.take_hotkey(ctx, a)
            {
                self.run_action(ctx, a);
            }
        }
        if let Some(popup) = self.shortcuts.popup.take() {
            self.command_window(ctx, popup);
            clear_keys(ctx);
        }
    }

    fn command_window(&mut self, ctx: &egui::Context, mut popup: Popup) {
        let escaped = ctx.input(|i| i.key_pressed(Key::Escape));
        let mut close = escaped;
        for key in [Action::Palette, Action::Guide] {
            if self.take_hotkey(ctx, key) {
                if popup.guide == (key == Action::Guide) {
                    close = true;
                } else {
                    popup.guide = !popup.guide;
                    popup.selected = 0;
                    popup.focus = true;
                }
            }
        }
        let (up, down, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        let mut launch = None;
        let mut edit = None;
        let mut customize = false;
        let mut search_id = None;
        let modal = egui::Modal::new(egui::Id::new("spindle-command-center")).show(ctx, |ui| {
            let size = ctx.screen_rect().size();
            ui.set_width((size.x - 48.).clamp(145., 560.));
            ui.horizontal(|ui| {
                let commands = ui.selectable_value(&mut popup.guide, false, "Commands");
                let shortcuts = ui.selectable_value(&mut popup.guide, true, "Shortcuts");
                if commands.changed() || shortcuts.changed() {
                    popup.selected = 0;
                    popup.focus = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= crate::widgets::close_button(ui, "Close").clicked();
                });
            });
            ui.add_space(6.);
            let width = ui.available_width();
            let search = self.android_ime.field(
                ui,
                "command-filter",
                &mut popup.query,
                Default::default(),
                |field| {
                    field
                        .hint_text(if popup.guide {
                            "Search shortcuts or keys"
                        } else {
                            "Find a command"
                        })
                        .desired_width((width - 18.).max(45.))
                        .margin(egui::Margin::symmetric(8, 7))
                },
            );
            search_id = Some(search.id);
            if popup.focus {
                search.request_focus();
                popup.focus = false;
            }
            if search.changed() {
                popup.selected = 0;
            }
            if popup.guide {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut popup.all, false, "This view");
                    ui.selectable_value(&mut popup.all, true, "All shortcuts");
                });
            }
            let q = popup.query.trim().to_lowercase();
            let prefs = &self.view.state.preferences;
            let mut actions: Vec<_> = Action::ALL
                .iter()
                .copied()
                .filter(|&a| {
                    let offered = if popup.guide {
                        a.supported()
                            && (popup.all || self.relevant(a))
                            && (!a.key(prefs).is_empty() || a.scope() != Scope::Anywhere)
                    } else {
                        self.available(ctx, a) && a != Action::Palette
                    };
                    offered
                        && matches(
                            &q,
                            a.title(),
                            a.key(prefs),
                            &format!("{} {}", a.context(), a.terms()),
                        )
                })
                .collect();
            actions.sort_by_key(|a| {
                (
                    !a.title().to_lowercase().starts_with(&q),
                    !self.relevant(*a),
                    a.scope() == Scope::Anywhere,
                )
            });
            let len = actions.len();
            if len > 0 {
                popup.selected = popup.selected.min(len - 1);
                if down {
                    popup.selected = (popup.selected + 1) % len;
                }
                if up {
                    popup.selected = (popup.selected + len - 1) % len;
                }
            }
            ui.add_space(5.);
            let height = (size.y - 204.).clamp(65., 390.);
            egui::ScrollArea::vertical()
                .id_salt(("command-results", popup.guide))
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut any = false;
                    for (index, &action) in actions.iter().enumerate() {
                        let selected = index == popup.selected;
                        let key = action.key(prefs);
                        let row = command_row(
                            ui,
                            action.title(),
                            if popup.guide && key.is_empty() {
                                "Assign"
                            } else {
                                key
                            },
                            selected,
                        );
                        if selected && (down || up || search.changed()) {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() || selected && enter {
                            if popup.guide {
                                edit = Some(action);
                            } else {
                                launch = Some(action);
                            }
                        }
                        any = true;
                    }
                    if popup.guide {
                        for (label, key) in reference(prefs) {
                            if matches(&q, label, key, "editing") {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(label);
                                    ui.monospace(key);
                                });
                                any = true;
                            }
                        }
                    }
                    if !any {
                        ui.weak("No matches. Try another word or key.");
                    }
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Customize shortcuts").clicked() {
                    customize = true;
                }
                ui.weak(if popup.guide {
                    "Select an action to edit"
                } else {
                    "↑ ↓  Navigate   Enter  Run   Esc  Close"
                });
            });
        });
        if close
            || modal.backdrop_response.clicked()
            || launch.is_some()
            || edit.is_some()
            || customize
        {
            ctx.memory_mut(|m| {
                if let Some(id) = search_id {
                    m.surrender_focus(id);
                }
                if launch.is_none()
                    && !customize
                    && edit.is_none()
                    && let Some(id) = popup.previous
                {
                    m.request_focus(id);
                }
            });
            if !close {
                if customize || edit.is_some() {
                    self.shortcuts.filter =
                        edit.map_or(String::new(), |a: Action| a.title().to_owned());
                    self.run_action(ctx, Action::Customize);
                } else if let Some(a) = launch {
                    self.run_action(ctx, a);
                }
            }
        } else {
            self.shortcuts.popup = Some(popup);
        }
    }

    fn save_binding(&mut self, a: Action, key: String, replace: Option<Action>) {
        let bindings = &mut self.view.state.preferences.keyboard_shortcuts;
        if let Some(other) = replace {
            bindings.insert(other.id().to_owned(), String::new());
        }
        if key == a.default_key() {
            bindings.remove(a.id());
        } else {
            bindings.insert(a.id().to_owned(), key);
        }
        self.shortcuts.cancel_edit();
        self.send_shortcuts();
    }
    fn send_shortcuts(&mut self) {
        self.send(format!(
            "/preferences {}",
            serde_json::to_string(&self.view.state.preferences).expect("Serialize preferences")
        ));
    }
    fn propose(&mut self, a: Action, key: &str) {
        if let Some(chord) = Chord::parse(key)
            && let Some(owner) =
                Action::owner(&self.view.state.preferences, chord).filter(|o| *o != a)
        {
            self.shortcuts.capture = None;
            self.shortcuts.conflict = Some((a, owner, key.to_owned()));
            self.shortcuts.feedback.clear();
            return;
        }
        self.save_binding(a, key.to_owned(), None);
    }
    fn capture_input(&mut self, ctx: &egui::Context) {
        let key = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } => Some(Chord::new(*key, *modifiers)),
                _ => None,
            })
        });
        if let Some(chord) = key {
            if chord.key == Key::Escape {
                self.shortcuts.cancel_edit();
            } else if let Some(action) = self.shortcuts.capture {
                match chord.validate() {
                    Ok(()) => self.propose(action, &chord.label()),
                    Err(problem) => self.shortcuts.feedback = problem.to_owned(),
                }
            }
        }
    }

    pub(in crate::desktop) fn shortcut_settings(&mut self, ui: &mut Ui) {
        ui.heading("Keyboard shortcuts");
        ui.weak("Changes stay on this device. Select a key to change it. Esc cancels.");
        ui.horizontal_wrapped(|ui| {
            for action in [Action::Guide, Action::Palette] {
                if ui
                    .button(action.title())
                    .on_hover_text(self.hint(action, action.title()))
                    .clicked()
                {
                    self.open_commands(ui.ctx(), action == Action::Guide);
                }
            }
            if !self.view.state.preferences.keyboard_shortcuts.is_empty()
                && ui.button("Restore defaults…").clicked()
            {
                self.shortcuts.cancel_edit();
                self.shortcuts.reset = true;
            }
        });
        if self.shortcuts.reset {
            ui.horizontal_wrapped(|ui| {
                ui.label("Remove all custom shortcuts on this device?");
                if ui.button("Restore defaults").clicked() {
                    self.view.state.preferences.keyboard_shortcuts.clear();
                    self.shortcuts.reset = false;
                    self.send_shortcuts();
                }
                if ui.button("Cancel").clicked() {
                    self.shortcuts.reset = false;
                }
            });
        }
        ui.add_space(6.);
        let width = ui.available_width();
        self.android_ime.field(
            ui,
            "shortcut-filter",
            &mut self.shortcuts.filter,
            Default::default(),
            |field| {
                field
                    .hint_text("Filter by action or key")
                    .desired_width((width - 14.).max(40.))
            },
        );
        let q = self.shortcuts.filter.trim().to_lowercase();
        let mut last = None;
        for &a in Action::ALL {
            let binding = a.key(&self.view.state.preferences).to_owned();
            if !a.supported()
                || !matches(
                    &q,
                    a.title(),
                    &binding,
                    &format!("{} {}", a.context(), a.terms()),
                )
            {
                continue;
            }
            if last != Some(a.scope()) {
                ui.add_space(9.);
                ui.strong(a.context());
                last = Some(a.scope());
            }
            ui.push_id(a, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [
                            if width > 500. {
                                205.
                            } else {
                                (width - 10.).max(60.)
                            },
                            23.,
                        ],
                        egui::Label::new(a.title()).wrap(),
                    );
                    let label = if self.shortcuts.capture == Some(a) {
                        "Press keys…"
                    } else if binding.is_empty() {
                        "Assign"
                    } else {
                        &binding
                    };
                    if ui.button(RichText::new(label).monospace()).clicked() {
                        self.shortcuts.cancel_edit();
                        self.shortcuts.capture = Some(a);
                        ui.memory_mut(|m| m.stop_text_input());
                    }
                    if !binding.is_empty() && ui.small_button("Clear").clicked() {
                        self.propose(a, "");
                    }
                    if binding != a.default_key() && ui.small_button("Reset").clicked() {
                        self.propose(a, a.default_key());
                    }
                });
                if self.shortcuts.capture == Some(a) {
                    ui.horizontal_wrapped(|ui| {
                        if self.shortcuts.feedback.is_empty() {
                            ui.weak("Press Ctrl or Alt with a key, or F1–F12.");
                        } else {
                            ui.colored_label(ui.visuals().warn_fg_color, &self.shortcuts.feedback);
                        }
                        if ui.button("Cancel").clicked() {
                            self.shortcuts.cancel_edit();
                        }
                    });
                }
                if let Some((target, owner, key)) = self
                    .shortcuts
                    .conflict
                    .clone()
                    .filter(|(target, _, _)| *target == a)
                {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "{key} is assigned to {}. Move it to {}?",
                            owner.title(),
                            target.title()
                        ),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Move shortcut").clicked() {
                            self.save_binding(target, key, Some(owner));
                        }
                        if ui.button("Cancel").clicked() {
                            self.shortcuts.cancel_edit();
                        }
                    });
                }
            });
            ui.separator();
        }
        if last.is_none() {
            ui.weak("No matching actions.");
        }
        if matches(
            &q,
            "Message shortcuts",
            "Enter Ctrl+Enter",
            "queue send conversation",
        ) && ui
            .link("Configure Enter and Ctrl+Enter in Conversations")
            .clicked()
        {
            self.open_section(Section::Conversation);
        }
    }
}

fn command_row(ui: &mut Ui, title: &str, key: &str, selected: bool) -> egui::Response {
    let width = ui.available_width();
    let narrow = width < 335. && !key.is_empty();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, if narrow { 48. } else { 33. }),
        egui::Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    if ui.is_rect_visible(rect) {
        if response.hovered() || selected {
            ui.painter().rect_filled(
                rect,
                6.,
                if response.hovered() {
                    ui.visuals().widgets.hovered.bg_fill
                } else {
                    ui.visuals().selection.bg_fill
                },
            );
        }
        let key_font = egui::FontId::monospace(12.);
        let key_galley =
            ui.painter()
                .layout_no_wrap(key.to_owned(), key_font, ui.visuals().text_color());
        let pad = 8.;
        let label_space = width
            - 2. * pad
            - if narrow || key.is_empty() {
                0.
            } else {
                key_galley.size().x + 12.
            };
        let mut label = egui::text::LayoutJob::simple_singleline(
            title.to_owned(),
            egui::FontId::proportional(14.),
            ui.visuals().text_color(),
        );
        label.wrap.max_width = label_space.max(1.);
        label.wrap.max_rows = 1;
        let label = ui.painter().layout_job(label);
        let start = rect.left() + pad;
        let y = if narrow {
            rect.top() + 5.
        } else {
            rect.center().y - label.size().y / 2.
        };
        ui.painter()
            .galley(egui::pos2(start, y), label, ui.visuals().text_color());
        let at = if narrow {
            egui::pos2(start, rect.top() + 26.)
        } else {
            egui::pos2(
                rect.right() - pad - key_galley.size().x,
                rect.center().y - key_galley.size().y / 2.,
            )
        };
        ui.painter()
            .galley(at, key_galley, ui.visuals().text_color());
    }
    response.on_hover_text(title)
}
