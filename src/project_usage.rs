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
            add(&mut self.imported.seconds, i.seconds);
        }
        let first = t.forked_from.map_or(0, |(_, prefix)| prefix);
        for (_, turn) in t.turns.range(first..) {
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
        ui.label(format!(
            "{} messages   ·   {} Spindle turns   ·   {elapsed}   ·   {} in / {} out",
            self.messages,
            self.calls,
            number(self.input),
            number(self.output)
        ));
        if !self.models.is_empty() {
            ui.strong(format!("{} tokens · By model", self.input.unwrap_or_default().saturating_add(self.output.unwrap_or_default())))
                .on_hover_text("Reported usage on saved turns. Cached tokens are part of input. Forks exclude inherited turns. Overlapping request times count once.");
            for (model, counts) in &self.models {
                ui.horizontal_wrapped(|ui| {
                    ui.label(if model.is_empty() {
                        "Unknown model".into()
                    } else {
                        state.model_label(model)
                    })
                    .on_hover_text(model);
                    let cached = counts
                        .cached
                        .map_or_else(String::new, |n| format!(" · {n} cached"));
                    ui.weak(format!(
                        "{} total · {} in · {} out{cached}",
                        counts.input.saturating_add(counts.output),
                        counts.input,
                        counts.output
                    ));
                });
            }
        }
        if self.sources != 0 {
            ui.weak(format!(
                "Imported   ·   {} estimated activity   ·   {} in / {} out",
                format_time(self.imported.seconds),
                number(self.imported.input),
                number(self.imported.output)
            ));
        }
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
    indexed: bool,
}

impl Analytics {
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
