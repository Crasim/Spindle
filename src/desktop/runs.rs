//! A read-only projection of local run records, live work and saved tool receipts.
//! Never copy prompts, tool outputs or attachments to build the list.
use super::tasks::{subtitle, tile};
use super::*;
use crate::automation::{local_time, now};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Row<'a> {
    chat: u64,
    id: Option<u64>,
    title: &'a str,
    kind: &'static str,
    model: &'a str,
    status: &'a str,
    detail: &'a str,
    start: Option<i64>,
    due: Option<i64>,
    end: Option<i64>,
    retry: Option<i64>,
    steps: u32,
    active: bool,
    resume: Option<u64>,
    device: Option<&'a str>,
}

fn rows(view: &View) -> Vec<Row<'_>> {
    let s = &view.state;
    let mut entries = BTreeMap::new();
    for r in s.automation.runs.values() {
        entries.insert(
            (r.chat, Some(r.id)),
            Row {
                chat: r.chat,
                id: Some(r.id),
                title: &r.title,
                kind: "Schedule",
                status: r.status.label(),
                detail: &r.detail,
                active: r.status.active(),
                due: Some(r.due),
                start: Some(r.started),
                end: r.finished,
                model: &r.model,
                ..Default::default()
            },
        );
    }
    for (&chat, r) in &s.bobbins.runs {
        entries.insert(
            (chat, None),
            Row {
                chat,
                title: &r.title,
                kind: "Bobbin",
                model: r.actual_model.as_deref().unwrap_or_default(),
                status: r.status.label(),
                active: r.status.active(),
                due: Some(r.triggered),
                start: r.started,
                end: r.finished,
                ..Default::default()
            },
        );
    }
    let decisions = crate::attention::waiting(view);
    let mut seen = BTreeSet::new();
    for q in &s.queue {
        let chat = q.origin.unwrap_or(s.chat_id);
        let first = seen.insert(chat);
        let id = Some(q.run_id());
        let bobbin = s.bobbins.runs.get(&chat).is_some_and(|r| r.status.active());
        let entry = entries
            .entry((chat, if bobbin { None } else { id }))
            .or_insert_with(|| Row {
                chat,
                id,
                kind: "Chat",
                ..Default::default()
            });
        entry.id = id;
        entry.active = true;
        entry.model = q.actual.as_deref().unwrap_or(&q.model);
        entry.start = entry
            .start
            .or_else(|| s.run_usage.get(&q.run_id()).map(|u| u.started_at));
        entry.due = entry.due.or(q.queued_at);
        entry.retry = q.retry_at;
        entry.steps = q.steps;
        (entry.status, entry.detail) = if view.sync_waiting.contains(&q.id) {
            (
                "Checking history",
                "Waiting for updates from your other devices.",
            )
        } else if view.reply_in(chat) == Some(q.id) {
            (
                "Running",
                view.enhancement_phase
                    .get(&q.id)
                    .copied()
                    .unwrap_or("Waiting for the model."),
            )
        } else if crate::engine::preflight::held(q) {
            (
                "Needs attention",
                q.hold_reason.as_deref().unwrap_or_default(),
            )
        } else if s.held || q.hold_reason.is_some() || q.retry_at.is_some() {
            if first
                && !s.held
                && q.hold_reason.as_deref() == Some(crate::engine::CHAT_PAUSED)
                && !view.working_in(chat)
                && !decisions.contains_key(&chat)
                && q.retry_at.is_none()
            {
                entry.resume = Some(q.id);
            }
            (
                "Held",
                q.hold_reason
                    .as_deref()
                    .unwrap_or("Open the work queue to review paused work."),
            )
        } else if !first || view.job_in(chat).is_some() || decisions.contains_key(&chat) {
            ("Queued", "Waiting for the earlier step in this chat.")
        } else {
            (
                "Queued",
                view.follow_up_status
                    .get(&q.id)
                    .copied()
                    .unwrap_or("Waiting for a model slot."),
            )
        };
    }

    for chat in std::iter::once(s.chat_id).chain(s.chats.keys().copied()) {
        let Some((thread, history)) = s.thread_data(chat) else {
            continue;
        };
        let remote = view.remote_threads.get(&chat);
        // A history decision belongs to its pending prompt, never the previous answer.
        let decision = decisions.get(&chat).and_then(|d| {
            d.iter()
                .find(|item| !matches!(item, crate::attention::Decision::History(_)))
        });
        let request = s.requests.iter().find(|p| p.chat == chat);
        let job = view.job_in(chat);
        if remote.is_some() || job.is_some() || decision.is_some() || request.is_some() {
            let id = if remote.is_some() || s.bobbins.runs.contains_key(&chat) {
                None
            } else {
                request
                    .and_then(|p| p.permission_row)
                    .and_then(|row| thread.turns.get(&row))
                    .or_else(|| thread.turns.values().next_back())
                    .and_then(|t| t.run_id)
                    .or_else(|| {
                        s.automation
                            .runs
                            .values()
                            .find(|r| r.chat == chat && r.status.active())
                            .map(|r| r.id)
                    })
            };
            let r = entries.entry((chat, id)).or_insert_with(|| Row {
                chat,
                id,
                kind: "Chat",
                ..Default::default()
            });
            r.active = true;
            r.model = remote
                .map(|w| w.work.model.as_str())
                .or_else(|| request.map(|p| p.model.as_str()))
                .or_else(|| thread.turns.values().next_back().map(|t| t.model.as_str()))
                .unwrap_or(r.model);
            r.device = remote.map(|w| w.name.as_str());
            r.start = r
                .start
                .or_else(|| id.and_then(|i| s.run_usage.get(&i).map(|u| u.started_at)));
            (r.status, r.detail) = if let Some(d) = decision {
                ("Needs attention", d.label())
            } else if let Some(w) = remote {
                ("On another device", w.work.status.as_str())
            } else if let Some(summary) = job {
                ("Running", summary)
            } else {
                ("Approved", "Waiting for the tool to start.")
            };
        }
        if s.bobbins.runs.contains_key(&chat) {
            continue;
        }
        // Limit history reads even when one chat contains thousands of tool calls.
        for turn in thread.turns.values().rev().take(12) {
            let Some(id) = turn.run_id else { continue };
            if !s.run_usage.contains_key(&id) {
                continue;
            }
            entries.entry((chat, Some(id))).or_insert_with(|| Row {
                chat,
                id: Some(id),
                title: thread.label(history),
                kind: "Chat",
                status: if turn.failed {
                    "Failed"
                } else if turn.stopped_at_tool_limit {
                    "Step limit reached"
                } else if turn.tool.is_some() || turn.reply_at.is_none() {
                    "Last saved step"
                } else {
                    "Answered"
                },
                model: &turn.model,
                start: s
                    .run_usage
                    .get(&id)
                    .map(|u| u.started_at)
                    .or(turn.request_at),
                end: turn.reply_at,
                ..Default::default()
            });
        }
    }
    let mut rows: Vec<_> = entries.into_values().collect();
    rows.sort_by_key(|r| std::cmp::Reverse((r.active, r.end.or(r.start).or(r.due), r.id)));
    rows
}

