use super::*;
use crate::state::{State, ThreadInfo};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
mod index;
use index::{Library, Needle};

const PAGE: usize = 50;

#[derive(Default, Clone, PartialEq)]
struct Filters {
    project: Option<PathBuf>,
    source: Option<String>,
    device: Option<String>,
    since: String,
    hide_archived: bool,
}

#[derive(Default)]
pub(super) struct ChatSearch {
    query: String,
    focus: bool,
    filters: Filters,
    index: Library,
    results: Vec<SearchResult>,
    page: usize,
    dirty: bool,
    jump: Option<(u64, usize)>,
}

struct SearchResult {
    id: u64,
    row: Option<usize>,
    title: String,
    location: String,
    source: String,
    excerpt: Option<String>,
}

fn chats(state: &State) -> impl Iterator<Item = u64> + '_ {
    std::iter::once(state.chat_id).chain(
        state
            .chats
            .keys()
            .rev()
            .copied()
            .filter(|id| *id != state.chat_id),
    )
}

fn source_label(kind:&str)->String{
    let name=super::source_badge::source_name(kind);
    if kind.starts_with("branch-"){format!("{name} · branch")}else{name.into()}
}

fn source(t: &ThreadInfo) -> &str {
    t.imported_from
        .as_deref()
        .map(|id| id.split_once(':').map_or("Imported", |(kind, _)| kind))
        .unwrap_or("Spindle")
}

fn device_name(state: &State, device: &str) -> String {
    use crate::sync::placement::{LOCAL_DEVICE, Target, target_label};
    if device.is_empty() {
        LOCAL_DEVICE.into()
    } else {
        target_label(state, Some(&Target::Device(device.into())))
    }
}

fn message_time(t: &ThreadInfo, i: usize) -> Option<i64> {
    // A reply owns the turn record. The preceding prompt uses its start.
    let (&row, turn) = t.turns.range(i..=i + 1).next()?;
    let (start, end) = turn.work_interval()?;
    Some(if row == i { end } else { start })
}

