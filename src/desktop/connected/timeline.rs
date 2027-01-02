//! Local project navigation. Project keys only select a read-only view.
//! Only an original session key can be used to branch, share, or send.
use super::{Library, Panel, Session, Tx, egui, when};
use crate::desktop::chat_layout;
use crate::libraries::timeline::{Post, Project, Source, Topic};
use crate::widgets;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(all(test, not(target_os = "android")))]
mod tests;

#[derive(Default)]
pub(super) struct Navigation {
    pub project: String,
    pub topic: String,
    pub filter: String,
    pub older: usize,
    focus: Option<String>,
    pub(super) assignment: Option<String>,
}

pub(in crate::desktop) fn heading(ui: &mut egui::Ui, provider: &str, count: usize, unit: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("{provider} · Dynamic project"));
        ui.weak(format!(
            "{count} {unit}{}",
            if count == 1 { "" } else { "s" }
        ));
    });
}

fn button(ui: &mut egui::Ui, title: &str, active: bool) -> bool {
    let btn = egui::Button::new(title)
        .frame(false)
        .selected(active)
        .truncate();
    ui.add_sized([ui.available_width(), 27.], btn)
        .on_hover_text(title)
        .clicked()
}

fn session_button(
    ui: &mut egui::Ui,
    lib: &Library,
    row: &Session,
    selected: &str,
    title: &str,
) -> bool {
    ui.horizontal(|ui| {
        crate::desktop::source_badge::Badge::connected(row, lib.permits_send(&row.key)).show(ui);
        button(ui, title, row.key == selected)
    })
    .inner
}

// Build a tree from explicit parent IDs only. A missing/filtered parent or a
// cycle cannot hide a session or recurse forever.
struct Tree<'a> {
    children: BTreeMap<&'a str, Vec<&'a Session>>,
    seen: BTreeSet<&'a str>,
    chosen: Option<String>,
}

impl<'a> Tree<'a> {
    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        lib: &Library,
        row: &'a Session,
        selected: &str,
        depth: usize,
    ) {
        if depth > 12 || !self.seen.insert(&row.key) {
            return;
        }
        ui.push_id(&row.key, |ui| {
            let caption = if row.relation.is_empty() {
                row.title.clone()
            } else {
                format!("{} · {}", row.relation, row.title)
            };
            if session_button(ui, lib, row, selected, &caption) {
                self.chosen = Some(row.key.clone());
            }
            if let Some(children) = self.children.remove(row.key.as_str()) {
                egui::CollapsingHeader::new(format!("Sub-threads · {}", children.len()))
                    .default_open(children.iter().any(|s| s.key == selected))
                    .show(ui, |ui| {
                        for child in children {
                            self.draw(ui, lib, child, selected, depth + 1);
                        }
                    });
            }
        });
    }
}

