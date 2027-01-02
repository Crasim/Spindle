//! Saved Claude imports are real chats, even when the live library is off.
//! Fold only verified project envelopes. Project membership alone is not a link.
use super::{View, egui, libraries, timeline};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[cfg(all(test, not(target_os = "android")))]
mod tests;

#[derive(Default)]
struct Channel;

#[derive(Clone)]
struct Envelope {
    project: String,
    prompt: Option<String>,
}

impl egui::cache::ComputerMut<&str, Option<Envelope>> for Channel {
    fn compute(&mut self, text: &str) -> Option<Envelope> {
        let doc = roxmltree::Document::parse(text).ok()?;
        let root = doc.root_element();
        if !root.has_tag_name("wake") {
            return None;
        }
        let p = root.children().find(|n| n.has_tag_name("project"))?;
        let key = p.attribute("id")?;
        if p.attribute("type") != Some("project") || key.is_empty() || key.len() > 180 {
            return None;
        }
        let prompt = p
            .descendants()
            .find(|node| {
                node.has_tag_name("message")
                    && node.attribute("from") == Some("human")
                    && node.attribute("trigger") == Some("true")
            })
            .and_then(|node| node.text())
            .and_then(crate::conversation_import::titles::prompt_title);
        Some(Envelope {
            project: key.to_owned(),
            prompt,
        })
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Group {
    ids: BTreeMap<u64, String>,
    labels: BTreeMap<u64, String>,
    unread: usize,
    project: Option<std::sync::Arc<libraries::timeline::Project>>,
    active: Option<String>,
    loading: bool,
    error: Option<String>,
}

pub(in crate::desktop) type Groups = BTreeMap<PathBuf, BTreeMap<String, Group>>;

pub(in crate::desktop) fn collect(
    ui: &egui::Ui,
    app: &crate::desktop::Desktop,
    rows: impl Iterator<Item = u64>,
) -> Groups {
    let view = &app.view;
    let state = &view.state;
    let lib = &state.libraries;
    let mut out = Groups::new();
    for id in rows {
        let Some((t, history)) = state.thread_data(id) else {
            continue;
        };
        let Some(path) = &t.project else { continue };
        let Some(sid) = t
            .imported_from
            .as_deref()
            .and_then(|o| o.strip_prefix("claude-code:"))
            .filter(|s| !s.is_empty() && s.len() <= 150)
        else {
            continue;
        };
        // Never bury a working copy, explicit organization or a request for input.
        if t.archived
            || t.pinned
            || t.project_lead
            || !t.section.is_empty()
            || !state.historical_import(id)
            || view.working_in(id)
            || !t.questions.is_empty()
            || state.requests.iter().any(|r| r.chat == id && !r.approved)
        {
            continue;
        }
        // A coordinator can hand off a task before Claude records the wake.
        // Ignore only relay envelopes before the first ordinary user message.
        let Some(raw) = history
            .iter()
            .take(16)
            .find(|m| m.is_user() && !m.content.trim_start().starts_with("<relay "))
            .map(|m| m.content.trim())
            .filter(|s| s.len() <= 1024 * 1024 && s.starts_with("<wake"))
        else {
            continue;
        };
        let Some(envelope) = ui.memory_mut(|m| {
            m.caches
                .cache::<egui::cache::FrameCache<Option<Envelope>, Channel>>()
                .get(raw)
        }) else {
            continue;
        };
        let group = out
            .entry(path.clone())
            .or_default()
            .entry(envelope.project)
            .or_default();
        group.ids.insert(id, sid.to_owned());
        if !t.title_edited {
            group.labels.insert(id, envelope.prompt.unwrap_or_default());
        }
        group.unread += usize::from(state.unread.contains(&id));
    }
    for (path, groups) in &mut out {
        groups.retain(|_, g| g.ids.len() > 1);
        for (key, group) in groups.iter_mut() {
            let belongs = |preview: &&Preview| {
                &preview.path == path && preview.channel == *key && preview.sessions == group.ids
            };
            let preview = app.projects.claude.as_ref().filter(belongs);
            let outline = app.projects.outline.as_ref().filter(belongs);
            let connected = lib.index.timeline.as_ref().filter(|p| {
                app.connected.selected == p.key
                    && lib.enabled.contains("claude-code")
                    && lib.index.entries.values().any(|s| {
                        s.timeline == p.key
                            && s.host.is_empty()
                            && group.ids.values().any(|sid| *sid == s.sid)
                    })
            });
            let current = preview.or(outline);

            let active = if app.page == super::Page::Project {
                preview.map(|b| b.navigation.topic.as_str())
            } else if app.page == super::Page::Connected && connected.is_some() {
                Some(app.connected.navigation.topic.as_str())
            } else {
                None
            };

            group.active = active.map(str::to_owned);
            group.loading = current.is_some_and(|b| b.pending.is_some());
            group.error = current.and_then(|b| b.error.clone());
            group.project = current
                .and_then(|b| b.book.as_ref()?.timeline.clone())
                .or_else(|| connected.cloned());
            // Several independent Claude sessions can start from one user
            // request. Distinguish them without changing a saved chat title.
            let mut counts = BTreeMap::<String, usize>::new();
            for name in group.labels.values() {
                *counts.entry(name.clone()).or_default() += 1;
            }
            let mut next = BTreeMap::<String, usize>::new();
            for (&id, name) in &mut group.labels {
                if name.is_empty() {
                    *name = format!("Claude session #{id}");
                } else if counts[name.as_str()] > 1 {
                    let ordinal = next.entry(name.clone()).or_default();
                    *ordinal += 1;
                    *name = format!("{ordinal}/{} · {name}", counts[name.as_str()]);
                }
            }
        }
    }
    out.retain(|_, g| !g.is_empty());
    out
}

pub(in crate::desktop) fn display_title<'a>(
    groups: &'a Groups,
    path: &std::path::Path,
    id: u64,
) -> Option<&'a str> {
    groups
        .get(path)?
        .values()
        .find_map(|g| g.labels.get(&id).map(String::as_str))
}