impl ChatSearch {
    pub(super) fn activate(&mut self) {
        self.focus = true;
        self.dirty = true;
        self.jump = None;
    }
    pub(super) fn refresh(&mut self, state: &State) {
        self.index.retain(state);
        self.results.clear();
        self.dirty = true;
        if self
            .jump
            .is_some_and(|(id, _)| state.thread_data(id).is_none())
        {
            self.jump = None;
        }
    }
    pub(super) fn take_jump(&mut self, chat: u64) -> Option<usize> {
        if self.jump.is_some_and(|(id, _)| id == chat) {
            self.jump.take().map(|(_, row)| row)
        } else {
            None
        }
    }
    fn search(&self, state: &State, since: Option<chrono::NaiveDate>) -> Vec<SearchResult> {
        let q = Needle::new(&self.query);
        if q.text.is_empty() && self.filters.source.is_none() {
            return vec![];
        }
        let mut skip = self.page * PAGE;
        let mut rows = Vec::new();
        let mut seen = BTreeSet::new();
        for id in chats(state) {
            let Some((thread, history)) = state.thread_data(id) else {
                continue;
            };
            if (state.hidden_by_archive(thread) && self.filters.hide_archived)
                || (self.filters.project.is_some() && self.filters.project != thread.project)
                || self
                    .filters
                    .device
                    .as_deref()
                    .is_some_and(|d| state.chat_host(id).unwrap_or_default() != d)
                || self
                    .filters
                    .source
                    .as_deref()
                    .is_some_and(|v| source(thread) != v)
            {
                continue;
            }
            if thread.forked_from.is_none()
                && let Some(key) = thread.imported_from.as_deref()
                && !key.is_empty()
                && !seen.insert(key)
            {
                continue;
            }
            let title = thread.label(history);
            let mut matched = false;
            let make = |row: Option<usize>, excerpt: Option<String>, when: Option<i64>| {
                let mut location = thread
                    .project
                    .as_deref()
                    .and_then(Path::file_name)
                    .map_or_else(|| "Chats".into(), |n| n.to_string_lossy().into_owned());
                if state.hidden_by_archive(thread) {
                    location.push_str(" · Archived");
                }
                if let Some((parent, _)) = thread.forked_from {
                    location.push_str(&format!(" · Branch of #{parent}"));
                }
                if let Some(time) = when {
                    location.push_str(&format!(" · {}", crate::automation::local_time(time)));
                }
                SearchResult {
                    id,
                    row,
                    title: title.to_owned(),
                    location,
                    source: source_label(source(thread)),
                    excerpt,
                }
            };
            // A source-only search is a list of conversations, not a full-text scan.
            if q.text.is_empty() {
                if history.is_empty() && thread.title.is_empty() {
                    continue;
                }
                if let Some(date) = since
                    && !(0..history.len()).rev().any(|i| message_time(thread, i)
                        .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
                        .is_some_and(|v| v.with_timezone(&chrono::Local).date_naive() >= date))
                {
                    continue;
                }
                if skip > 0 {
                    skip -= 1;
                } else {
                    rows.push(make(None, None, None));
                    if rows.len() > PAGE { return rows; }
                }
                continue;
            }
            let Some(index) = self.index.ready.get(&id) else {
                continue;
            };
            for (i, text) in index.rows(&q) {
                let when = message_time(thread, i);
                if let Some(date) = since
                    && when
                        .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
                        .is_none_or(|v| v.with_timezone(&chrono::Local).date_naive() < date)
                {
                    continue;
                }
                matched = true;
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                rows.push(make(Some(i), Some(text), when));
                if rows.len() > PAGE {
                    return rows;
                }
            }
            if !matched
                && since.is_none()
                && (!history.is_empty() || !thread.title.is_empty())
                && (title.to_lowercase().contains(&q.text)
                    || (thread.imported_from.is_some() && source_label(source(thread)).to_lowercase().contains(&q.text))
                    || (source(thread)=="open-webui" && q.text=="openwebui")
                    || thread
                        .imported_from
                        .as_deref()
                        .is_some_and(|key| key.to_lowercase().contains(&q.text)))
            {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                rows.push(make(None, None, None));
                if rows.len() > PAGE {
                    return rows;
                }
            }
        }
        rows
    }
}

#[cfg(test)]
fn indexed(state: &State, query: &str) -> ChatSearch {
    let mut search = ChatSearch {
        query: query.into(),
        ..Default::default()
    };
    for id in chats(state) {
        let (t, h) = state.thread_data(id).unwrap();
        let mut idx = index::Index::start(t, h, None);
        idx.build(&AtomicBool::new(false)).unwrap();
        search.index.ready.insert(id, idx);
    }
    search
}

#[cfg(test)]
fn matches(state: &State, query: &str) -> Vec<SearchResult> {
    indexed(state, query).search(state, None)
}

