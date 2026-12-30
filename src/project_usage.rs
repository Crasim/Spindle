//! Project analytics are derived from saved history. They never debit a provider budget.
use crate::state::{State, ThreadInfo};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Imported {
    pub cached: Option<u64>,
    pub write: Option<u64>,
    pub reasoning: Option<u64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub seconds: Option<u64>,
    pub model: String,
}

#[derive(Default)]
struct Tokens {
    input: u64,
    output: u64,
    cached: Option<u64>,
    write: Option<u64>,
    reasoning: Option<u64>,
}

#[derive(Default)]
struct Usage {
    threads: usize,
    models: BTreeMap<String, Tokens>,
    calls: usize,
    messages: usize,
    input: Option<u64>,
    output: Option<u64>,
    spans: Vec<(i64, i64)>,
    imported: Imported,
    sources: usize,
}
fn add(sum: &mut Option<u64>, n: Option<u64>) {
    if let Some(n) = n {
        *sum = Some(sum.unwrap_or_default().saturating_add(n));
    }
}

impl Usage {
    fn record(&mut self, t: &ThreadInfo, messages: usize) {
        self.threads += 1;
        self.messages += messages;
        if t.imported_from.is_some() {
            self.sources += 1;
        }
        if let Some(i) = &t.imported_usage {
            add(&mut self.imported.input, i.input);
            add(&mut self.imported.output, i.output);
            add(&mut self.imported.cached, i.cached);
            add(&mut self.imported.write, i.write);
            add(&mut self.imported.reasoning, i.reasoning);
            add(&mut self.imported.seconds, i.seconds);
        }
        let first = t.forked_from.map_or(0, |(_, prefix)| prefix);
        for (_, turn) in t.turns.range(first..) {
            if let Some(first) = &turn.empty_retry {
                self.calls += 1;
                let counts = self.models.entry(first.model.clone()).or_default();
                counts.input = counts.input.saturating_add(first.input);
                counts.output = counts.output.saturating_add(first.output);
                add(&mut counts.cached, first.cached);
                add(&mut self.input, Some(first.input));
                add(&mut self.output, Some(first.output));
            }
            self.calls += 1;
            if turn.input > 0
                || turn.output > 0
                || turn.earlier_output > 0
                || turn.cached_input.is_some()
            {
                let counts = match self.models.get_mut(&turn.model) {
                    Some(c) => c,
                    None => self.models.entry(turn.model.clone()).or_default(),
                };
                counts.input = counts.input.saturating_add(turn.input);
                counts.output = counts
                    .output
                    .saturating_add(turn.output)
                    .saturating_add(turn.earlier_output);
                add(&mut counts.cached, turn.cached_input);
                add(&mut counts.write, turn.cache_write);
                add(&mut counts.reasoning, turn.reasoning_tokens);
            }
            if turn.input > 0 || turn.output > 0 || turn.earlier_output > 0 {
                add(&mut self.input, Some(turn.input));
                add(
                    &mut self.output,
                    Some(turn.output.saturating_add(turn.earlier_output)),
                );
            }
            if let (Some(a), Some(b)) = (turn.request_at, turn.reply_at)
                && a <= b
            {
                self.spans.push((a, b));
            }
        }
    }

    // A tool chain can reuse its original queue time. Merge overlaps, including
    // simultaneous work in sibling chats, rather than counting those seconds twice.
    fn elapsed(&mut self) -> Option<u64> {
        self.spans.sort_unstable();
        let (mut start, mut end) = *self.spans.first()?;
        let mut seconds = 0u64;
        for &(a, b) in &self.spans[1..] {
            if a > end {
                seconds = seconds.saturating_add(end.abs_diff(start));
                start = a
            }
            end = end.max(b);
        }
        Some(seconds.saturating_add(end.abs_diff(start)))
    }

