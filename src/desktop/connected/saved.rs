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
}

pub(in crate::desktop) type Groups = BTreeMap<PathBuf, BTreeMap<String, Group>>;

pub(in crate::desktop) fn collect(
    ui: &egui::Ui,
    view: &View,
    rows: impl Iterator<Item = u64>,
) -> Groups {
    let state = &view.state;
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
    for groups in out.values_mut() {
        groups.retain(|_, g| g.ids.len() > 1);
        for group in groups.values_mut() {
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
            if !cfg!(target_os = "android") {
                ui.horizontal(|ui| {
                    if let Some(badge) =
                        crate::desktop::source_badge::Badge::for_chat(&view.state, first)
                    {
                        badge.show(ui);
                    }
                    let mut title = "Main conversation".to_owned();
                    if matches.len() > 1 {
                        title.push_str(&format!(" · {}", n + 1));
                    }
                    let size = egui::vec2(ui.available_width(), 28.);
                    let button = crate::desktop::thread_view::thread_button(
                        ui,
                        egui::RichText::new(title).strong(),
                        size,
                        false,
                    );
                    if button
                        .on_hover_text(
                            "Read the Claude project and its task threads from local history.",
                        )
                        .clicked()
                    {
                        *open = Some(Open {
                            path: path.to_owned(),
                            sessions: group.ids.clone(),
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
                if cfg!(target_os = "android")
                    && let Some(badge) =
                        crate::desktop::source_badge::Badge::for_chat(&view.state, first)
                {
                    badge.show(ui);
                }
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

#[cfg(not(target_os = "android"))]
pub(in crate::desktop) struct Preview {
    sessions: BTreeMap<u64, String>,
    navigation: timeline::Navigation,
    pending: Option<std::sync::mpsc::Receiver<anyhow::Result<libraries::Index>>>,
    book: Option<std::sync::Arc<libraries::Index>>,
    copies: BTreeMap<String, u64>,
    error: Option<String>,
}

#[cfg(not(target_os = "android"))]
impl Preview {
    fn refresh(&mut self) {
        let ids = self.sessions.values().cloned().collect();
        let previous = self.book.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        self.error = None;
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(libraries::preview_imports(&ids, previous)));
            let _ = tx.send(result);
        });
    }

    fn show(&mut self, ui: &mut egui::Ui, view: &View, back: &mut bool) -> Option<u64> {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(value) => Some(value),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err(anyhow::anyhow!("Claude project reader stopped."))),
            };
            if let Some(result) = result {
                self.pending = None;
                match result {
                    Ok(book) => {
                        let ids: BTreeMap<_, _> =
                            self.sessions.iter().map(|(&id, sid)| (sid, id)).collect();
                        self.copies = book
                            .entries
                            .values()
                            .filter_map(|s| ids.get(&s.sid).map(|&id| (s.key.clone(), id)))
                            .collect();
                        self.book = Some(std::sync::Arc::new(book));
                    }
                    Err(err) => self.error = Some(format!("{err:#}")),
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            *back = ui.button("← Project").clicked();
            if let Some(p) = self.book.as_ref().and_then(|b| b.timeline.as_ref()) {
                ui.heading(&p.title);
            }
            if self.pending.is_some() {
                ui.spinner();
                ui.weak("Reading local Claude sessions…");
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(120));
            } else if ui.button("Refresh").clicked() {
                self.refresh();
            }
        });
        if let Some(err) = &self.error {
            ui.colored_label(ui.visuals().warn_fg_color, err);
            ui.weak("Your copies are available under Saved sessions on the project page.");
        }
        let book = self.book.as_ref()?;
        let p = book.timeline.as_ref()?;
        let key = self.navigation.history(ui, p, Some(&self.copies))?;
        let id = *self.copies.get(&key)?;
        let (thread, _) = view.state.thread_data(id)?;
        (thread
            .imported_from
            .as_deref()?
            .strip_prefix("claude-code:")?
            == book.entries.get(&key)?.sid)
            .then_some(id)
    }
}

impl crate::desktop::Desktop {
    pub(in crate::desktop) fn open_claude_project(&mut self, request: Open) {
        use crate::desktop::Page;
        let lib = &self.view.state.libraries;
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
        if lib.enabled.contains("claude-code") && keys.len() == 1 {
            self.navigate_to(Page::Connected);
            self.connected
                .select(keys.into_iter().next().unwrap(), &self.tx);
            return;
        }
        #[cfg(not(target_os = "android"))]
        {
            self.open_project(&request.path);
            if self.page != Page::Project
                || !self
                    .projects
                    .home
                    .as_ref()
                    .is_some_and(|p| p.path == request.path)
            {
                return;
            }
            let mut preview = Preview {
                sessions: request.sessions,
                navigation: Default::default(),
                pending: None,
                book: None,
                copies: Default::default(),
                error: None,
            };
            preview.refresh();
            self.projects.claude = Some(preview);
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(in crate::desktop) fn preview_claude_project(&mut self, ui: &mut egui::Ui) {
        let mut back = false;
        if let Some(preview) = &mut self.projects.claude {
            if let Some(id) = preview.show(ui, &self.view, &mut back) {
                self.open_conversation(id);
            } else if back {
                self.projects.claude = None;
            }
        }
    }
}