pub(in crate::desktop) fn entry_count(
    groups: &Groups,
    path: &std::path::Path,
    count: usize,
) -> usize {
    let folded = groups
        .get(path)
        .into_iter()
        .flat_map(|channels| channels.values())
        .map(|g| g.ids.len() - 1)
        .sum();
    count.saturating_sub(folded)
}

pub(in crate::desktop) struct Open {
    path: PathBuf,
    channel: String,
    topic: String,
    peek: bool,
    sessions: BTreeMap<u64, String>,
}

/// Both lists keep their normal row actions when the user reveals saved copies.
pub(in crate::desktop) fn controls(
    ui: &mut egui::Ui,
    view: &View,
    path: &std::path::Path,
    groups: &Groups,
    open: &mut Option<Open>,
    hidden: &mut BTreeSet<u64>,
) {
    let Some(matches) = groups.get(path) else {
        return;
    };
    for (n, (key, group)) in matches.iter().enumerate() {
        ui.push_id(("claude-group", path, key), |ui| {
            let first = *group.ids.keys().next().unwrap();
            let project = group.project.as_deref();
            let active = group.active.as_deref();
            let request = |topic: String, peek: bool| Open {
                path: path.to_owned(),
                channel: key.clone(),
                sessions: group.ids.clone(),
                topic,
                peek,
            };
            let id = ui.make_persistent_id("subthreads");
            let mut expanded = (group.project.is_some() || group.loading || group.error.is_some())
                && ui
                    .data(|d| d.get_temp::<bool>(id))
                    .unwrap_or(active.is_some());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                let toggle = egui::Button::new(if expanded { "▾" } else { "▸" })
                    .frame(false)
                    .min_size(egui::vec2(28., 34.));
                if ui
                    .add(toggle)
                    .on_hover_text("Show or hide sub-threads")
                    .clicked()
                {
                    expanded = !expanded;
                    if expanded && project.is_none() && !group.loading {
                        *open = Some(request(String::new(), true));
                    }
                    ui.data_mut(|d| d.insert_temp(id, expanded));
                }
                if let Some(badge) =
                    crate::desktop::source_badge::Badge::for_chat(&view.state, first)
                {
                    badge.show(ui);
                }
                let mut title = "Main conversation".to_owned();
                if matches.len() > 1 {
                    title.push_str(&format!(" · {}", n + 1));
                }
                let size = egui::vec2(ui.available_width().max(1.), 34.);
                if crate::desktop::thread_view::thread_button(
                    ui,
                    egui::RichText::new(title).strong(),
                    size,
                    active == Some(""),
                )
                .on_hover_text("Read the main conversation and its sub-threads")
                .clicked()
                {
                    *open = Some(request(String::new(), false));
                    ui.data_mut(|d| d.insert_temp(id, true));
                }
            });
            if expanded {
                ui.indent("children", |ui| {
                    if let Some(p) = project {
                        let filter_id = id.with("filter");
                        let mut filter = ui
                            .data(|d| d.get_temp::<String>(filter_id))
                            .unwrap_or_default();
                        if p.topics.len() > 6
                            && ui
                                .add(
                                    egui::TextEdit::singleline(&mut filter)
                                        .hint_text(format!("Find a thread · {}", p.topics.len()))
                                        .desired_width(f32::INFINITY),
                                )
                                .changed()
                        {
                            ui.data_mut(|d| d.insert_temp(filter_id, filter.clone()));
                        }
                        if p.topics.len() <= 6 {
                            filter.clear();
                        }
                        if let Some(topic) = timeline::topic_rows(ui, p, active, &filter) {
                            *open = Some(request(topic, false));
                        }
                    } else if let Some(err) = group.error.as_ref() {
                        ui.weak(err);
                    } else {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("Reading threads…");
                        });
                    }
                });
            }
            let mut label = format!("Saved sessions · {}", group.ids.len());
            if group.unread > 0 {
                label.push_str(&format!(" · {} unread", group.unread));
            }
            let state_id = ui.make_persistent_id("saved");
            let mut expanded = ui.data(|d| d.get_temp::<bool>(state_id)).unwrap_or(false);
            ui.horizontal(|ui| {
                let label =
                    egui::RichText::new(format!("{} {label}", if expanded { "▾" } else { "▸" }));
                let label = if group.unread > 0 {
                    label.color(crate::widgets::accent())
                } else {
                    label.weak()
                };
                if ui
                    .add(egui::Button::new(label).frame(false).truncate())
                    .clicked()
                {
                    expanded = !expanded;
                    ui.data_mut(|d| d.insert_temp(state_id, expanded));
                }
            });
            if !expanded {
                hidden.extend(group.ids.keys().copied());
            }
        });
    }
}

