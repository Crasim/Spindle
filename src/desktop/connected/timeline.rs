//! Local project navigation. Project keys only select a read-only view.
//! Only an original session key can be used to branch, share, or send.
use super::{Library, Panel, Session, Tx, egui, when};
use crate::libraries::timeline::{Post, Project, Source, Topic};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(all(test, not(target_os = "android")))]
mod tests;

#[derive(Default)]
pub(super) struct Navigation {
    pub project: String,
    pub topic: String,
    pub filter: String,
    pub older: usize,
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
    fn choose(&mut self, id: &str) {
        self.topic = id.to_owned();
        self.older = 0;
    }

    fn reconcile(&mut self, p: &Project) {
        if self.topic.is_empty() || p.topics.iter().any(|t| t.id == self.topic) {
            return;
        }
        // A directory can arrive after its assignment. Keep the reader in
        // the same conversation when the temporary entry gains a topic.
        let destination = self.topic.strip_prefix("unlinked/").and_then(|key| {
            p.topics
                .iter()
                .find(|t| t.sources.iter().any(|s| s.key == key))
        });
        self.choose(destination.map_or("", |t| &t.id));
    }

    fn topics(&mut self, ui: &mut egui::Ui, p: &Project) {
        if button(ui, "Main conversation", self.topic.is_empty()) {
            self.choose("");
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Find a thread")
                .desired_width(f32::INFINITY),
        );
        let query = self.filter.to_lowercase();
        let show = |ui: &mut egui::Ui, nav: &mut Self, unlinked: bool| {
            for topic in p
                .topics
                .iter()
                .filter(|t| t.unlinked == unlinked && t.title.to_lowercase().contains(&query))
            {
                ui.push_id(&topic.id, |ui| {
                    ui.horizontal(|ui| {
                        if topic.sources.len() > 1 {
                            ui.weak(format!("×{}", topic.sources.len()))
                                .on_hover_text("Local sessions");
                        }
                        if button(ui, &topic.title, topic.id == nav.topic) {
                            nav.choose(&topic.id);
                        }
                    });
                });
            }
        };
        let tasks = p.topics.iter().filter(|t| !t.unlinked).count();
        if tasks > 0 {
            egui::CollapsingHeader::new(format!("Task threads · {tasks}"))
                .id_salt(("tasks", &p.key, !query.is_empty()))
                .default_open(tasks <= 5 || !self.topic.is_empty() || !query.is_empty())
                .show(ui, |ui| show(ui, self, false));
        }
        let other = p.topics.iter().filter(|t| t.unlinked).count();
        if other > 0 {
            egui::CollapsingHeader::new(format!("Unlinked assignments · {other}"))
                .default_open(!query.is_empty() || self.topic.starts_with("unlinked/"))
                .show(ui, |ui| {
                    ui.weak("No unique thread ID was recorded. These assignments remain separate.");
                    show(ui, self, true);
                });
        }
    }
}