pub(super) fn groups(
    ui: &mut egui::Ui,
    lib: &Library,
    rows: &[&Session],
    selected: &str,
    searching: bool,
) -> Option<String> {
    let mut projects = BTreeMap::<&str, Vec<&Session>>::new();
    let mut related = BTreeMap::<&str, Vec<&Session>>::new();
    let mut tree = Tree {
        children: BTreeMap::new(),
        seen: BTreeSet::new(),
        chosen: None,
    };
    let parents: BTreeMap<_, _> = rows
        .iter()
        .filter(|r| r.kind == "codex")
        .map(|r| (r.key.as_str(), r.parent.as_str()))
        .collect();
    let mut nested = BTreeSet::new();
    for &row in rows {
        if !row.timeline.is_empty() && row.host.is_empty() {
            projects.entry(&row.timeline).or_default().push(row);
        } else if row.kind == "claude-code" && !row.family.is_empty() {
            related.entry(&row.family).or_default().push(row);
        } else if row.kind == "codex"
            && !row.parent.is_empty()
            && parents.contains_key(row.parent.as_str())
        {
            // Membership must be independent of which headers are open.
            // Expose cycles and excessive nesting as separate sessions.
            let mut ancestor = row.parent.as_str();
            for _ in 0..12 {
                let Some(&next) = parents.get(ancestor) else {
                    break;
                };
                if next.is_empty() || !parents.contains_key(next) {
                    tree.children.entry(&row.parent).or_default().push(row);
                    nested.insert(row.key.as_str());
                    break;
                }
                ancestor = next;
            }
        }
    }
    for (key, sessions) in projects {
        ui.push_id(key, |ui| {
            let title = format!("{} · Main conversation", sessions[0].project);
            ui.horizontal(|ui| {
                crate::desktop::source_badge::Badge::connected(sessions[0], false).show(ui);
                if button(ui, &title, key == selected) {
                    tree.chosen = Some(key.to_string());
                }
            });
            if let Some(p) = lib.index.timeline.as_deref().filter(|p| p.key == key) {
                ui.small(format!(
                    "{} threads · {} sessions",
                    p.topics.iter().filter(|t| !t.unlinked).count(),
                    p.sessions()
                ));
            }
            egui::CollapsingHeader::new(format!("Original sessions · {}", sessions.len()))
                .id_salt(("originals", key))
                .default_open(false)
                .show(ui, |ui| {
                    for row in sessions {
                        ui.push_id(&row.key, |ui| {
                            let title = format!("{} · {}", when(row.updated), row.title);
                            if session_button(ui, lib, row, selected, &title) {
                                tree.chosen = Some(row.key.clone());
                            }
                        });
                    }
                });
        });
    }
    for &row in rows {
        if (!row.timeline.is_empty() && row.host.is_empty()) || nested.contains(row.key.as_str()) {
            continue;
        }
        if let Some(siblings) = related.get(row.family.as_str()).filter(|v| v.len() > 1) {
            if siblings[0].key != row.key {
                continue;
            }
            let title = format!(
                "{} sessions · {}",
                siblings.len(),
                row.title.chars().take(64).collect::<String>()
            );
            egui::CollapsingHeader::new(title)
                .id_salt(("related", &row.family, &row.host))
                .default_open(searching)
                .show(ui, |ui| {
                    for item in siblings {
                        tree.draw(ui, lib, item, selected, 0);
                    }
                });
        } else {
            tree.draw(ui, lib, row, selected, 0);
        }
    }
    tree.chosen
}

impl Navigation {
    pub(super) fn choose(&mut self, id: &str) {
        self.topic = id.to_owned();
        self.focus = None;
        self.assignment = None;
    }

    fn reconcile(&mut self, p: &Project) {
        if self.topic.is_empty() || p.topics.iter().any(|t| t.id == self.topic) {
            return;
        }
        // A directory can arrive after its assignment. Keep the reader in
        // the same conversation when the temporary entry gains a topic.
        let destination = self
            .topic
            .strip_prefix("unlinked/")
            .or_else(|| {
                self.topic
                    .starts_with("saved/")
                    .then_some(self.topic.as_str())
            })
            .and_then(|key| {
                p.topics
                    .iter()
                    .find(|t| t.sources.iter().any(|s| s.key == key))
            });
        self.choose(destination.map_or("", |t| &t.id));
    }

    pub(in crate::desktop) fn back_to_main(&mut self) -> bool {
        if self.topic.is_empty() {
            return false;
        }
        self.choose("");
        true
    }
}