pub(in crate::desktop) struct Preview {
    path: PathBuf,
    channel: String,
    sessions: BTreeMap<u64, String>,
    navigation: timeline::Navigation,
    pending: Option<std::sync::mpsc::Receiver<anyhow::Result<libraries::Index>>>,
    book: Option<std::sync::Arc<libraries::Index>>,
    copies: BTreeMap<String, u64>,
    mapped: BTreeMap<u64, std::sync::Arc<libraries::timeline::routes::Route>>,
    error: Option<String>,
}

impl Preview {
    fn new(request: &Open, view: &View) -> Self {
        let mut preview = Self {
            path: request.path.clone(),
            channel: request.channel.clone(),
            sessions: request.sessions.clone(),
            navigation: Default::default(),
            pending: None,
            book: None,
            copies: Default::default(),
            mapped: Default::default(),
            error: None,
        };
        preview.refresh(view);
        preview
    }
    fn project(&self) -> Option<&libraries::timeline::Project> {
        self.book.as_ref()?.timeline.as_deref()
    }
    pub(in crate::desktop) fn back(&mut self) -> bool {
        self.navigation.back_to_main()
    }

    fn refresh(&mut self, view: &View) {
        if self.pending.is_some() {
            return;
        }
        let title = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let channel = self.channel.clone();
        // History is copy-on-write. Parse only on open, refresh or a new map,
        // off the UI thread. Only validated navigation metadata is portable.
        let saved = self
            .sessions
            .iter()
            .filter_map(|(&id, sid)| {
                let (thread, history) = view.state.thread_data(id)?;
                if thread.archived
                    || thread.project.as_ref() != Some(&self.path)
                    || !view.state.historical_import(id)
                    || thread
                        .imported_from
                        .as_deref()?
                        .strip_prefix("claude-code:")?
                        != sid
                {
                    return None;
                }
                Some((
                    id,
                    if thread.title_edited {
                        thread.title.clone()
                    } else {
                        String::new()
                    },
                    history.clone(),
                    thread.claude_route.clone().filter(|r| {
                        r.valid_for(thread.imported_from.as_deref().unwrap_or_default())
                    }),
                ))
            })
            .collect::<Vec<_>>();
        self.mapped = saved
            .iter()
            .filter_map(|(id, _, _, r)| Some((*id, r.clone()?)))
            .collect();
        #[cfg(not(target_os = "android"))]
        let ids = self.sessions.values().cloned().collect();
        #[cfg(not(target_os = "android"))]
        let previous = self.book.clone().filter(|b| !b.entries.is_empty());
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        self.error = None;
        std::thread::spawn(move || {
            #[cfg(not(target_os = "android"))]
            {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(anyhow::Error::from)
                    .and_then(|rt| rt.block_on(libraries::preview_imports(&ids, previous.clone())));
                if result.is_ok() || previous.is_some() {
                    let _ = tx.send(result);
                    return;
                }
            }
            let p = libraries::timeline::Project::from_saved(&channel, title, saved);
            let mut index = libraries::Index::default();
            index.timeline = Some(std::sync::Arc::new(p));
            let _ = tx.send(Ok(index));
        });
    }