#[cfg(test)]
pub(super) fn record_count(view: &View) -> usize {
    rows(view).len()
}

fn timeline(ui: &mut egui::Ui, view: &View, row: &Row<'_>) {
    let Some((thread, _)) = view.state.thread_data(row.chat) else {
        return;
    };
    if row.id.is_none() && row.kind != "Bobbin" {
        return;
    }
    egui::CollapsingHeader::new("Timeline").show(ui, |ui| {
        let mut any = false;
        for turn in thread
            .turns
            .values()
            .filter(|t| row.kind == "Bobbin" || row.id == t.run_id)
        {
            any = true;
            let when = turn
                .reply_at
                .or(turn.request_at)
                .map(local_time)
                .unwrap_or_default();
            let label = if turn.failed {
                "Failed"
            } else if turn.tool.is_some() {
                "Tool"
            } else {
                "Reply"
            };
            ui.strong(format!("{when} · {label} · {}", turn.model));
            if let Some(n)=turn.cached_input {
                subtitle(ui,&format!("{n} cached input tokens reported"));
            }
            for resource in &turn.prompt_resources {
                if resource.starts_with("Enhancements · ") {
                    subtitle(ui, resource);
                }
            }
            if let Some(tool) = &turn.tool {
                ui.label(format!("{} · {}", tool.summary, tool.status));
            }
            for permission in &turn.permissions {
                subtitle(
                    ui,
                    &format!(
                        "{} · {}",
                        local_time(permission.time),
                        notes::permission_label(permission)
                    ),
                );
            }
        }
        if !any {
            subtitle(ui, "No steps saved yet.");
        }
    });
}