// Shared by the Projects sidebar and the compact picker in Connected chats.
// The transcript never allocates a second navigation column.
pub(super) fn topic_rows(
    ui: &mut egui::Ui,
    p: &Project,
    active: Option<&str>,
    query: &str,
) -> Option<String> {
    let query = query.trim().to_lowercase();
    let mut picked = None;
    let mut other = false;
    let mut found = false;
    let height = if ui.available_width() < 390. {
        36.
    } else {
        30.
    };
    for t in &p.topics {
        if !query.is_empty() && !t.title.to_lowercase().contains(&query) {
            continue;
        }
        if t.unlinked && !other {
            ui.weak("Unlinked assignments").on_hover_text(
                "No unique thread ID was recorded. These assignments remain separate.",
            );
            other = true;
        }
        found = true;
        ui.push_id(&t.id, |ui| {
            ui.horizontal(|ui| {
                if t.sources.len() > 1 {
                    ui.small(format!("×{}", t.sources.len()))
                        .on_hover_text("Sessions in this thread");
                }
                let size = egui::vec2(ui.available_width().max(1.), height);
                if crate::desktop::thread_view::thread_button(
                    ui,
                    egui::RichText::new(&t.title),
                    size,
                    active == Some(&t.id),
                )
                .on_hover_text(&t.title)
                .clicked()
                {
                    picked = Some(t.id.clone());
                }
            });
        });
    }
    if !found {
        ui.weak("No matching threads");
    }
    picked
}
fn post(ui: &mut egui::Ui, m: &Post) {
    if let Some(n) = m.coordinator {
        ui.separator();
        ui.small(format!("Coordinator session {n}"));
    }
    if m.gap {
        ui.weak("The message this replies to is missing from local history.");
    }
    if m.anchor_only {
        ui.weak(format!(
            "{} · Original message unavailable on this device",
            when(m.at / 1000)
        ));
        return;
    }
    let user = m.role == "You";
    crate::desktop::message_row(ui, user, |ui| {
        ui.horizontal_wrapped(|ui| {
            if user {
                ui.label(
                    egui::RichText::new(&m.role)
                        .strong()
                        .color(widgets::muted()),
                );
            } else {
                ui.colored_label(crate::widgets::accent(), &m.role);
            }
            ui.small(when(m.at / 1000));
            if widgets::small(ui, widgets::Icon::Copy, "Copy message") {
                ui.ctx().copy_text(m.text.clone());
            }
        });
        if user {
            ui.add(egui::Label::new(&m.text).wrap().selectable(true));
        } else {
            super::claude::text(ui, &m.text);
        }
    });
    ui.add_space(8.);
}

fn part(
    ui: &mut egui::Ui,
    n: usize,
    item: &Source,
    open: &mut Option<String>,
    copies: Option<&BTreeMap<String, u64>>,
) {
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.strong(if n == 0 {
            "Assignment".to_string()
        } else {
            format!("Session {}", n + 1)
        });
        ui.small(when(item.at / 1000));
        if item.via_parent {
            ui.small("Via parent")
                .on_hover_text("Claude listed this assignment’s parent session under this thread.");
        }
        if copies.is_some_and(|c| !c.contains_key(&item.key)) {
            ui.weak("No saved copy");
        } else if copies.is_none() && ui.small_button("Open original").clicked() {
            *open = Some(item.key.clone());
        }
    });
    if item.unavailable {
        ui.weak("Incomplete local history. Only recovered records are shown.");
    }
    if !item.task.is_empty() {
        ui.add(egui::Label::new(&item.task).wrap().selectable(true));
    }
    if !item.reports.is_empty() {
        egui::CollapsingHeader::new(format!("Reports to coordinator · {}", item.reports.len()))
            .show(ui, |ui| {
                for reply in &item.reports {
                    ui.small(when(reply.at / 1000));
                    super::claude::text(ui, &reply.text);
                }
            });
    }
    for (i, agent) in item.agents.iter().enumerate() {
        egui::CollapsingHeader::new(format!("Agent · {}", agent.task))
            .id_salt(i)
            .show(ui, |ui| {
                super::claude::text(ui, &agent.answer);
            });
    }
    ui.add_space(8.);
}

fn topic_body(
    ui: &mut egui::Ui,
    topic: &Topic,
    open: &mut Option<String>,
    copies: Option<&BTreeMap<String, u64>>,
    focus: Option<&str>,
) {
    if topic.sources.is_empty() {
        ui.weak("Listed by Claude. The original session is unavailable on this device.");
    }
    if topic.unlinked {
        ui.weak("Assignment without a verified topic. No sessions were joined.");
    }
    let mut posts = topic.posts.iter().peekable();
    for (n, s) in topic.sources.iter().enumerate() {
        while posts.peek().is_some_and(|m| m.at < s.at) {
            post(ui, posts.next().unwrap());
        }
        let row = ui.push_id(&s.key, |ui| part(ui, n, s, open, copies));
        if focus == Some(&s.key) {
            row.response.scroll_to_me(Some(egui::Align::Min));
        }
    }
    for m in posts {
        post(ui, m);
    }
}
impl Panel {
    pub(super) fn show_project(
        &mut self,
        ui: &mut egui::Ui,
        lib: &Library,
        tx: &Tx,
        recent: &[crate::projects::Project],
    ) {
        let Some(p) = lib
            .index
            .timeline
            .as_deref()
            .filter(|p| p.key == self.selected)
        else {
            if lib.scanning {
                ui.label("Assembling the project from saved sessions…");
            } else {
                ui.weak("Project history unavailable. Check the local library or refresh.");
            }
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.heading(&p.title);
            if let Some(row) = lib.index.entries.values().find(|r| r.timeline == p.key) {
                super::links::picker(ui, lib, row, recent, tx);
            }
        });
        if let Some(key) = self.navigation.history(ui, p, None) {
            let back = std::mem::take(&mut self.navigation);
            self.select(key, tx);
            self.navigation = back;
        }
    }
}

