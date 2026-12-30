use super::{accent, ink, muted, narrow};
use crate::state::State;
use eframe::egui::{self, Rect, Sense, pos2, vec2};

pub(super) const GUTTER: i8 = 18;
const MARK_PITCH: f32 = 13.;

#[derive(Default)]
pub(super) struct Rail {
    prompts: Vec<usize>,
    indexed: usize,
    pub jump: Option<usize>,
}

impl Rail {
    pub fn invalidate_from(&mut self, index: usize) {
        self.indexed = self.indexed.min(index);
        self.prompts
            .truncate(self.prompts.partition_point(|row| *row < index));
        if self.jump.is_some_and(|row| row >= index) {
            self.jump = None;
        }
    }

    pub fn index(&mut self, state: &State) {
        if self.indexed > state.history.len() {
            self.invalidate_from(state.history.len());
        }
        if self.indexed == state.history.len() {
            return;
        }
        let mut results = state.thread.tool_results.range(self.indexed..).peekable();
        for row in self.indexed..state.history.len() {
            if results.next_if(|&&i| i == row).is_none() && state.history[row].is_user() {
                self.prompts.push(row);
            }
        }
        self.indexed = state.history.len();
    }

    pub fn gutter(&self, ui: &egui::Ui) -> i8 {
        if self.prompts.len() > 1
            && !narrow(ui.ctx())
            && ui.available_width() >= 340.
            && ui.available_height() >= 68.
        {
            GUTTER
        } else {
            0
        }
    }

    pub fn show(&mut self, ui: &egui::Ui, state: &State, viewport: Rect, visible_row: usize) {
        let active = self
            .prompts
            .partition_point(|row| *row <= visible_row)
            .saturating_sub(1);
        if let Some(index) = marks(
            ui,
            viewport,
            egui::Id::new(state.chat_id),
            self.prompts.len(),
            active,
            "prompt",
            |index| preview(state, self.prompts[index]),
        ) {
            self.jump = Some(self.prompts[index]);
        }
    }
}

// Both transcript types use the same grouped marks, hover previews and jump picker.
pub(super) fn marks(
    ui: &egui::Ui,
    viewport: Rect,
    scope: egui::Id,
    count: usize,
    active: usize,
    kind: &str,
    preview: impl Fn(usize) -> String,
) -> Option<usize> {
    let pitch = if super::mobile_navigation(ui.ctx()) {
        26.
    } else {
        MARK_PITCH
    };
    let mut picked_mark = None;
    let available = (viewport.height() - 24.).clamp(0., 624.);
    let marks = count.min((available / pitch) as usize);
    if marks < 2 {
        return None;
    }
    let track = Rect::from_center_size(
        pos2(viewport.center().x, viewport.center().y),
        vec2(f32::from(GUTTER), marks as f32 * pitch),
    );
    let popup_open = ui.memory(|m| m.any_popup_open());
    for mark in 0..marks {
        let start = mark * count / marks;
        let end = (mark + 1) * count / marks;
        let rows = start..end;
        let on_screen = (start..end).contains(&active);
        let rect = Rect::from_min_size(
            track.left_top() + vec2(0., mark as f32 * pitch),
            vec2(track.width(), pitch),
        );
        let id = ui.make_persistent_id(("conversation-mark", scope, start));
        let response = ui.interact(rect, id, Sense::click());
        let emphasized = on_screen || response.hovered() || response.has_focus();
        let color = if on_screen {
            accent()
        } else if emphasized {
            ink()
        } else {
            muted().gamma_multiply(0.65)
        };
        ui.painter().rect_filled(
            Rect::from_center_size(
                rect.center(),
                vec2(
                    if emphasized { 11. } else { 6. },
                    if on_screen { 3. } else { 2. },
                ),
            ),
            1.,
            color,
        );
        let label = || {
            if rows.len() == 1 {
                format!("Jump to {kind} {}", start + 1)
            } else {
                format!("{kind}s {}–{}", start + 1, end)
            }
        };
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, true, on_screen, label())
        });
        if rows.len() == 1 {
            if response.clicked() {
                picked_mark = Some(start);
            }
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    ui.label(preview(start));
                });
            continue;
        }
        let popup = id.with("prompts");
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup));
        }
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                ui.label(label());
            });
        if !popup_open && !response.clicked() {
            continue;
        }
        let above = if rect.center().y > viewport.center().y {
            egui::AboveOrBelow::Above
        } else {
            egui::AboveOrBelow::Below
        };
        if let Some(Some(row)) = egui::popup::popup_above_or_below_widget(
            ui,
            popup,
            &response,
            above,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_width((ui.ctx().screen_rect().width() - 32.).clamp(80., 280.));
                let mut picked = None;
                egui::ScrollArea::vertical().max_height(242.).show_rows(
                    ui,
                    27.,
                    rows.len(),
                    |ui, range| {
                        for row in range.map(|n| start + n) {
                            if ui
                                .add_sized(
                                    [ui.available_width(), 27.],
                                    egui::Button::new(preview(row)).truncate(),
                                )
                                .clicked()
                            {
                                picked = Some(row);
                            }
                        }
                    },
                );
                picked
            },
        ) {
            ui.memory_mut(|memory| memory.close_popup());
            picked_mark = Some(row);
        }
    }
    if picked_mark.is_some() {
        ui.ctx().request_repaint();
    }
    picked_mark
}

fn preview(state: &State, row: usize) -> String {
    let mut words = state.history[row].content.split_whitespace();
    let mut caption = String::new();
    for word in &mut words {
        if !caption.is_empty() {
            caption.push(' ');
        }
        caption.push_str(&word[..word.floor_char_boundary(132)]);
        if caption.len() >= 132 {
            caption.truncate(caption.floor_char_boundary(128));
            caption.push('…');
            break;
        }
    }
    if caption.is_empty() {
        "Image or file attachment".into()
    } else {
        caption
    }
}