    fn poll(&mut self, ctx: &egui::Context, view: &View, tx: &super::Tx) {
        let Some(rx) = &self.pending else {
            // An open saved-only project should pick up newly arrived links
            // without requiring the user to close and reopen the drawer.
            if self.error.is_none()
                && self.book.as_ref().is_some_and(|b| b.entries.is_empty())
                && self.sessions.iter().any(|(&id, sid)| {
                    let Some((t, _)) = view.state.thread_data(id) else {
                        return false;
                    };
                    !t.archived
                        && t.project.as_ref() == Some(&self.path)
                        && t.imported_from
                            .as_deref()
                            .and_then(|s| s.strip_prefix("claude-code:"))
                            == Some(sid)
                        && view.state.historical_import(id)
                        && t.claude_route.as_ref() != self.mapped.get(&id)
                })
            {
                self.refresh(view);
                ctx.request_repaint();
            }
            return;
        };
        let result = match rx.try_recv() {
            Ok(value) => value,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
                return;
            }
            Err(_) => Err(anyhow::anyhow!("Claude project reader stopped.")),
        };
        self.pending = None;
        match result {
            Ok(book) => {
                if book
                    .timeline
                    .as_ref()
                    .is_some_and(|p| p.channel == self.channel)
                {
                    let routes = libraries::timeline::routes::capture(&book, &view.state);
                    if !routes.is_empty() {
                        libraries::issue(tx, libraries::Action::ThreadMap(routes));
                    }
                }
                self.copies = if book.entries.is_empty() {
                    self.sessions
                        .keys()
                        .map(|&id| (format!("saved/{id}"), id))
                        .collect()
                } else {
                    let ids: BTreeMap<_, _> =
                        self.sessions.iter().map(|(&id, sid)| (sid, id)).collect();
                    book.entries
                        .values()
                        .filter_map(|s| ids.get(&s.sid).map(|&id| (s.key.clone(), id)))
                        .collect()
                };
                self.book = Some(std::sync::Arc::new(book));
            }
            Err(err) => self.error = Some(format!("{err:#}")),
        }
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        view: &View,
        tx: &super::Tx,
        back: &mut bool,
    ) -> Option<u64> {
        self.poll(ui.ctx(), view, tx);
        ui.horizontal_wrapped(|ui| {
            *back = ui.button("← Project").clicked();
            if self.pending.is_some() {
                ui.spinner();
                ui.weak("Reading threads…");
            } else if ui.button("Refresh").clicked() {
                self.refresh(view);
            }
            if self.project().is_some_and(|p| p.key.starts_with("saved:")) {
                ui.weak("Saved history · partial")
                    .on_hover_text("Only messages in your saved copies are available. Assignments without a thread ID are listed individually.");
            }
        });
        if let Some(err) = &self.error {
            ui.colored_label(ui.visuals().warn_fg_color, err);
        }
        let book = self.book.as_ref()?;
        let p = book.timeline.as_ref()?;
        let key = self.navigation.history(ui, p, Some(&self.copies))?;
        let id = *self.copies.get(&key)?;
        let (thread, _) = view.state.thread_data(id)?;
        let sid = self.sessions.get(&id)?;
        (thread.project.as_ref() == Some(&self.path)
            && !thread.archived
            && thread
                .imported_from
                .as_deref()?
                .strip_prefix("claude-code:")?
                == sid
            && (book.entries.is_empty() || &book.entries.get(&key)?.sid == sid))
            .then_some(id)
    }
}

