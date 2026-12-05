use super::{View, accent, egui};
use crate::state::{HelperStatus, ThreadInfo, Turn};
use std::collections::{BTreeMap, BTreeSet};

const IDLE_SECONDS: i64 = 60 * 60;

#[derive(Default)]
pub(super) struct Session {
    since: Option<i64>,
    models: BTreeSet<String>,
    active: BTreeSet<String>,
    tools: BTreeMap<String, usize>,
    files: BTreeMap<String, Vec<(usize, bool, usize)>>,
}

fn latest_block(mut spans: Vec<(i64, i64)>) -> Option<i64> {
    spans.sort_unstable();
    let (mut start, mut end) = *spans.first()?;
    for (from, to) in spans.into_iter().skip(1) {
        if from.saturating_sub(end) >= IDLE_SECONDS {
            start = from;
        }
        end = end.max(to);
    }
    Some(start)
}

fn times(turn: &Turn) -> Option<(i64, i64)> {
    let end = turn.reply_at.or(turn.request_at)?;
    Some((turn.request_at.unwrap_or(end).min(end), end))
}

#[derive(serde::Deserialize)]
struct Tool<'a> {
    name: &'a str,
    #[serde(default, borrow)]
    args: ToolArgs<'a>,
}

#[derive(Default, serde::Deserialize)]
struct ToolArgs<'a> {
    #[serde(default)]
    name: Option<&'a str>,
    #[serde(default)]
    device: Option<&'a str>,
}

