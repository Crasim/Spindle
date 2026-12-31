//! Merge chat headers and note metadata. Only visible rows need labels or previews.
use super::*;
use crate::{state::State, threads::Action};
use notebook::NoteItem;
use std::collections::{BTreeMap, BTreeSet};
use std::time::UNIX_EPOCH;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Chat(u64),
    Note(usize),
}

#[derive(Clone, Copy, Debug)]
struct Row {
    source: Source,
    time: i64,
    pinned: bool,
    unread: bool,
}

fn rows(state: &State, notes: &[NoteItem], tab: Tab) -> Vec<Row> {
    let include = |pinned, unread| match tab {
        Tab::Pinned => pinned,
        Tab::Unread => unread,
        _ => true,
    };
    let mut result = Vec::new();
    let families = state.prompt_families();
    let mut groups = BTreeMap::<u64, Row>::new();
    for id in std::iter::once(state.chat_id).chain(state.chats.keys().copied()) {
        let Some((thread, history)) = state.thread_data(id) else {
            continue;
        };
        let unread = state.unread.contains(&id);
        if state.hidden_by_archive(thread) || !include(thread.pinned, unread) {
            continue;
        }
        if !thread.started
            && history.is_empty()
            && thread.title.is_empty()
            && !thread.pinned
            && !unread
            && thread.turns.is_empty()
            && thread.project.is_none()
            && (id != state.chat_id || state.goal.is_empty())
        {
            continue;
        }
        // work_interval reads the page index without loading the conversation.
        let time = thread
            .turns
            .iter()
            .rev()
            .find_map(|(_, turn)| turn.work_interval().map(|(_, end)| end))
            .unwrap_or(0);
        let row = Row {
            source: Source::Chat(id),
            time,
            pinned: thread.pinned,
            unread,
        };
        if let Some(&family) = families.get(&id) {
            let shown = groups.entry(family).or_insert(row);
            let time = shown.time.max(row.time);
            if (row.unread, row.time, row.source) > (shown.unread, shown.time, shown.source) {
                *shown = row;
            }
            shown.time = time;
        } else {
            result.push(row);
        }
    }
    result.extend(groups.into_values());
    for (i, note) in notes.iter().enumerate() {
        if include(note.pinned, note.unread) {
            let time = note
                .stamp
                .0
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            result.push(Row {
                source: Source::Note(i),
                time,
                pinned: note.pinned,
                unread: note.unread,
            });
        }
    }
    result.sort_unstable_by_key(|row| std::cmp::Reverse((row.time, row.source)));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::transcript_tests::fixture;

    #[test]
    fn mixed_collections_rank_activity_and_skip_archived_and_empty_chats() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut app) = fixture(dir.path(), 0);
        let state = &mut app.view.state;
        state.chat_id = 1;
        for (id, time, pinned, archived, project) in [
            (10, 500, true, false, true),
            (20, 300, false, false, false),
            (30, 600, true, true, true),
            (40, 200, false, false, true),
        ] {
            let mut chat = crate::state::Conversation::default();
            chat.thread.title = format!("Chat {id}");
            chat.thread.pinned = pinned;
            chat.thread.archived = archived;
            if project {
                chat.thread.project = Some("Plans".into());
            }
            chat.thread.turns.entry(1).or_default().reply_at = Some(time);
            state.chats.insert(id, chat);
        }
        state.unread.extend([20, 30, 40]);
        for id in [20, 40] {
            state.chats.get_mut(&id).unwrap().thread.prompt_family = Some("v".into());
        }
        let notes = vec![NoteItem {
            library: crate::notebook::Library::Spindle,
            root: std::sync::Arc::new(dir.path().into()),
            path: "Ideas.md".into(),
            stamp: (UNIX_EPOCH + Duration::from_secs(400), 10),
            pinned: true,
            unread: true,
        }];
        let sources = |tab| {
            rows(state, &notes, tab)
                .into_iter()
                .map(|r| r.source)
                .collect::<Vec<_>>()
        };
        use Source::*;
        assert_eq!(sources(Tab::Recent), [Chat(10), Note(0), Chat(20)]);
        assert_eq!(sources(Tab::Pinned), [Chat(10), Note(0)]);
        assert_eq!(sources(Tab::Unread), [Note(0), Chat(20)]);
        state.archived_projects.insert("Plans".into());
        for tab in [Tab::Recent, Tab::Pinned, Tab::Unread] {
            assert!(!rows(state, &notes, tab).iter().any(|r| matches!(r.source, Chat(10 | 30 | 40))));
        }
        app.notebook.activity.items = notes;
        assert_eq!(app.unread_count(), 2);
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Collections {
    list: Option<(Tab, Vec<Row>)>,
    unread: Option<usize>,
    revision: u64,
}

impl Desktop {
    pub(super) fn unread_count(&mut self) -> usize {
        let state = &self.view.state;
        *self.collections.unread.get_or_insert_with(|| {
            let families = state.prompt_families();
            let chats = state
                .unread
                .iter()
                .filter(|&&id| state.thread_data(id).is_some_and(|(t, _)| !state.hidden_by_archive(t)))
                .map(|id| families.get(id).unwrap_or(id))
                .collect::<BTreeSet<_>>();
            chats.len()
                + self
                    .notebook
                    .activity
                    .items
                    .iter()
                    .filter(|item| item.unread)
                    .count()
        })
    }

    pub(super) fn refresh_collections(&mut self, ctx: &egui::Context) {
        self.notebook.activity.update(ctx);
        let revision = self.notebook.activity.revision;
        if self.collections.revision != revision {
            self.collections = Collections {
                revision,
                ..Default::default()
            };
        }
    }