impl Desktop {
    pub(super) fn search_chats(&mut self, ui: &mut egui::Ui) {
        let search = &mut self.chat_search;
        let state = &self.view.state;
        let width = ui.available_width().min(790.);
        let response = self.android_ime.field(
            ui,
            "chat-search",
            &mut search.query,
            Default::default(),
            |field| {
                field
                    .hint_text("Find a title, message, source or original chat ID")
                    .desired_width(width)
                    .margin(egui::Margin::symmetric(12, 8))
            },
        );
        if std::mem::take(&mut search.focus) {
            response.request_focus();
        }
        let before = search.filters.clone();
        let mut sources = BTreeSet::new();
        let mut projects = BTreeSet::new();
        let mut devices = BTreeSet::new();
        for id in chats(state) {
            if let Some((t, _)) = state.thread_data(id) {
                sources.insert(source(t));
                devices.insert(state.chat_host(id).unwrap_or_default());
                if let Some(p) = &t.project {
                    projects.insert(p);
                }
            }
        }
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            crate::widgets::InlineChoice::from_id_salt("find-project")
                .selected_text(
                    search
                        .filters
                        .project
                        .as_deref()
                        .map(crate::projects::display_path)
                        .unwrap_or_else(|| "All projects".into()),
                )
                .width(180.)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut search.filters.project, None, "All projects");
                    for path in projects {
                        ui.selectable_value(
                            &mut search.filters.project,
                            Some(path.clone()),
                            crate::projects::display_path(path),
                        );
                    }
                });
            crate::widgets::InlineChoice::from_id_salt("find-source")
                .selected_text(search.filters.source.as_deref().map(source_label).unwrap_or_else(||"All sources".into()))
                .width(144.)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut search.filters.source, None, "All sources");
                    for kind in sources {
                        ui.selectable_value(&mut search.filters.source, Some(kind.into()), source_label(kind));
                    }
                });
            if devices.len() > 1 || search.filters.device.is_some() {
                crate::widgets::InlineChoice::from_id_salt("find-device")
                    .selected_text(
                        search
                            .filters
                            .device
                            .as_deref()
                            .map(|d| device_name(state, d))
                            .unwrap_or_else(|| "Run on · Any device".into()),
                    )
                    .width(165.)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut search.filters.device,
                            None,
                            "Run on · Any device",
                        );
                        for d in devices {
                            ui.selectable_value(
                                &mut search.filters.device,
                                Some(d.into()),
                                device_name(state, d),
                            );
                        }
                    });
            }
            ui.label("Since");
            self.android_ime.field(
                ui,
                "find-since",
                &mut search.filters.since,
                Default::default(),
                |edit| {
                    edit.hint_text("YYYY-MM-DD")
                        .desired_width(104.)
                        .char_limit(10)
                },
            );
            ui.checkbox(&mut search.filters.hide_archived, "Hide archived");
            if search.filters != Filters::default() && ui.small_button("Clear filters").clicked() {
                search.filters = Filters::default();
            }
        });
        if response.changed() || search.filters != before {
            search.page = 0;
            search.dirty = true;
        }
        let since = if search.filters.since.trim().is_empty() {
            None
        } else {
            let Ok(date) =
                chrono::NaiveDate::parse_from_str(search.filters.since.trim(), "%Y-%m-%d")
            else {
                ui.weak("Enter a date as YYYY-MM-DD or clear Since.");
                return;
            };
            ui.weak("Only messages with recorded dates are included.");
            Some(date)
        };
        ui.add_space(7.);
        if search.dirty {
            if !search.query.trim().is_empty() && !search.index.update(state, ui.ctx()) {
                if search.index.failed {
                    ui.label("Could not finish indexing. Check the workspace and try again.");
                    if ui.button("Retry").clicked() {
                        search.index = Default::default();
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Indexing chats on this device…");
                    });
                }
                return;
            }
            search.results = search.search(state, since);
            if search.page > 0 && search.results.is_empty() {
                search.page = 0;
                search.results = search.search(state, since);
            }
            search.dirty = false;
        }
        ui.horizontal_wrapped(|ui| {
            if search.results.is_empty() {
                ui.weak(if search.query.trim().is_empty() {
                    if search.filters.source.is_some() {"No conversations match these filters."} else {"Search messages or choose a source to list its chats."}
                } else {
                    "No matches for these filters."
                });
            } else {
                let count = search.results.len().min(PAGE);
                ui.weak(format!(
                    "Matches {}–{}",
                    search.page * PAGE + 1,
                    search.page * PAGE + count
                ));
                if search.page > 0 && ui.small_button("Previous").clicked() {
                    search.page -= 1;
                    search.dirty = true;
                }
                if search.results.len() > PAGE && ui.small_button("Next").clicked() {
                    search.page += 1;
                    search.dirty = true;
                }
            }
            if ui.small_button("Rebuild index").clicked() {
                search.index = Default::default();
                search.dirty = true;
                search.page = 0;
            }
        });
        if search.dirty {
            ui.ctx().request_repaint();
            return;
        }
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .id_salt(("search-hits", search.page))
            .show(ui, |ui| {
                for result in search.results.iter().take(PAGE) {
                    ui.push_id((result.id, result.row), |ui| {
                        egui::Frame::new()
                            .fill(raised())
                            .corner_radius(8)
                            .inner_margin(12)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().min(755.));
                                if ui
                                    .add(
                                        egui::Button::new(Text::new(&result.title).strong())
                                            .wrap()
                                            .frame(false),
                                    )
                                    .clicked()
                                {
                                    chosen = Some((result.id, result.row));
                                }
                                let row = result
                                    .row
                                    .map(|i| format!(" · Message {}", i + 1))
                                    .unwrap_or_default();
                                let label = ui
                                    .weak(format!("{} · {}{row}", result.location, result.source));
                                if let Some((t, _)) = state.thread_data(result.id)
                                    && let Some(key) = &t.imported_from
                                {
                                    label.on_hover_text(key);
                                }
                                if let Some(excerpt) = &result.excerpt
                                    && ui
                                        .add(
                                            egui::Label::new(excerpt)
                                                .wrap()
                                                .sense(egui::Sense::click()),
                                        )
                                        .clicked()
                                {
                                    chosen = Some((result.id, result.row));
                                }
                            });
                    });
                }
            });
        if let Some((id, row)) = chosen {
            search.jump = row.map(|row| (id, row));
            if state.chat_id != id {
                self.send(format!("/open {id}"));
            }
            self.page = Page::Chat;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::Message;

    #[test]
    fn browse_import_source_without_text_or_model_match(){
        let mut state=State::default();
        state.thread.imported_from=Some("open-webui:saved".into());
        state.thread.title="A renamed chat".into();
        state.thread.model="different".into();
        state.history.push(Message::new("user","Hello"));
        let mut s = ChatSearch::default();
        s.filters.source = Some("open-webui".into());
        let rows = s.search(&state, None);
        assert_eq!(rows.len(),1);
        assert_eq!(rows[0].source,"Open WebUI");
        let mut s=indexed(&state,"");
        for q in ["Open WebUI","open-webui","openwebui"]{
            s.query=q.into();
            assert_eq!(s.search(&state,None).len(),1);
        }
    }

    #[test]
    fn search_scopes_imports_dates_branches_and_deletions() {
        let mut s = State::default();
        s.history.push(Message::new("user", "Find the 雪 garden"));
        let mut chat = crate::state::Conversation::default();
        chat.thread.project = Some("orchard".into());
        chat.thread.imported_from = Some("hermes:abc42".into());
        chat.history.push(Message::new("user", "Other"));
        chat.history
            .push(Message::new("assistant", "Find the 雪 GARDEN"));
        chat.thread.turns.entry(1).or_default().reply_at = Some(1_800_000_000);
        s.chats.insert(8, chat.clone());
        s.chats.insert(9, chat);
        let mut search = indexed(&s, "雪 garden");
        assert_eq!(search.search(&s, None).len(), 2);
        search.filters.source = Some("hermes".into());
        search.filters.project = Some("orchard".into());
        let found = search.search(&s, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].row, Some(1));
        assert!(
            search
                .search(&s, chrono::NaiveDate::from_ymd_opt(2040, 1, 1))
                .is_empty()
        );
        assert_eq!(
            search
                .search(&s, chrono::NaiveDate::from_ymd_opt(2020, 1, 1))
                .len(),
            1
        );
        s.chats.get_mut(&8).unwrap().thread.forked_from = Some((9, 1));
        assert!(
            search
                .search(&s, None)
                .iter()
                .any(|r| r.location.contains("Branch of #9"))
        );
        search.query = "abc42".into();
        assert_eq!(search.search(&s, None).len(), 2);
        search.jump = Some((8, 1));
        assert_eq!(search.take_jump(9), None);
        assert_eq!(search.take_jump(8), Some(1));
        s.chats.clear();
        search.refresh(&s);
        assert_eq!(search.index.ready.len(), 1);
        assert!(search.search(&s, None).is_empty());
    }

    #[test]
    fn page_boundary_edits_invalidate_old_hits() {
        let mut s = State::default();
        for _ in 0..130 {
            s.history.push(Message::new("user", "one match"));
        }
        let mut search = indexed(&s, "match");
        assert_eq!(search.search(&s, None).len(), PAGE + 1);
        search.page = 2;
        assert_eq!(search.search(&s, None).len(), 30);
        s.history.push(Message::new("assistant", "another match"));
        s.thread.tool_results.insert(64);
        let mut refreshed =
            index::Index::start(&s.thread, &s.history, search.index.ready.get(&s.chat_id));
        refreshed.build(&AtomicBool::new(false)).unwrap();
        let hits = refreshed.rows(&Needle::new("match")).collect::<Vec<_>>();
        assert_eq!(hits[0].0, 130);
        assert_eq!(hits.len(), 130);
        assert!(hits.iter().all(|(i, _)| *i != 64));
    }

    fn synthetic_thread(rows: usize) -> State {
        let mut s = State::default();
        for i in 0..rows {
            let text = format!(
                "Conversation message {i}. Discuss the architecture, rollout and tests for a spindle project. {}",
                if i % 1600 == 0 {
                    "Lighthouse session"
                } else {
                    ""
                }
            );
            s.history.push(Message::new(
                if i % 2 == 0 { "user" } else { "assistant" },
                text,
            ));
        }
        s
    }

    #[cfg(windows)]
    #[test]
    fn indexing_and_search_leave_cold_pages_unloaded() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let (store, _) = crate::state::Store::open_directory(root.path())?;
        store.save(&synthetic_thread(512))?;
        drop(store);
        let (_store, s) = crate::state::Store::open_directory(root.path())?;
        let first = &s.history[0];
        let before = first.pages_read();
        let search = indexed(&s, "lighthouse session");
        let built = first.pages_read();
        assert_eq!(built, before + 7, "read each of seven cold pages once");
        assert_eq!(search.search(&s, None)[0].row, Some(0));
        let after = first.pages_read();
        assert!(after > built);
        assert!(first.content.contains("Lighthouse"));
        assert_eq!(
            first.pages_read(),
            after + 1,
            "a transcript read still faults the first page in"
        );
        Ok(())
    }

    #[test]
    #[ignore = "Run explicitly to measure 100,000 indexed messages"]
    fn search_hundred_thousand() {
        benchmark_search(&synthetic_thread(100_000), "memory");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Run explicitly to measure the encrypted page store"]
    fn search_hundred_thousand_paged() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let (store, _) = crate::state::Store::open_directory(root.path())?;
        store.save(&synthetic_thread(100_000))?;
        drop(store);
        let (_store, s) = crate::state::Store::open_directory(root.path())?;
        benchmark_search(&s, "reopened pages");
        Ok(())
    }

    fn benchmark_search(s: &State, storage: &str) {
        let start = std::time::Instant::now();
        let search = indexed(s, "lighthouse session");
        let build = start.elapsed();
        let mut samples = Vec::new();
        for _ in 0..31 {
            let start = std::time::Instant::now();
            let hits = search.search(s, None);
            samples.push(start.elapsed());
            assert_eq!(hits.len(), PAGE + 1);
            assert_eq!(hits[0].row, Some(99_200));
        }
        samples.sort_unstable();
        println!(
            "100,000 messages in one thread ({storage}). Index build {build:?}. Warm first page median {:?}, p95 {:?}",
            samples[15], samples[29]
        );
        assert!(samples[29] < std::time::Duration::from_millis(100));
    }
    #[test]
    fn search_includes_archived_chat_text_and_skips_tool_results() {
        let mut state = crate::state::State::default();
        state.thread.title = "Release work".into();
        state.thread.archived = true;
        state.history.push(crate::ollama::Message::new(
            "user",
            "Remember the garden checklist",
        ));
        state
            .history
            .push(crate::ollama::Message::new("user", "hidden-tool-output"));
        state.thread.tool_results.insert(1);
        assert_eq!(matches(&state, "RELEASE")[0].id, state.chat_id);
        let results = matches(&state, "garden checklist");
        assert_eq!(results[0].location, "Chats · Archived");
        assert!(
            results[0]
                .excerpt
                .as_ref()
                .unwrap()
                .contains("garden checklist")
        );
        assert!(matches(&state, "hidden-tool-output").is_empty());
    }
}