    fn display(&mut self, ui: &mut egui::Ui, state: &State) {
        let elapsed = format_time(self.elapsed());
        let total = self
            .input
            .unwrap_or_default()
            .saturating_add(self.output.unwrap_or_default());
        ui.horizontal_wrapped(|ui| {
            let tokens = if self.input.is_some() {
                grouped(total)
            } else {
                "—".into()
            };
            ui.strong(format!("{tokens} tokens")).on_hover_text(
                "Reported usage on saved turns. Inherited turns on branches are excluded.",
            );
            ui.weak(format!(
                "{} messages · {} turns · {elapsed}",
                self.messages, self.calls
            ));
        });
        let mut rows: Vec<_> = self.models.iter().collect();
        rows.sort_by_key(|(_, counts)| std::cmp::Reverse(counts.total()));
        let peak = rows.first().map_or(1, |(_, counts)| counts.total().max(1));
        for (model, counts) in rows {
            let label = if model.is_empty() {
                "Unknown model".into()
            } else {
                state.model_label(model)
            };
            counts.chart(ui, &label, peak, total);
        }
        if self.sources != 0 {
            if self.imported.cached.is_some()
                || self.imported.write.is_some()
                || self.imported.reasoning.is_some()
            {
                ui.weak(format!(
                    "Imported detail · {} cache reads · {} writes · {} reasoning",
                    number(self.imported.cached),
                    number(self.imported.write),
                    number(self.imported.reasoning)
                ));
            }
            ui.weak(format!(
                "Imported   ·   {} estimated activity   ·   {} in / {} out",
                format_time(self.imported.seconds),
                number(self.imported.input),
                number(self.imported.output)
            ));
        }
    }
}
fn grouped(n: u64) -> String {
    let mut digits = n.to_string();
    for i in (1..digits.len()).rev().skip(2).step_by(3) {
        digits.insert(i, ',');
    }
    digits
}

impl Tokens {
    fn total(&self) -> u64 {
        self.input.saturating_add(self.output)
    }

    // Cached tokens are already included in input. Only subtract reported
    // hits, so partial cache reporting cannot inflate the model's bar.
    fn parts(&self) -> [u64; 3] {
        let cached = self.cached.unwrap_or_default().min(self.input);
        [self.input - cached, cached, self.output]
    }

    fn chart(&self, ui: &mut egui::Ui, name: &str, peak: u64, total: u64) {
        use egui::{Color32, Rect, Sense, pos2, vec2};
        let colors = if ui.visuals().dark_mode {
            [
                Color32::from_rgb(106, 177, 253),
                Color32::from_rgb(70, 210, 169),
                Color32::from_rgb(251, 177, 87),
            ]
        } else {
            [
                Color32::from_rgb(39, 105, 196),
                Color32::from_rgb(0, 135, 101),
                Color32::from_rgb(191, 96, 15),
            ]
        };
        let parts = self.parts();
        ui.add_space(3.);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let share = 100. * self.total() as f64 / total.max(1) as f64;
                ui.strong(format!("{} · {share:.0}%", grouped(self.total())));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(name).truncate())
                        .on_hover_text(name);
                });
            });
        });
        let (track, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 10.), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(track, 3, ui.visuals().faint_bg_color);
        let mut left = track.left();
        let mut sum = 0_u64;
        for (i, count) in parts.iter().enumerate() {
            sum = sum.saturating_add(*count);
            let right = track.left() + track.width() * (sum as f64 / peak as f64) as f32;
            if right > left {
                painter.rect_filled(
                    Rect::from_min_max(pos2(left, track.top()), pos2(right, track.bottom())),
                    2,
                    colors[i],
                );
            }
            left = right;
        }
        response.on_hover_text(format!(
            "{name} · {} input including reported cache hits · {} output",
            grouped(self.input),
            grouped(self.output)
        ));
        if self.write.is_some() || self.reasoning.is_some() {
            ui.weak(format!(
                "Cache writes {} included in input · Reasoning {} included in output",
                number(self.write),
                number(self.reasoning)
            ));
        }
        ui.horizontal_wrapped(|ui| {
            for (i, label) in ["Input", "Cached", "Output"].iter().enumerate() {
                let value = if i == 1 && self.cached.is_none() {
                    "—".into()
                } else {
                    grouped(parts[i])
                };
                let label = if i == 0 && parts[1] > 0 {
                    "Other input"
                } else {
                    label
                };
                let text = format!("{label} {value}");
                let width = ui
                    .painter()
                    .layout_no_wrap(
                        text.clone(),
                        egui::TextStyle::Small.resolve(ui.style()),
                        ui.visuals().text_color(),
                    )
                    .size()
                    .x;
                ui.allocate_ui(vec2(width + 14., 15.), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4., colors[i]);
                    ui.small(text);
                });
            }
        });
    }
}

