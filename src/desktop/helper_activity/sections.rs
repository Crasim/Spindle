//! Section positions belong to the current layout, never to the saved conversation.
use super::*;
use crate::desktop::transcript_rail;

#[derive(Default)]
pub(super) struct Outline {
    entries: Vec<(f32, String)>,
}

impl Outline {
    pub(super) fn mark(&mut self, turn: usize, y: f32, title: &str) {
        let title = title
            .split_whitespace()
            .take(24)
            .collect::<Vec<_>>()
            .join(" ");
        if !title.is_empty() {
            self.entries.push((
                y,
                format!("{turn} · {}", title.chars().take(120).collect::<String>()),
            ));
        }
    }

    pub(super) fn body(&mut self, ui: &mut egui::Ui, turn: usize, text: &str) {
        reader::Markdown::helper(ui, text, |y, heading| self.mark(turn, y, heading));
    }

    // Also make long prose without headings and expanded source files navigable.
    fn fill_gaps(&mut self, end: f32, height: f32) {
        let step = height.max(180.);
        let mut points = Vec::new();
        for (i, (y, label)) in self.entries.iter().enumerate() {
            let next = self.entries.get(i + 1).map_or(end, |e| e.0);
            if next - y < step * 1.5 {
                continue;
            }
            let mut part = 2;
            let mut at = y + step;
            while at < next - step * 0.5 {
                points.push((at, format!("{label} · part {part}")));
                at += step;
                part += 1;
            }
        }
        if !points.is_empty() {
            self.entries.extend(points);
            self.entries.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
    }
}

pub(super) fn transcript(
    ui: &mut egui::Ui,
    scope: egui::Id,
    live: bool,
    menu: Option<egui::Response>,
    render: impl FnOnce(&mut egui::Ui, &mut Outline),
) {
    let mut outline = Outline::default();
    let id = scope.with("helper-jump");
    let jump = ui.data_mut(|d| d.remove_temp::<usize>(id));
    let gutter = if menu.is_some() && ui.available_width() >= 260. {
        transcript_rail::GUTTER
    } else {
        0
    };
    let history = egui::Frame::new()
        .inner_margin(egui::Margin {
            left: gutter,
            ..egui::Margin::ZERO
        })
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(scope)
                .auto_shrink([false, false])
                .animated(jump.is_none())
                .stick_to_bottom(live && jump.is_none())
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    render(ui, &mut outline);
                    outline.fill_gaps(ui.cursor().top(), ui.clip_rect().height());
                    if let Some((y, _)) = jump.and_then(|i| outline.entries.get(i)) {
                        let pos = egui::pos2(ui.max_rect().left(), *y);
                        ui.scroll_to_rect(
                            egui::Rect::from_min_size(pos, egui::Vec2::splat(1.)),
                            Some(egui::Align::Min),
                        );
                    }
                })
        })
        .inner;
    let Some(menu) = menu else { return };
    let viewport = history.inner_rect;
    let active = outline
        .entries
        .partition_point(|(y, _)| *y <= viewport.top() + 6.)
        .saturating_sub(1);
    let mut picked = None;
    if gutter > 0 && history.content_size.y > viewport.height() + 1. {
        let mut rail = ui.new_child(egui::UiBuilder::new().id_salt(scope.with("marks")));
        let mut track = viewport;
        track.set_right(viewport.left());
        track.set_left(viewport.left() - f32::from(gutter));
        rail.set_clip_rect(track.intersect(ui.clip_rect()));
        picked = transcript_rail::marks(
            &rail,
            track,
            scope,
            outline.entries.len(),
            active,
            "section",
            |i| outline.entries[i].1.clone(),
        );
    }

    let popup = scope.with("sections");
    if menu.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    egui::popup::popup_above_or_below_widget(
        ui,
        popup,
        &menu,
        egui::AboveOrBelow::Below,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_width((ui.ctx().screen_rect().width() - 42.).clamp(100., 340.));
            egui::ScrollArea::vertical().max_height(320.).show_rows(
                ui,
                30.,
                outline.entries.len(),
                |ui, range| {
                    for i in range {
                        let title = &outline.entries[i].1;
                        if ui
                            .add_sized(
                                [ui.available_width(), 30.],
                                egui::Button::new(title).truncate().selected(i == active),
                            )
                            .on_hover_text(title)
                            .clicked()
                        {
                            picked = Some(i);
                        }
                    }
                },
            );
        },
    );
    if let Some(index) = picked {
        ui.memory_mut(|m| m.close_popup());
        ui.data_mut(|data| data.insert_temp(id, index));
        ui.ctx().request_repaint();
    }
}