impl Desktop {
    pub(super) fn runs_page(&mut self, ui: &mut egui::Ui) {
        let mut open = None;
        let mut resume = None;
        let view = &self.view;
        let all = rows(view);
        let active = all.iter().take_while(|r| r.active).count();
        ui.heading(format!("In progress and waiting · {active}"));
        if active == 0 {
            subtitle(ui, "No work is waiting or running.");
        }
        for (index, r) in all.iter().take(active + 40).enumerate() {
            if index == active {
                ui.heading("Recent results");
            }
            ui.push_id(("run", r.chat, r.kind, r.id), |ui| {
                tile(ui, |ui| {
                    let thread = view.state.thread_data(r.chat);
                    let title = if r.title.is_empty() {
                        thread.map_or("Chat", |(t, h)| t.label(h))
                    } else {
                        r.title
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(accent(), r.status);
                        ui.strong(title);
                    });
                    let id = r.id.map(|id| format!(" #{id}")).unwrap_or_default();
                    let model = r.model;
                    subtitle(
                        ui,
                        &format!(
                            "{}{id} · Chat #{} · {}  {model}",
                            r.kind,
                            r.chat,
                            r.device.unwrap_or("This device")
                        ),
                    );
                    let mut times = Vec::new();
                    if let Some(due) = r.due {
                        let label = match r.kind {
                            "Schedule" => "Due",
                            "Bobbin" => "Triggered",
                            _ => "Queued",
                        };
                        times.push(format!("{label} {}", local_time(due)));
                    }
                    if let Some(t) = r.start {
                        times.push(format!("Started {}", local_time(t)));
                        if let Some(end) = r.end.or_else(|| r.active.then(now)) {
                            let sec = (end - t).max(0);
                            times.push(format!("{}m {:02}s", sec / 60, sec % 60));
                        }
                    }
                    if let Some(t) = r.retry {
                        times.push(format!("Retry {}", local_time(t)));
                    }
                    if !times.is_empty() {
                        subtitle(ui, &times.join(" · "));
                    }
                    if !r.detail.is_empty() {
                        ui.label(r.detail);
                    }
                    if let Some(u) = r.id.and_then(|id| view.state.run_usage.get(&id)) {
                        let mut usage = format!("{} model calls · {} tokens", u.calls, u.tokens);
                        if r.steps > 0 {
                            usage.push_str(&format!(" · {} tool steps", r.steps));
                        }
                        subtitle(ui, &usage);
                        for (route, bill) in &u.billing {
                            let mut line=format!("{route} · {} attempts",bill.attempts);
                            if bill.helpers>0 {line.push_str(&format!(" · {} helpers",bill.helpers));}
                            if bill.metered>0 {line.push_str(&format!(" · {} in / {} out",bill.input,bill.output));}
                            if let Some(n)=bill.cached {line.push_str(&format!(" · {n} cache reads (tokens)"));}
                            if bill.metered<bill.attempts {line.push_str(" · incomplete usage");}
                            subtitle(ui,&line);
                        }
                        if let Some(why) = &u.reason {
                            ui.label(why);
                        }
                    }
                    timeline(ui, view, r);
                    ui.horizontal_wrapped(|ui| {
                        if thread.is_some()
                            && ui
                                .small_button(if r.active {
                                    "Open chat"
                                } else {
                                    "View result in chat"
                                })
                                .clicked()
                        {
                            open = Some((r.chat, r.id.filter(|_| !r.active)));
                        }
                        if let Some(task) = r.resume
                            && ui.small_button("Resume").clicked()
                        {
                            resume = Some((r.chat, task));
                        }
                    });
                })
            });
            ui.add_space(5.);
        }
        egui::CollapsingHeader::new("Recent activity").show(ui, |ui| {
            for event in view.state.automation.events.iter().rev() {
                ui.label(event);
            }
            if view.state.automation.events.is_empty() {
                subtitle(ui, "Schedule and usage events appear here.");
            }
        });
        if let Some((chat, run)) = open {
            self.run_result = run.map(|id| (chat, id));
            if chat != self.view.state.chat_id {
                self.send(format!("/open {chat}"));
            }
            self.page = Page::Chat;
        }
        if let Some((chat, task)) = resume {
            self.send(format!("/resume-run {chat} {task}"));
        }
        if self.notice.starts_with("Error:") {
            ui.colored_label(accent(), &self.notice);
        }
    }
}