fn number(n: Option<u64>) -> String {
    n.map_or_else(|| "—".into(), |v| v.to_string())
}
fn format_time(n: Option<u64>) -> String {
    n.map_or_else(
        || "—".into(),
        |s| format!("{}h {:02}m {:02}s", s / 3600, s / 60 % 60, s % 60),
    )
}

fn messages(t: &ThreadInfo, h: &crate::state::History) -> usize {
    h.iter()
        .enumerate()
        .filter(|(i, m)| {
            matches!(m.role.as_str(), "user" | "assistant") && !t.tool_results.contains(i)
        })
        .count()
}

// A view snapshot is immutable. Don't rescan long histories on every frame.
#[derive(Default)]
pub(crate) struct Analytics {
    projects: BTreeMap<PathBuf, Usage>,
    chats: BTreeMap<u64, Usage>,
    saved: Option<Vec<SavedChat>>,
    indexed: bool,
}

pub(crate) struct SavedChat {
    pub id: u64,
    pub tokens: Option<u64>,
    pub imported: Option<u64>,
}

impl Analytics {
    /// Index saved turn metadata only on demand. This is independent of the
    /// rolling call log, which can overlap these turns and include retries.
    pub(crate) fn saved_chats(&mut self, state: &State) -> &[SavedChat] {
        self.saved.get_or_insert_with(|| {
            let mut rows = Vec::new();
            for id in std::iter::once(state.chat_id).chain(
                state
                    .chats
                    .keys()
                    .copied()
                    .filter(|id| *id != state.chat_id),
            ) {
                let Some((thread, history)) = state.thread_data(id) else {
                    continue;
                };
                if !thread.started
                    && history.is_empty()
                    && thread.turns.is_empty()
                    && thread.title.is_empty()
                    && thread.imported_usage.is_none()
                {
                    continue;
                }
                let mut usage = Usage::default();
                usage.record(thread, 0);
                let mut tokens = usage.input;
                add(&mut tokens, usage.output);
                let mut imported = usage.imported.input;
                add(&mut imported, usage.imported.output);
                rows.push(SavedChat {
                    id,
                    tokens,
                    imported,
                });
            }
            rows.sort_by_key(|row| std::cmp::Reverse((row.tokens, row.imported, row.id)));
            rows
        })
    }

    pub(crate) fn project(&mut self, ui: &mut egui::Ui, state: &State, path: &Path) {
        if !self.indexed {
            for id in std::iter::once(state.chat_id).chain(
                state
                    .chats
                    .keys()
                    .copied()
                    .filter(|&id| id != state.chat_id),
            ) {
                if let Some((t, h)) = state.thread_data(id)
                    && let Some(p) = &t.project
                {
                    self.projects
                        .entry(p.clone())
                        .or_default()
                        .record(t, messages(t, h));
                }
            }
            self.indexed = true;
        }
        if let Some(total) = self.projects.get_mut(path) {
            let unit = if total.threads == 1 { "chat" } else { "chats" };
            ui.strong(format!("Project analytics · {} {unit}", total.threads))
                .on_hover_text(
                    "Includes archived conversations. A dash means no data was reported.",
                );
            total.display(ui, state);
        } else {
            ui.weak("Project analytics · No conversations yet");
        }
    }

