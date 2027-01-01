//! Reading view over the original visible transcript. No edits to source lines or model inputs.
use super::*;
use crate::libraries::{ClaudeActivity, Delegate, Line};
use std::sync::{Arc, Weak};

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq)]
pub(in crate::desktop) enum Content {
    Request(String),
    Notice(&'static str),
    Plain,
}

pub(in crate::desktop) fn classify(raw: &str) -> Content {
    let s = raw.trim_start();
    if s.starts_with("<wake ") || s.starts_with("<wake>") {
        if s.len() <= 1024 * 1024
            && let Ok(doc) = roxmltree::Document::parse(s.trim())
            && let Some(node) = doc.descendants().find(|n| {
                n.has_tag_name("message")
                    && n.attribute("from") == Some("human")
                    && n.attribute("trigger") == Some("true")
            })
        {
            let text = node
                .descendants()
                .filter(|n| n.is_text())
                .filter_map(|n| n.text())
                .collect::<Vec<_>>()
                .join(" ");
            if !text.trim().is_empty() {
                return Content::Request(text.trim().to_owned());
            }
        }
        // An incomplete or unfamiliar envelope may still contain a real prompt.
        return Content::Plain;
    }
    for (prefix, name) in [
        ("<task-notification>", "Task notification"),
        ("<relay ", "Coordinator update"),
        ("<project_claude_message", "Project update"),
        ("<artifact-content-authored-by-others", "Shared artifact"),
        ("<system-reminder>", "System reminder"),
        (
            "This session is being continued from a previous conversation",
            "Earlier context summary",
        ),
    ] {
        if s.starts_with(prefix) {
            return Content::Notice(name);
        }
    }
    Content::Plain
}

#[derive(Default)]
struct Turn {
    start: usize,
    request: Option<Content>,
    notices: Vec<(usize, &'static str)>,
    replies: Vec<usize>,
    activity: Vec<usize>,
    agents: Vec<usize>,
}

fn turns(row: &Session) -> Vec<Turn> {
    let mut out = Vec::new();
    for (i, m) in row.lines.iter().enumerate() {
        if m.role == "user" {
            let content = classify(&m.content);
            if let Content::Notice(name) = content {
                if out.is_empty() {
                    out.push(Turn::default());
                }
                out.last_mut().unwrap().notices.push((i, name));
            } else {
                out.push(Turn {
                    start: i,
                    request: Some(content),
                    ..Default::default()
                });
            }
        } else {
            if out.is_empty() {
                out.push(Turn::default());
            }
            out.last_mut().unwrap().replies.push(i);
        }
    }
    if !out.is_empty() {
        // at counts complete visible lines when the tool was called.
        for (i, event) in row.activity.iter().enumerate() {
            let idx = out
                .partition_point(|t| t.start < event.at)
                .saturating_sub(1);
            out[idx].activity.push(i);
        }
        for (i, job) in row.delegates.iter().flat_map(|d| d.iter()).enumerate() {
            let idx = out.partition_point(|t| t.start < job.at).saturating_sub(1);
            out[idx].agents.push(i);
        }
    }
    out
}

#[derive(Default)]
pub(super) struct Reading {
    lines: Weak<Vec<Line>>,
    activity: Weak<Vec<ClaudeActivity>>,
    delegates: Option<Weak<Vec<Delegate>>>,
    items: Vec<Turn>,
    more: usize,
}
impl Reading {
    pub(super) fn show(&mut self, ui: &mut egui::Ui, row: &Session) {
        let lines = Arc::downgrade(&row.lines);
        let activity = Arc::downgrade(&row.activity);
        let delegates = row.delegates.as_ref().map(Arc::downgrade);
        let same_jobs = match (&delegates, &self.delegates) {
            (None, None) => true,
            (Some(a), Some(b)) => a.ptr_eq(b),
            _ => false,
        };
        if !lines.ptr_eq(&self.lines) || !activity.ptr_eq(&self.activity) || !same_jobs {
            self.items = turns(row);
            self.lines = lines;
            self.activity = activity;
            self.delegates = delegates;
        }
        let skip = self.items.len().saturating_sub(12 + self.more);
        if skip > 0
            && ui
                .button(format!("Earlier turns · {skip} remaining"))
                .clicked()
        {
            self.more += 12;
        }
        let width = ui.available_width().min(780.);
        ui.vertical_centered(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(width, 0.),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    for turn in self.items.iter().skip(skip) {
                        ui.push_id((&row.key, turn.start), |ui| turn.show(ui, row));
                    }
                },
            );
        });
    }
}