impl crate::desktop::Desktop {
    pub(in crate::desktop) fn poll_claude_outline(&mut self, ctx: &egui::Context) {
        for p in [&mut self.projects.claude, &mut self.projects.outline]
            .into_iter()
            .flatten()
        {
            p.poll(ctx, &self.view, &self.tx);
        }
    }

    pub(in crate::desktop) fn open_claude_project(&mut self, request: Open) {
        use crate::desktop::Page;
        if request.peek {
            // Expanding a tree is not navigation. In particular keep the
            // phone drawer and current document open until a row is tapped.
            self.projects.outline = Some(Preview::new(&request, &self.view));
            return;
        }
        let matches = |p: &Preview| {
            p.path == request.path && p.channel == request.channel && p.sessions == request.sessions
        };
        if self.page == Page::Project
            && let Some(preview) = &mut self.projects.claude
            && matches(preview)
        {
            preview.navigation.choose(&request.topic);
            self.dismiss_details();
            return;
        }
        let lib = &self.view.state.libraries;
        if lib.enabled.contains("claude-code") {
            let ids: BTreeSet<_> = request.sessions.values().map(String::as_str).collect();
            let keys: BTreeSet<_> = lib
                .index
                .entries
                .values()
                .filter(|s| {
                    s.kind == "claude-code"
                        && s.host.is_empty()
                        && ids.contains(s.sid.as_str())
                        && !s.timeline.is_empty()
                })
                .map(|s| s.timeline.clone())
                .collect();
            if keys.len() == 1 {
                let key = keys.into_iter().next().unwrap();
                self.navigate_to(Page::Connected);
                if self.connected.selected != key {
                    self.connected.select(key, &self.tx);
                }
                self.connected.navigation.choose(&request.topic);
                return;
            }
        }
        let mut preview = self
            .projects
            .outline
            .take()
            .filter(matches)
            .unwrap_or_else(|| Preview::new(&request, &self.view));
        preview.navigation.choose(&request.topic);
        // Synced imports can refer to a folder that exists only on the source device.
        self.projects.home = self
            .projects
            .home
            .iter()
            .chain(&self.projects.recent)
            .find(|p| p.path == request.path)
            .cloned();
        self.projects.reset_preview_forms();
        self.navigate_to(Page::Project);
        self.projects.claude = Some(preview);
    }

    pub(in crate::desktop) fn preview_claude_project(&mut self, ui: &mut egui::Ui) {
        let mut back = false;
        if let Some(preview) = &mut self.projects.claude {
            if let Some(id) = preview.show(ui, &self.view, &self.tx, &mut back) {
                self.open_conversation(id);
            } else if back {
                self.projects.claude = None;
            }
        }
    }
}