    pub(crate) fn chat(&mut self, ui: &mut egui::Ui, state: &State, id: u64) {
        let Some((t, h)) = state.thread_data(id) else {
            return;
        };
        let row = self.chats.entry(id).or_insert_with(|| {
            let mut row = Usage::default();
            row.record(t, messages(t, h));
            row
        });
        if let Some(i) = &t.imported_usage
            && !i.model.is_empty()
        {
            ui.weak(format!("Original model · {}", i.model));
        }
        row.display(ui, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_chat_index_separates_imports_and_excludes_inherited_turns() {
        let mut state = State::default();
        state.thread.forked_from = Some((99, 1));
        state.thread.turns.insert(
            0,
            crate::state::Turn {
                input: 5000,
                ..Default::default()
            },
        );
        state.thread.turns.insert(
            1,
            crate::state::Turn {
                input: 700,
                output: 180,
                earlier_output: 20,
                ..Default::default()
            },
        );
        state.thread.imported_usage = Some(Imported {
            input: Some(22),
            output: Some(7),
            ..Default::default()
        });
        let mut old = crate::state::Conversation::default();
        old.thread.title = "Unmetered".into();
        old.thread.archived = true;
        state.chats.insert(89, old);
        let mut analytics = Analytics::default();
        let index = analytics.saved_chats(&state);
        assert_eq!(index.len(), 2);
        assert_eq!((index[0].tokens, index[0].imported), (Some(900), Some(29)));
        assert_eq!((index[1].id, index[1].tokens), (89, None));
    }
    #[test]
    fn chart_legend_matches_stacked_segments() {
        let row = Tokens {
            input: 1_250,
            output: 300,
            cached: Some(250),
            ..Default::default()
        };
        assert_eq!(row.parts(), [1000, 250, 300]);
        assert_eq!(row.parts().iter().sum::<u64>(), row.total());
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(grouped(123), "123");
        assert_eq!(
            Tokens {
                cached: None,
                ..row
            }
            .parts(),
            [1250, 0, 300]
        );
    }
    #[test]
    fn models_exclude_fork_prefix_and_separate_cached_input() {
        let mut u = Usage::default();
        let mut t = ThreadInfo::default();
        t.forked_from = Some((1, 2));
        for (i, model) in ["original", "original", "one", "two", "one"]
            .into_iter()
            .enumerate()
        {
            t.turns.insert(
                i,
                crate::state::Turn {
                    model: model.into(),
                    input: 100,
                    output: 6,
                    earlier_output: 4,
                    cached_input: Some(40),
                    ..Default::default()
                },
            );
        }
        u.record(&t, 5);
        assert_eq!(u.models.len(), 2);
        assert_eq!(
            (
                u.models["one"].input,
                u.models["one"].output,
                u.models["one"].cached
            ),
            (200, 20, Some(80))
        );
        assert_eq!((u.input, u.output), (Some(300), Some(30)));
    }
    #[test]
    fn overlapping_turns_and_unknown_history_are_separate() {
        let mut u = Usage::default();
        assert_eq!(u.elapsed(), None);
        let mut t = ThreadInfo::default();
        t.imported_usage = Some(Imported {
            input: Some(100),
            ..Default::default()
        });
        for (i, (a, b)) in [(10, 20), (10, 25), (30, 32), (34, 31)]
            .into_iter()
            .enumerate()
        {
            t.turns.insert(
                i,
                crate::state::Turn {
                    request_at: Some(a),
                    reply_at: Some(b),
                    input: 10,
                    output: 5,
                    earlier_output: 2,
                    ..Default::default()
                },
            );
        }
        u.record(&t, 5);
        assert_eq!(u.elapsed(), Some(17));
        assert_eq!((u.input, u.output), (Some(40), Some(28)));
        assert_eq!((u.imported.input, u.imported.output), (Some(100), None));
        u.record(&t, 5);
        assert_eq!(u.elapsed(), Some(17));
        assert_eq!(u.input, Some(80));
    }
}