    pub(super) fn collection_sidebar(&mut self, ui: &mut egui::Ui, tab: Tab) {
        let state = &self.view.state;
        let activity = &self.notebook.activity;
        if !activity.error.is_empty() {
            ui.weak(&activity.error);
        }
        if !activity.warning.is_empty() {
            ui.weak(&activity.warning);
        }
        if !matches!(&self.collections.list,Some((previous,_)) if *previous==tab) {
            self.collections.list = Some((tab, rows(state, &activity.items, tab)));
        }
        let (_, rows) = self.collections.list.as_ref().unwrap();
        if rows.is_empty() {
            if activity.loading() {
                ui.spinner();
            } else {
                ui.weak(match tab {
                    Tab::Pinned => "Pin a chat or note to keep it here.",
                    Tab::Unread => "No unread chats or notes.",
                    _ => "No chats or notes yet.",
                });
            }
            return;
        }
        let height = if mobile_navigation(ui.ctx()) {
            40.
        } else {
            32.
        };
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .id_salt(("collection", tab))
            .auto_shrink([false, false])
            .show_rows(ui, height, rows.len(), |ui, range| {
                for &row in &rows[range] {
                    let (icon, title, hint, selected) = match row.source {
                        Source::Chat(id) => {
                            let Some((thread, history)) = state.thread_data(id) else {
                                continue;
                            };
                            let title = thread.label(history);
                            let hint = match &thread.project {
                                Some(project) => {
                                    format!("{} · {title}", crate::projects::display_path(project))
                                }
                                None => format!("Chat · {title}"),
                            };
                            (
                                if thread.project.is_some() {
                                    Icon::Folder
                                } else {
                                    Icon::Chat
                                },
                                title.to_owned(),
                                hint,
                                self.page == Page::Chat && state.chat_id == id,
                            )
                        }
                        Source::Note(i) => {
                            let Some(note) = activity.items.get(i) else {
                                continue;
                            };
                            let title = note
                                .path
                                .file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            let hint =
                                format!("{} · {}", note.library.label(), note.path.display());
                            (
                                Icon::Memory,
                                title,
                                hint,
                                self.page == Page::Notes
                                    && self.notebook.link().is_some_and(|l| {
                                        l.library == note.library && l.path == note.path
                                    }),
                            )
                        }
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.;
                        let side = if height > 32. { 38. } else { 26. };
                        let size = egui::vec2(side, height);
                        let read = if row.unread {
                            "Mark as read"
                        } else {
                            "Mark as unread"
                        };
                        let status = match row.source {
                            Source::Chat(id) => {
                                let waiting = state.requests.iter().any(|p| p.chat==id && !p.approved);
                                thread_view::row_status(&self.view, id, self.view.working_in(id), waiting, row.unread)
                            }
                            Source::Note(_) => row.unread.then_some(thread_view::RowStatus::Unread),
                        };
                        let icon_button = if let Some(status) = status {
                            let r = ui.add_sized(size, egui::Button::new("").frame(false));
                            let detail = status.paint(ui, r.rect);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, read));
                            r.on_hover_text(format!("{detail} · {read}"))
                        } else {
                            small_control_sized(ui, icon, read, false, size)
                        };
                        if icon_button.clicked() {
                            clicked = Some((row, Some(Action::Unread(!row.unread))));
                        }
                        let badge=match row.source{
                            Source::Chat(id)=>super::super::source_badge::Badge::for_chat(state,id),
                            _=>None
                        };
                        let remote = match row.source {
                            Source::Chat(id) => super::super::remote_work::chat_width(ui, &self.view, id),
                            Source::Note(_) => 0.,
                        };
                        let width = (ui.available_width() - side - 1. - remote - badge.map_or(0.,|b|b.width()+1.)).max(1.);
                        let label = Text::new(title).size(14.);
                        let label = if row.unread {
                            label.strong().color(accent())
                        } else {
                            label
                        };
                        let response = thread_view::thread_button(
                            ui,
                            label,
                            egui::vec2(width, height),
                            selected,
                        )
                        .on_hover_text(hint);
                        if response.clicked() {
                            clicked = Some((row, None));
                        }
                        if let Some(badge)=badge {badge.show(ui);}
                        if let Source::Chat(id) = row.source {
                            super::super::remote_work::indicator(ui, &self.view, crate::sync::placement::Scope::Chat(id));
                        }
                        let pin = if row.pinned { "Unpin" } else { "Pin" };
                        if small_control_sized(ui, Icon::Pin, pin, row.pinned, size).clicked() {
                            clicked = Some((row, Some(Action::Pin(!row.pinned))));
                        }
                        response.context_menu(|ui| {
                            if ui.button(read).clicked() {
                                clicked = Some((row, Some(Action::Unread(!row.unread))));
                                ui.close_menu();
                            }
                            if ui.button(pin).clicked() {
                                clicked = Some((row, Some(Action::Pin(!row.pinned))));
                                ui.close_menu();
                            }
                        });
                    });
                }
            });
        if let Some((row, action)) = clicked {
            match (row.source, action) {
                (Source::Chat(id), Some(action)) => thread_view::action(&self.tx, id, action),
                (Source::Chat(id), None) => self.open_conversation(id),
                (Source::Note(i), action) => {
                    let item = activity.items[i].clone();
                    match action {
                        Some(Action::Pin(value)) => {
                            self.notebook
                                .activity
                                .pin(item.library, &item.root, &item.path, value)
                        }
                        Some(Action::Unread(value)) => self.notebook.activity.set_unread(
                            item.library,
                            &item.root,
                            &item.path,
                            item.stamp,
                            value,
                        ),
                        None => {
                            self.notebook.open_item(ui.ctx(), &item);
                            self.navigate_to(Page::Notes);
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
}
