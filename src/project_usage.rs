//! Project analytics are derived from saved history. They never debit a provider budget.
use crate::state::{State, ThreadInfo};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Imported {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub seconds: Option<u64>,
    pub model: String,
}

#[derive(Default)]
struct Usage {
    calls: usize,
    messages: usize,
    input: Option<u64>,
    output: Option<u64>,
    cached: Option<u64>,
    cache_reports: usize,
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
            if let Some(n) = turn.cached_input {
                add(&mut self.cached, Some(n));
                self.cache_reports += 1;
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

    fn display(&mut self, ui: &mut egui::Ui) {
        let elapsed = format_time(self.elapsed());
        ui.label(format!(
            "{} messages   ·   {} Spindle turns   ·   {elapsed}   ·   {} in / {} out",
            self.messages,
            self.calls,
            number(self.input),
            number(self.output)
        ));
        if let Some(n) = self.cached {
            ui.weak(format!(
                "{n} cached input tokens reported across {} of {} turns",
                self.cache_reports, self.calls
            ));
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

pub fn show(ui: &mut egui::Ui, state: &State, path: &Path) {
    ui.collapsing("Project analytics",|ui|{
        let mut total=Usage::default();
        let mut rows=Vec::new();
        for id in std::iter::once(state.chat_id).chain(state.chats.keys().copied().filter(|&id|id!=state.chat_id)){
            if let Some((t,h))=state.thread_data(id) && t.project.as_deref()==Some(path){
                let n=h.iter().enumerate().filter(|(i,m)|matches!(m.role.as_str(),"user"|"assistant")&&!t.tool_results.contains(i)).count();
                total.record(t,n);
                let mut row=Usage::default();
                row.record(t,n);
                rows.push((id,t.label(h).to_owned(),t,row));
            }
        }
        ui.strong(format!("{} threads including archived",rows.len()));
        total.display(ui);
        ui.weak("Time covers queued requests through replies, counting overlaps once. Imported activity sums message gaps up to 15 minutes per thread. Token totals include available counts only. A dash means unavailable.");
        for (id,title,thread,mut row) in rows{
            ui.separator();
            ui.strong(format!("#{id}   {title}{}",if thread.archived{"   ·   archived"}else{""}));
            if let Some(i)=&thread.imported_usage && !i.model.is_empty(){ui.weak(format!("Original model · {}",i.model));}
            row.display(ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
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