fn post(ui: &mut egui::Ui, m: &Post) {
    if let Some(n) = m.coordinator {
        ui.separator();
        ui.small(format!("Coordinator session {n}"));
    }
    if m.gap {
        ui.weak("The message this replies to is missing from local history.");
    }
    ui.horizontal_wrapped(|ui| {
        if m.role == "Claude" {
            ui.colored_label(crate::widgets::accent(), &m.role);
        } else {
            ui.strong(&m.role);
        }
        ui.small(when(m.at / 1000));
    });
    super::claude::text(ui, &m.text);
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
        ui.push_id(&s.key, |ui| part(ui, n, s, open, copies));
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

impl Navigation {
    pub(super) fn history(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        copies: Option<&BTreeMap<String, u64>>,
    ) -> Option<String> {
        let nav = self;
        nav.reconcile(p);
        let linked = p.topics.iter().filter(|t| !t.unlinked).count();
        heading(ui, "Claude", linked, "thread");
        if p.missing > 0 || p.conflicts > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "Incomplete sessions · {}    Conflicting messages · {}",
                    p.missing, p.conflicts
                ),
            );
        }
        ui.weak(format!(
            "Read-only · {} sessions · {} main messages · Local records may omit cloud activity.",
            p.sessions(),
            p.main.len()
        ))
        .on_hover_text(format!(
            "Combined {} repeat sightings by message ID. Only confirmed topics are grouped.",
            p.repeats
        ));
        ui.separator();
        let mut open = None;
        let mut jump = None;
        let mut body = |ui: &mut egui::Ui, nav: &mut Navigation| {
            let topic = p.topics.iter().find(|t| t.id == nav.topic);
            ui.horizontal_wrapped(|ui| {
                if topic.is_some() && ui.small_button("← Main").clicked() {
                    jump = Some(String::new());
                }
                // The transcript initially scrolls to the bottom. Keep the
                // saved chat reachable even when the assignment is far above.
                if let (Some(t), Some(copies)) = (topic, copies) {
                    let mut saved = t
                        .sources
                        .iter()
                        .enumerate()
                        .rev()
                        .filter(|(_, s)| copies.contains_key(&s.key));
                    if let Some((_, last)) = saved.next() {
                        if ui
                            .small_button("Open saved chat")
                            .on_hover_text("Open the latest saved session for this task")
                            .clicked()
                        {
                            open = Some(last.key.clone());
                        }
                        if t.sources
                            .iter()
                            .filter(|s| copies.contains_key(&s.key))
                            .count()
                            > 1
                        {
                            ui.menu_button("Earlier sessions", |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(240.)
                                    .show(ui, |ui| {
                                        for (i, source) in saved {
                                            if ui
                                                .button(format!(
                                                    "Session {} · {}",
                                                    i + 1,
                                                    when(source.at / 1000)
                                                ))
                                                .clicked()
                                            {
                                                open = Some(source.key.clone());
                                                ui.close_menu();
                                            }
                                        }
                                    });
                            });
                        }
                    }
                }
                ui.strong(topic.map_or("Main conversation", |t| &t.title));
            });
            egui::ScrollArea::vertical().id_salt(("history",&p.key,&nav.topic)).auto_shrink([false,false])
                .stick_to_bottom(true).show(ui,|ui|{
                    if let Some(t)=topic {
                        topic_body(ui,t,&mut open,copies);
                    } else {
                        if p.main.is_empty(){ui.weak("No coordinator messages saved locally. Select a thread to see its work.");}
                        let start=p.main.len().saturating_sub(48+nav.older);
                        if start>0 && ui.button(format!("Earlier messages · {start}")).clicked(){nav.older+=48;}
                        for m in &p.main[start..] {
                            ui.push_id(&m.id, |ui| {
                                post(ui,m);
                                for t in p.topics.iter().filter(|t|!t.unlinked && (t.id == m.id
                                    || t.sources.iter().any(|s|s.triggers.contains(&m.id)))) {
                                    if ui.link(format!("↳ {}",t.title)).clicked(){jump=Some(t.id.clone());}
                                }
                            });
                        }
                    }
                });
        };
        if ui.available_width() > 660. {
            // Both scroll areas need independent bounds. In a horizontal UI
            // a wrapped message can otherwise reserve the full window width.
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
            let split = rect.left() + (rect.width() * 0.31).min(305.);
            let mut left = rect;
            left.max.x = split - 8.;
            let mut right = rect;
            right.min.x = split + 10.;
            ui.painter().vline(
                split,
                rect.y_range(),
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
            let mut column = |name, bounds| {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(name)
                        .max_rect(bounds)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(bounds.intersect(ui.clip_rect()));
                child
            };
            let mut rail = column("topic rail", left);
            egui::ScrollArea::vertical()
                .id_salt(("topics", &p.key))
                .auto_shrink([false, false])
                .show(&mut rail, |ui| nav.topics(ui, p));
            body(&mut column("project history", right), nav);
        } else {
            egui::CollapsingHeader::new("Browse threads")
                .id_salt((&p.key, &nav.topic))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(240.)
                        .show(ui, |ui| nav.topics(ui, p));
                });
            body(ui, nav);
        }
        if let Some(id) = jump {
            nav.choose(&id);
        }
        open
    }
}