/// Keep launches on their source message. A single coordinator request can
/// fan out to many workers, especially in a saved-only projection.
fn call_links(
    ui: &mut egui::Ui,
    p: &Project,
    m: &Post,
    jump: &mut Option<(String, Option<String>)>,
) {
    let Some(targets) = p.call_sites().get(&m.id) else {
        return;
    };
    let mut rows = |ui: &mut egui::Ui| {
        for (&i, source) in targets {
            let t = &p.topics[i];
            let label =
                egui::RichText::new(format!("↳ {}", t.title)).color(crate::widgets::accent());
            let button = egui::Button::new(label)
                .wrap()
                .min_size(egui::vec2(0., 32.));
            if ui
                .add(button)
                .on_hover_text("Open this sub-thread")
                .clicked()
            {
                *jump = Some((t.id.clone(), source.clone()));
            }
        }
    };
    if targets.len() > 3 {
        egui::CollapsingHeader::new(format!("↳ {} sub-threads", targets.len()))
            .id_salt("calls")
            .show(ui, rows);
    } else {
        rows(ui);
    }
    ui.add_space(6.);
}

fn saved_actions(
    ui: &mut egui::Ui,
    topic: &Topic,
    copies: &BTreeMap<String, u64>,
    open: &mut Option<String>,
    assignment: Option<&str>,
) {
    let saved = topic
        .sources
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, s)| copies.contains_key(&s.key));
    let matched = saved
        .clone()
        .find(|(_, s)| Some(s.key.as_str()) == assignment);
    let Some((_, selected)) = matched.or_else(|| saved.clone().next()) else {
        return;
    };
    let hint = if matched.is_some() {
        "Open the saved session for this message"
    } else {
        "Open the latest saved session for this task"
    };
    if ui.button("Open saved chat").on_hover_text(hint).clicked() {
        *open = Some(selected.key.clone());
    }
    let mut saved = saved.filter(|(_, s)| s.key != selected.key).peekable();
    if saved.peek().is_some() {
        ui.menu_button("Other sessions", |ui| {
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for (i, source) in saved {
                        let label = format!("Session {} · {}", i + 1, when(source.at / 1000));
                        if ui.button(label).clicked() {
                            *open = Some(source.key.clone());
                            ui.close_menu();
                        }
                    }
                });
        });
    }
}

fn summary(ui: &mut egui::Ui, p: &Project, topic: Option<&Topic>) {
    if let Some(t) = topic {
        ui.strong(&t.title);
        ui.label(format!(
            "{} sessions · {} replies · {} reports",
            t.sources.len(),
            t.posts.iter().filter(|m| m.role != "You").count(),
            t.sources.iter().map(|s| s.reports.len()).sum::<usize>()
        ));
        ui.separator();
    }
    ui.strong(&p.title);
    ui.label(format!("{} sub-threads", p.topics.len()));
    let missing_text = p.main.iter().filter(|m| m.anchor_only).count();
    ui.label(format!(
        "Read-only · {} sessions · {} main messages",
        p.sessions(),
        p.main.len() - missing_text
    ));
    ui.label(format!(
        "{} inline links at {} positions",
        p.call_sites()
            .values()
            .map(|links| links.len())
            .sum::<usize>(),
        p.call_sites().len()
    ));
    if missing_text > 0 {
        ui.weak(format!(
            "{missing_text} linked positions have no saved message text."
        ));
    }
    if p.missing > 0 {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("Incomplete sessions · {}", p.missing),
        );
    }
    if p.conflicts > 0 {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("Conflicting messages · {}", p.conflicts),
        );
    }
    ui.weak(format!(
        "Combined {} repeat sightings by message ID.",
        p.repeats
    ));
    ui.weak("Local records may omit cloud activity.");
}