impl Session {
    pub fn capture(view: &View) -> Self {
        let state = &view.state;
        let thread = &state.thread;
        let now = crate::automation::now();
        let mut spans: Vec<_> = thread.turns.values().filter_map(times).collect();
        let mut active = BTreeSet::new();
        for h in &thread.helper_runs {
            spans.push((h.started, h.finished.unwrap_or(now)));
            if h.status == HelperStatus::Running {
                active.insert(h.model.clone());
            }
        }
        let reply = view.reply_in(state.chat_id);
        if view.job_in(state.chat_id).is_some()
            && let Some(action) = state
                .actions
                .iter()
                .rev()
                .find(|a| a.chat == state.chat_id && a.outcome.is_empty())
        {
            spans.push((action.time, now));
            active.insert(action.model.clone());
        }
        for task in &state.queue {
            if task.origin.unwrap_or(state.chat_id) == state.chat_id && reply == Some(task.id) {
                spans.push((task.queued_at.unwrap_or(now), now));
                active.insert(task.actual.as_ref().unwrap_or(&task.model).clone());
            }
        }
        let since = latest_block(spans);
        let mut session = Self {
            since,
            active,
            ..Default::default()
        };
        if !state.model.is_empty() {
            session.models.insert(state.model.clone());
        }
        let Some(start) = since else { return session };
        for (row, t) in &thread.turns {
            if !times(t).is_some_and(|(_, end)| end >= start) {
                continue;
            }
            if !t.model.is_empty() {
                session.models.insert(t.model.clone());
            }
            let previous = row.checked_sub(1).and_then(|i| state.history.get(i));
            if let Some(message) = previous.filter(|m| m.role == "user")
                && !thread.tool_results.contains(&row.saturating_sub(1))
                && !message.images.is_empty()
            {
                *session.tools.entry("Image uploads".into()).or_default() += message.images.len();
            }
            for file in &t.pastes {
                *session
                    .tools
                    .entry(format!("Attachment · {}", file.path))
                    .or_default() += 1;
            }
            for resource in &t.prompt_resources {
                *session.tools.entry(resource.clone()).or_default() += 1;
            }
            if !t.remembered.is_empty() {
                *session.tools.entry("Saved memories".into()).or_default() += t.remembered.len();
            }
            if let Some(status) = t.tool.as_ref().map(|note| note.status.to_lowercase())
                && ![
                    "pending",
                    "waiting",
                    "denied",
                    "blocked",
                    "not allowed",
                    "unavailable",
                    "queued",
                ]
                .iter()
                .any(|s| status.contains(s))
                && let Some(tool) = t
                    .call
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<Tool>(s).ok())
            {
                let label = match (tool.name, tool.args.name) {
                    ("read_skill", Some(name)) if !name.is_empty() => format!("Skill · {name}"),
                    ("web_search", _) => "Web search".into(),
                    ("web_open", _) => "Built-in browser".into(),
                    ("browser_tab", _) => "Browser Link".into(),
                    ("remote_job", _) => tool
                        .args
                        .device
                        .map_or_else(|| "Remote device".into(), |d| format!("Device · {d}")),
                    ("host_shell", _) => "Local shell".into(),
                    ("desktop_control", _) => "Desktop control".into(),
                    (other, _) => other.replace('_', " "),
                };
                *session.tools.entry(label).or_default() += 1;
            }
            for (i, edit) in t.edits.iter().enumerate() {
                session
                    .files
                    .entry(edit.path.clone())
                    .or_default()
                    .push((*row, false, i));
            }
            if let Some(batch) = &t.applied {
                for (i, edit) in batch.edits.iter().enumerate() {
                    if !t.edits.contains(edit) {
                        session
                            .files
                            .entry(edit.path.clone())
                            .or_default()
                            .push((*row, true, i));
                    }
                }
            }
        }
        for h in &thread.helper_runs {
            if h.finished.unwrap_or(now) >= start {
                session.models.insert(h.model.clone());
            }
        }
        session.models.extend(session.active.iter().cloned());
        session
    }

    pub fn show(&self, ui: &mut egui::Ui, thread: &ThreadInfo) {
        ui.strong("Models");
        let idle_color = if ui.visuals().dark_mode { egui::Color32::WHITE } else { ui.visuals().text_color() };
        for model in &self.models {
            let color = if self.active.contains(model) { accent() } else { idle_color };
            ui.colored_label(color, model);
        }
        let start = self.since.unwrap_or(i64::MAX);
        let helpers: Vec<_> = thread
            .helper_runs
            .iter()
            .filter(|h| h.finished.unwrap_or(i64::MAX) >= start)
            .collect();
        if !helpers.is_empty() {
            ui.separator();
            ui.strong("Subagents");
            for h in helpers {
                ui.horizontal_top(|ui| {
                    super::helper_badges::symbol(ui, h.glyph());
                    let name = h.swarm.as_ref().map_or(h.model.as_str(), |s| s.role.as_str());
                    egui::CollapsingHeader::new(format!("{name} · {}", h.status.label()))
                        .id_salt(&h.id)
                        .show(ui, |ui| {
                            ui.label(&h.assignment);
                            if let Some(swarm) = &h.swarm { ui.weak(format!("{} · Coordinator {}", h.model, swarm.coordinator)); }
                            if let Some(trust) = &h.trust {
                                ui.weak(format!("Trust ceiling · {} · Called by {}", trust.level, trust.caller));
                            }
                            if !h.result.is_empty() { ui.label(&h.result); }
                        });
                });
            }
        }
        if !self.tools.is_empty() {
            ui.separator();
            ui.strong("Used in this session");
            for (label, count) in &self.tools {
                ui.label(if *count > 1 {
                    format!("{label} ×{count}")
                } else {
                    label.clone()
                });
            }
        }
        if !self.files.is_empty() {
            ui.separator();
            ui.strong("File changes");
            for (path, entries) in &self.files {
                let edits = || {
                    entries.iter().filter_map(|(row, applied, i)| {
                        let t = thread.turns.get(row)?;
                        if *applied {
                            t.applied.as_ref()?.edits.get(*i)
                        } else {
                            t.edits.get(*i)
                        }
                    })
                };
                let counts = edits()
                    .filter_map(|e| e.lines)
                    .reduce(|a, b| (a.0 + b.0, a.1 + b.1));
                let title = counts.map_or_else(
                    || path.clone(),
                    |(plus, minus)| format!("{path}   +{plus} −{minus}"),
                );
                egui::CollapsingHeader::new(title)
                    .id_salt(path)
                    .show(ui, |ui| {
                        for edit in edits() {
                            ui.monospace(edit.patch.as_deref().unwrap_or("Line diff unavailable"));
                        }
                    });
            }
        }
        if let Some(start) = self.since {
            ui.separator();
            ui.weak(format!("Started {}", crate::automation::local_time(start)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_are_plain_and_only_running_models_use_the_accent() {
        let ctx = egui::Context::default();
        let mut view = View::default();
        view.state.model = "lead".into();
        let helper = view.state.start_helper(view.state.chat_id, 1, "helper", "Review").unwrap();
        let colors = |view: &View| {
            let output = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    Session::capture(view).show(ui, &view.state.thread);
                });
            });
            output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.galley.job.sections.first()?.format.color)),
                _ => None,
            }).collect::<BTreeMap<_, _>>()
        };
        ctx.set_visuals(egui::Visuals::dark());
        let running = colors(&view);
        assert_eq!(running["lead"], egui::Color32::WHITE);
        assert_eq!(running["helper"], accent());
        view.state.finish_helper(&helper, HelperStatus::Completed, String::new(), crate::automation::now());
        assert_eq!(colors(&view)["helper"], egui::Color32::WHITE);
        let light = egui::Visuals::light();
        let ink = light.text_color();
        ctx.set_visuals(light);
        assert_eq!(colors(&view)["lead"], ink);
    }

    #[test]
    fn session_boundary_uses_idle_time_between_work_intervals() {
        assert_eq!(latest_block(vec![(100, 200), (3799, 3800)]), Some(100));
        assert_eq!(latest_block(vec![(3800, 3850), (100, 200)]), Some(3800));
        assert_eq!(
            latest_block(vec![(1, 10), (9, 7200), (7100, 7201)]),
            Some(1)
        );
    }

    #[test]
    fn summary_uses_the_latest_work_in_this_chat_after_switching_away() {
        let mut view = View::default();
        let chat = view.state.chat_id;
        view.state.thread.started = true;
        let now = crate::automation::now();
        view.state.thread.turns.insert(
            1,
            Turn {
                request_at: Some(now - 8000),
                reply_at: Some(now - 7900),
                model: "older".into(),
                ..Default::default()
            },
        );
        view.state.thread.turns.insert(
            3,
            Turn {
                request_at: Some(now - 30),
                reply_at: Some(now - 10),
                model: "lead".into(),
                prompt_resources: vec!["Memory".into()],
                call: Some(r#"{"name":"read_skill","args":{"name":"workspace-files"}}"#.into()),
                tool: Some(crate::state::ToolNote {
                    summary: "Read skill".into(),
                    status: "Done".into(),
                }),
                edits: vec![crate::edit_summary::Edit::between(
                    "main.c",
                    b"",
                    b"int main() {}\n",
                )],
                ..Default::default()
            },
        );
        view.state
            .start_helper(chat, 9, "worker", "Check the source")
            .unwrap();
        view.state.switch_chat(None).unwrap();
        assert!(Session::capture(&view).models.is_empty());
        view.state.switch_chat(Some(chat)).unwrap();
        let session = Session::capture(&view);
        assert_eq!(session.since, Some(now - 30));
        assert_eq!(
            session.models,
            BTreeSet::from(["lead".into(), "worker".into()])
        );
        assert!(session.active.contains("worker"));
        assert_eq!(session.tools["Skill · workspace-files"], 1);
        assert_eq!(session.tools["Memory"], 1);
        assert_eq!(session.files["main.c"].len(), 1);
    }
}