pub(super) fn text(ui: &mut egui::Ui, body: &str) {
    if body.len() <= 64000 {
        crate::desktop::reader::markdown(ui, body, false);
    } else {
        ui.add(egui::Label::new(body).selectable(true).wrap());
    }
}
fn quote(ui: &mut egui::Ui, job: &Delegate) {
    let status = if job.failed {
        "Failed"
    } else if job.answer.is_empty() {
        "No saved reply"
    } else {
        "Replied"
    };
    let name = job.model.trim_start_matches("@ollama-cloud/");
    let kind = if job.native_agent {
        "Claude"
    } else {
        "Spindle"
    };
    egui::CollapsingHeader::new(format!("{kind} · {name} · {status}")).show(ui, |ui| {
        ui.weak(&job.task);
        if !job.answer.is_empty() {
            text(ui, &job.answer);
            if ui.small_button("Copy quote for parent").clicked() {
                let body = job
                    .answer
                    .chars()
                    .take(700)
                    .collect::<String>()
                    .replace('\n', "\n> ");
                ui.ctx().copy_text(format!("> {name}\n> {body}\n\n"));
            }
        }
    });
}

impl Turn {
    fn show(&self, ui: &mut egui::Ui, row: &Session) {
        let lines = &row.lines;
        if let Some(prompt) = &self.request {
            let raw = &lines[self.start].content;
            let request = if let Content::Request(text) = prompt {
                text
            } else {
                raw
            };
            ui.add_space(12.);
            crate::desktop::message_row(ui, true, |ui| {
                ui.add(egui::Label::new(request).wrap().selectable(true));
            });
            ui.add_space(8.);
        }
        let events = || self.activity.iter().map(|&i| &row.activity[i]);
        let tools = events().map(|e| e.tools).sum::<usize>();
        let posts = events().flat_map(|e| e.posts.iter()).collect::<Vec<_>>();
        let replies = self.replies.as_slice();
        // For a shared Claude project the replies the user saw are confirmed posts.
        // Keep every intermediate observation accessible under Work.
        let shown = if !posts.is_empty() {
            0
        } else if tools > 0 || replies.len() > 3 {
            1
        } else {
            replies.len()
        };
        let (work, replies) = replies.split_at(replies.len().saturating_sub(shown));
        let mut labels = Vec::new();
        if tools > 0 {
            labels.push(format!("{tools} tool calls"));
        }
        if !work.is_empty() {
            labels.push(format!("{} updates", work.len()));
        }
        if !self.notices.is_empty() {
            labels.push(format!("{} notices", self.notices.len()));
        }
        if !labels.is_empty() {
            egui::CollapsingHeader::new(
                egui::RichText::new(format!("Work · {}", labels.join(" · "))).weak(),
            )
            .id_salt("work")
            .show(ui, |ui| {
                let mut notices = self.notices.iter().peekable();
                let mut updates = work.iter().peekable();
                while notices.peek().is_some() || updates.peek().is_some() {
                    let notice = notices.peek().map(|(i, _)| *i).unwrap_or(usize::MAX);
                    let update = updates.peek().map(|i| **i).unwrap_or(usize::MAX);
                    if notice < update {
                        let (i, name) = notices.next().unwrap();
                        egui::CollapsingHeader::new(*name)
                            .id_salt(i)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(&lines[*i].content).wrap().selectable(true),
                                );
                            });
                    } else {
                        updates.next();
                        ui.push_id(update, |ui| text(ui, &lines[update].content));
                    }
                }
            });
        }
        if let Some(jobs) = &row.delegates
            && !self.agents.is_empty()
        {
            let failed = self.agents.iter().filter(|&&i| jobs[i].failed).count();
            let mut label = format!("Subagents · {}", self.agents.len());
            if failed > 0 {
                label.push_str(&format!(" · {failed} failed"));
            }
            egui::CollapsingHeader::new(label)
                .id_salt("agents")
                .show(ui, |ui| {
                    for &i in &self.agents {
                        ui.push_id(i, |ui| quote(ui, &jobs[i]));
                    }
                });
        }
        if !posts.is_empty() || !replies.is_empty() {
            ui.add_space(5.);
            ui.horizontal(|ui| {
                ui.colored_label(
                    crate::widgets::accent(),
                    egui::RichText::new("Claude").strong(),
                );
                if !posts.is_empty() {
                    ui.weak("Posted to project");
                }
            });
            for (i, body) in posts
                .into_iter()
                .chain(replies.iter().map(|&i| &lines[i].content))
                .enumerate()
            {
                ui.push_id(("reply", i), |ui| text(ui, body));
                ui.add_space(6.);
            }
        } else if self.request.is_some() {
            ui.weak("No reply saved in this session.");
        }
    }
}