impl Navigation {
    pub(super) fn history(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        copies: Option<&BTreeMap<String, u64>>,
    ) -> Option<String> {
        self.reconcile(p);
        let dismissed = ui.make_persistent_id(("hide-project-summary", &p.key));
        let hidden = ui.data(|d| d.get_temp::<bool>(dismissed)).unwrap_or(false);
        let bounds = ui.available_rect_before_wrap();
        let layout = chat_layout::Layout::reader(bounds, !hidden);
        if let Some(rect) = layout.plan {
            let mut side = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("project-summary")
                    .max_rect(rect),
            );
            egui::Frame::new()
                .fill(widgets::panel())
                .stroke(egui::Stroke::new(1_f32, widgets::line()))
                .corner_radius(12)
                .inner_margin(12)
                .show(&mut side, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        widgets::symbol(ui, widgets::Icon::Plan, widgets::accent());
                        ui.strong("Summary");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::close_button(ui, "Close summary").clicked() {
                                ui.data_mut(|d| d.insert_temp(dismissed, true));
                            }
                        });
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt(("project-summary", &p.key, &self.topic))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            summary(ui, p, p.topics.iter().find(|t| t.id == self.topic))
                        });
                });
        }
        chat_layout::column(ui, layout.column, |ui| {
            self.transcript(ui, p, copies, layout.plan.is_none(), dismissed)
        })
    }

    fn transcript(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        copies: Option<&BTreeMap<String, u64>>,
        compact: bool,
        dismissed: egui::Id,
    ) -> Option<String> {
        let mut open = None;
        let mut jump = None;
        let topic = p.topics.iter().find(|t| t.id == self.topic);
        let width = (ui.available_width() - 34.).clamp(146., 340.);
        let height = (ui.available_height() * 0.55).clamp(90., 360.);
        ui.horizontal_wrapped(|ui| {
            // Connected chats already supplies the main/back button.
            if copies.is_some() && topic.is_some() && ui.button("← Main").clicked() {
                jump = Some((String::new(), None));
            }
            if !p.topics.is_empty() {
                ui.menu_button(format!("Threads · {}", p.topics.len()), |ui| {
                    ui.set_width(width);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Find a thread")
                            .desired_width(f32::INFINITY),
                    );
                    let picked = egui::ScrollArea::vertical()
                        .max_height(height)
                        .id_salt(("picker", &p.key))
                        .show(ui, |ui| topic_rows(ui, p, Some(&self.topic), &self.filter))
                        .inner;
                    if let Some(id) = picked {
                        jump = Some((id, None));
                        self.filter.clear();
                        ui.close_menu();
                    }
                });
            }
            if compact {
                let label = if p.missing > 0 || p.conflicts > 0 {
                    "⚠ Summary"
                } else {
                    "Summary"
                };
                ui.menu_button(label, |ui| {
                    ui.set_max_width(width);
                    if ui.data(|d| d.get_temp::<bool>(dismissed)).unwrap_or(false)
                        && ui.button("Show beside chat when space permits").clicked()
                    {
                        ui.data_mut(|d| d.remove::<bool>(dismissed));
                        ui.close_menu();
                    }
                    summary(ui, p, topic);
                });
            }
            if let (Some(t), Some(copies)) = (topic, copies) {
                saved_actions(ui, t, copies, &mut open, self.assignment.as_deref());
            }
        });
        ui.strong(topic.map_or("Main conversation", |t| &t.title));
        ui.separator();
        let focus = self.focus.take();
        egui::ScrollArea::vertical()
            .id_salt(("history", &p.key, &self.topic))
            .auto_shrink([false, false])
            .stick_to_bottom(focus.is_none())
            .show(ui, |ui| {
                if let Some(t) = topic {
                    topic_body(ui, t, &mut open, copies, focus.as_deref());
                    return;
                }
                if p.main.is_empty() {
                    ui.weak(
                        "No coordinator messages saved locally. Select a thread to see its work.",
                    );
                }
                let start = p.main.len().saturating_sub(48 + self.older);
                if start > 0 && ui.button(format!("Earlier messages · {start}")).clicked() {
                    self.older += 48;
                }
                for m in &p.main[start..] {
                    ui.push_id(&m.id, |ui| {
                        post(ui, m);
                        call_links(ui, p, m, &mut jump);
                    });
                }
            });
        if let Some((id, source)) = jump {
            self.choose(&id);
            self.assignment = source.clone();
            self.focus = source;
        }
        open
    }
}
