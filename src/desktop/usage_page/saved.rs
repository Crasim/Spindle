//! All saved chats, including conversations from before the reporting ledger.
use super::{egui, grouped, project_label, ranking};
use crate::{project_usage::Analytics, projects::Project, state::State};

#[derive(Default)]
pub(super) struct Browser {
    pub(super) query: String,
    offset: usize,
    pub(super) selected: Option<u64>,
}

impl Browser {
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        state: &State,
        recent: &[Project],
        analytics: &mut Analytics,
    ) -> Option<u64> {
        if let Some(id) = self.selected
            && let Some((thread, history)) = state.thread_data(id)
        {
            ui.strong(thread.label(history));
            ui.weak(format!(
                "{} · #{id}",
                project_label(thread.project.as_deref(), recent)
            ));
            let open = ui
                .horizontal_wrapped(|ui| {
                    if ui.link("← Saved chats").clicked() {
                        self.selected = None;
                    }
                    ui.button("Open chat").clicked()
                })
                .inner;
            analytics.chat(ui, state, id);
            return open.then_some(id);
        }
        self.selected = None;
        ui.weak("All saved turns, including archived chats. Inherited messages are excluded. Imported counts are shown separately.");
        if ui
            .add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Find a chat, project or #ID")
                    .desired_width(ui.available_width()),
            )
            .changed()
        {
            self.offset = 0;
        }
        let query = self.query.trim().to_lowercase();
        let rows: Vec<_> = analytics
            .saved_chats(state)
            .iter()
            .filter(|r| ranking::matches_chat(state, recent, r.id, &query))
            .collect();
        if rows.is_empty() {
            ui.weak("No saved chats match.");
            return None;
        }
        let peak = rows.first().and_then(|r| r.tokens).unwrap_or(0).max(1);
        for row in &rows[ranking::page_range(ui, &mut self.offset, rows.len())] {
            let Some((thread, history)) = state.thread_data(row.id) else {
                continue;
            };
            ui.separator();
            let response = ui
                .horizontal(|ui| {
                    let count = row.tokens.map(grouped).unwrap_or_else(|| "—".into());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.strong(format!("{count} tokens"));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(thread.label(history))
                                    .color(ui.visuals().hyperlink_color),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                    })
                    .inner
                })
                .inner;
            if response.clicked() {
                self.selected = Some(row.id);
            }
            let mut caption = format!(
                "#{} · {}",
                row.id,
                project_label(thread.project.as_deref(), recent)
            );
            if let Some(imported) = row.imported {
                caption.push_str(&format!(" · {} imported", grouped(imported)));
            }
            ui.small(caption);
            let share = row.tokens.unwrap_or(0) as f64 / peak as f64;
            ui.add(
                egui::ProgressBar::new(share as f32)
                    .desired_height(4.)
                    .fill(super::colors()[1]),
            );
        }
        None
    }
}
