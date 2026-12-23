//! Shared history is a reading aid. Never splice records into the hash chain,
//! change row numbers used by tools, or replay anything from a different run.
use super::{Color, Text, egui, message_row, muted, reader, surface};
use crate::state::State;
use crate::sync::adapter::BranchInfo;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Current,
    Unverified,
    Missing,
    Separate,
    Conflict,
}

fn branches(state: &State) -> &[BranchInfo] {
    state
        .space
        .as_ref()
        .and_then(|s| s.branches.get(&state.chat_id))
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn separate(state: &State, b: &BranchInfo) -> bool {
    let from = b.merge_from();
    if from >= b.messages.len() || b.is_prompt_version(&state.history, &state.thread) {
        return false;
    }
    // Two answers to the same question are alternatives, not missing history.
    b.messages[from].is_user()
        || (from == b.fork
            && from > 0
            && state.history.get(from - 1).is_some_and(|m| m.is_user())
            && !state.thread.tool_results.contains(&(from - 1))
            && state.history.get(from).is_none_or(|m| m.is_user()))
}

impl Mark {
    pub(super) fn for_chat(state: &State, now: i64) -> Option<Self> {
        let sync = state.space.as_ref()?;
        let chat = state.chat_id;
        let gid = sync.chats.get(&chat)?;
        if !sync.project_conversations(state.thread.project.as_deref()) {
            return None;
        }
        if sync.history_gap(chat) {
            return Some(Self::Missing);
        }
        let mut queued = false;
        for task in state
            .queue
            .iter()
            .filter(|t| t.origin.unwrap_or(chat) == chat)
        {
            queued = true;
            if crate::engine::preflight::held(task) {
                return Some(Self::Conflict);
            }
        }
        if branches(state).iter().any(|b| separate(state, b)) {
            return Some(Self::Separate);
        }
        let status = &sync.status;
        // Background rounds are two minutes apart. Allow a little scheduling slack.
        let fresh = status
            .last_ok
            .is_some_and(|t| (0..=150).contains(&now.saturating_sub(t)));
        let uncertain = !fresh
            || !status.all_checked
            || sync.paused
            || sync.links.is_empty()
            || sync.wanted.is_some()
            || status.syncing
            || status.error.is_some()
            || !status.waiting.is_empty()
            || sync.seen.contains_key(&format!("chat:held:{gid}"))
            || queued
            || !state.thread.questions.is_empty()
            || state.browser_reads.contains_key(&chat)
            || state.requests.iter().any(|r| r.chat == chat)
            || sync.remote.waiting_in(chat);
        Some(if uncertain {
            Self::Unverified
        } else {
            Self::Current
        })
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Current => "Shared history was up to date at the last check.",
            Self::Unverified => "Shared history is unconfirmed. Newer messages may be missing.",
            Self::Missing => "Some shared messages haven't arrived yet. This chat may have gaps.",
            Self::Separate => {
                "Some messages are outside the model’s history. Review them in Branches or use Merge to include them."
            }
            Self::Conflict => "A message is waiting for your decision about shared history.",
        }
    }

    // Draw inside the existing touch target. Shape carries meaning independently of color.
    pub(super) fn paint(self, ui: &egui::Ui, rect: egui::Rect) {
        let p = ui.painter();
        let c = rect.right_bottom() - egui::vec2(6., 6.);
        let point = |x, y| c + egui::vec2(x, y);
        let dark = Color::from_rgb(24, 29, 35);
        match self {
            Self::Current => {
                p.circle_filled(c, 5.5, Color::from_rgb(158, 231, 190));
                p.line_segment([point(-3., 0.), point(-0.8, 2.)], (1.5, dark));
                p.line_segment([point(-0.8, 2.), point(3., -2.)], (1.5, dark));
            }
            Self::Unverified => {
                p.circle_filled(c, 4.5, surface());
                p.circle_stroke(c, 3., (1.5, muted()));
            }
            _ => {
                p.circle_filled(c, 6., Color::from_rgb(255, 193, 82));
                p.line_segment([point(0., -3.8), point(0., 0.8)], (1.8, dark));
                p.circle_filled(point(0., 3.), 1., dark);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Timeline(BTreeMap<usize, Vec<Exchange>>);

struct Exchange {
    branch: usize,
    prompt: Option<usize>,
    answer: usize,
    at: i64,
    height: Option<f32>,
}

impl Timeline {
    pub(super) fn changed(before: &State, after: &State) -> bool {
        let old = branches(before);
        let new = branches(after);
        if old.is_empty() && new.is_empty() {
            return false;
        }
        let key = |b: &BranchInfo| {
            (
                b.fork,
                b.merge_from(),
                b.messages.len(),
                b.recorded_at_ms.last().copied(),
            )
        };
        !before.history.shares_storage(&after.history)
            || !before.thread.turns.shares_storage(&after.thread.turns)
            || !before
                .thread
                .tool_results
                .shares_storage(&after.thread.tool_results)
            || old.len() != new.len()
            || old.iter().zip(new).any(|(a, b)| {
                a.id != b.id || key(a) != key(b) || separate(before, a) != separate(after, b)
            })
    }

    pub(super) fn build(state: &State) -> Self {
        let mut rows = Self::default();
        for (branch, b) in branches(state).iter().enumerate() {
            if !separate(state, b) {
                continue;
            }
            let from = b.merge_from();
            let mut main = state
                .thread
                .turns
                .range(b.fork.saturating_add(1)..)
                .filter_map(|(&row, turn)| {
                    let prompt = row - 1;
                    if state.thread.tool_results.contains(&prompt)
                        || !state.history.get(prompt)?.is_user()
                    {
                        return None;
                    }
                    Some((prompt, turn.request_at.or(turn.reply_at)?))
                })
                .peekable();
            let mut prompt = None;
            let mut start = None;
            let mut attached = !b.messages[from].is_user();
            for (row, msg) in b.messages.iter().enumerate().skip(from) {
                let info = b.info.get(&row).unwrap_or(&serde_json::Value::Null);
                if msg.is_user() {
                    if info["tool_result"] != true {
                        prompt = Some(row);
                        start = None;
                        attached = false;
                    }
                    continue;
                }
                if msg.role != "assistant" || (!attached && prompt.is_none()) {
                    continue;
                }
                start = start
                    .or_else(|| info["request_at"].as_i64())
                    .or_else(|| info["reply_at"].as_i64());
                if !info["call"].is_null() || !info["tool"].is_null() || info["subagent"] == true {
                    continue;
                }
                // Keep a prompt and its final answer together, even if tool calls
                // straddled a newer local request. Never sort by packet arrival.
                if let Some(at) = start
                    && !msg.content.trim().is_empty()
                {
                    let slot = if attached {
                        b.fork
                    } else {
                        while main.next_if(|&(_, time)| time <= at).is_some() {}
                        main.peek().map_or(state.history.len(), |&(i, _)| i)
                    };
                    rows.0.entry(slot).or_default().push(Exchange {
                        branch,
                        prompt,
                        answer: row,
                        at,
                        height: None,
                    });
                }
                attached = false;
                prompt = None;
            }
        }
        for entries in rows.0.values_mut() {
            entries.sort_by_key(|e| {
                (
                    e.prompt.is_some(),
                    e.at,
                    &branches(state)[e.branch].id,
                    e.answer,
                )
            });
        }
        rows
    }

    pub(super) fn resize(&mut self) {
        for e in self.0.values_mut().flatten() {
            e.height = None;
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, state: &State, slot: usize) {
        let Some(entries) = self.0.get_mut(&slot) else {
            return;
        };
        for e in entries {
            // A single slot can contain a whole offline session, including
            // exchanges after the final indexed row. Skip offscreen Markdown.
            if super::TranscriptRows::skip(ui, e.height.unwrap_or(160.)) {
                continue;
            }
            let top = ui.cursor().top();
            let b = &branches(state)[e.branch];
            ui.push_id(("synced-exchange", &b.id, e.answer), |ui| {
                ui.add_space(10.);
                let time = crate::automation::local_time(e.at);
                ui.label(
                    Text::new(format!("Separate branch · {} · {time}", b.device_name))
                        .small()
                        .color(muted()),
                )
                .on_hover_text(Mark::Separate.description());
                if let Some(prompt) = e.prompt {
                    let question = &b.messages[prompt];
                    message_row(ui, true, |ui| {
                        ui.small("You");
                        ui.add(egui::Label::new(&question.content).wrap());
                        if !question.images.is_empty() {
                            ui.small("Images available in Branches");
                        }
                    });
                }
                message_row(ui, false, |ui| {
                    let _ = reader::markdown(ui, &b.messages[e.answer].content, false);
                });
                ui.add_space(6.);
            });
            e.height = Some(ui.cursor().top() - top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::Message;
    use crate::sync::{
        adapter::{Link, Place, SyncState},
        space::Space,
    };
    use serde_json::json;

    fn shared() -> State {
        let mut state = State::default();
        let mut s = SyncState::new(Space::create("Desktop", None).unwrap().id);
        s.chats.insert(state.chat_id, "chat".into());
        s.links.push(Link {
            place: Place::Folder {
                path: "sync".into(),
            },
            progress: Default::default(),
        });
        s.status.all_checked = true;
        s.status.last_ok = Some(100);
        state.space = Some(s);
        state
            .history
            .extend([Message::new("user", "Q"), Message::new("assistant", "A")]);
        state.thread.turns.entry(1).or_default().request_at = Some(200);
        state
    }

    #[test]
    fn the_badge_is_part_of_send_at_phone_and_desktop_widths() {
        use crate::desktop::{chat_layout, transcript_tests::fixture};
        let tmp = tempfile::tempdir().unwrap();
        for width in [320., 390., 1024.] {
            let (ctx, mut app) = fixture(tmp.path(), 0);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            app.tx = tx;
            app.view.state = shared();
            let chat = app.view.state.chat_id;
            app.view
                .state
                .space
                .as_mut()
                .unwrap()
                .seen
                .insert("chat-gap:chat".into(), String::new());
            app.draft = "Keep going".into();
            let mut frame = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 520.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.composer(ctx, chat_layout::Layout::new(ctx, false).column),
                )
            };
            frame(vec![]);
            let output = frame(vec![]);
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Circle(c)
                        if c.fill == Color::from_rgb(255, 193, 82)
                            && shape.clip_rect.contains(c.center) =>
                    {
                        Some(c.center)
                    }
                    _ => None,
                })
                .expect("gap indicator on Send");
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            assert_eq!(
                rx.try_recv().unwrap(),
                format!("/ui-submit 1 {chat} Keep going")
            );
            assert!(rx.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn offline_devices_sync_in_reverse_order_then_merge_once() -> anyhow::Result<()> {
        use crate::sync::{
            adapter::{merge_branch, round},
            space::tests::joined,
            transport::{Hub, Transport},
        };
        let hub = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = shared();
        a.space = Some(SyncState::new(desktop.id.clone()));
        a.thread.title = "Shared".into();
        let mut b = State::default();
        b.space = Some(SyncState::new(phone.id.clone()));
        round(&mut a, &mut desktop, &hub, false).await?;
        round(&mut b, &mut phone, &hub, false).await?;
        b.switch_chat(Some(*b.chats.keys().next().unwrap()))?;
        b.history.extend([
            Message::new("user", "Earlier"),
            Message::new("assistant", "Delayed"),
        ]);
        b.thread.turns.entry(3).or_default().request_at = Some(300);
        a.history.extend([
            Message::new("user", "Newer"),
            Message::new("assistant", "Current"),
        ]);
        a.thread.turns.entry(3).or_default().request_at = Some(400);
        round(&mut a, &mut desktop, &hub, false).await?;
        round(&mut b, &mut phone, &hub, false).await?;
        round(&mut a, &mut desktop, &hub, false).await?;
        let rows = Timeline::build(&a);
        assert_eq!(rows.0[&2].len(), 1);
        assert_eq!(rows.0[&2][0].at, 300);
        assert_eq!(a.history[2].content, "Newer");
        let id = branches(&a)[0].id.clone();
        let chat = a.chat_id;
        assert_eq!(merge_branch(&mut a, chat, &id)?, Some(2));
        round(&mut a, &mut desktop, &hub, false).await?;
        assert!(Timeline::build(&a).0.is_empty());
        assert_eq!(
            a.history.iter().filter(|m| m.content == "Delayed").count(),
            1
        );
        Ok(())
    }

    #[test]
    fn send_mark_requires_recent_complete_contact_and_is_specific_to_the_chat() {
        let mut state = shared();
        assert_eq!(Mark::for_chat(&State::default(), 100), None);
        assert_eq!(Mark::for_chat(&state, 100), Some(Mark::Current));
        assert_eq!(Mark::for_chat(&state, 251), Some(Mark::Unverified));
        state.space.as_mut().unwrap().paused = true;
        assert_eq!(Mark::for_chat(&state, 100), Some(Mark::Unverified));
        let sync = state.space.as_mut().unwrap();
        sync.paused = false;
        sync.seen.insert("chat-gap:other".into(), String::new());
        assert_eq!(Mark::for_chat(&state, 100), Some(Mark::Current));
        state
            .space
            .as_mut()
            .unwrap()
            .seen
            .insert("chat-gap:chat".into(), String::new());
        assert_eq!(Mark::for_chat(&state, 100), Some(Mark::Missing));
        let sync = state.space.as_mut().unwrap();
        sync.seen.clear();
        sync.status.all_checked = false;
        assert_eq!(Mark::for_chat(&state, 100), Some(Mark::Unverified));
        state.space.as_mut().unwrap().switches.conversations = false;
        assert_eq!(Mark::for_chat(&state, 100), None);
    }

    #[test]
    fn the_shared_question_wins_over_clock_skew_and_alternate_answers_stay_separate() {
        let mut state = shared();
        let alt = BranchInfo {
            fork: 1,
            id: "a".into(),
            messages: vec![state.history[0].clone(), Message::new("assistant", "Late")],
            info: [(1, json!({"request_at":500}))].into(),
            ..Default::default()
        };
        state
            .space
            .as_mut()
            .unwrap()
            .branches
            .insert(state.chat_id, vec![alt]);
        assert!(Timeline::build(&state).0.is_empty());
        state.history[1] = Message::new("user", "Next question");
        state.history.push(Message::new("assistant", "Next answer"));
        state.thread.turns.entry(2).or_default().request_at = Some(300);
        let rows = Timeline::build(&state);
        assert_eq!(rows.0[&1].len(), 1);
        assert_eq!(rows.0[&1][0].prompt, None);
        assert_eq!(Mark::for_chat(&state, 101), Some(Mark::Separate));
    }

    #[test]
    fn tool_results_edits_and_merged_rows_do_not_become_new_questions() {
        let mut state = shared();
        let alt = BranchInfo {
            id: "b".into(),
            messages: vec![
                Message::new("user", "Previous"),
                Message::new("assistant", "Calling a tool"),
                Message::new("user", "Result"),
                Message::new("assistant", "Answer"),
                Message::new("user", "Later"),
                Message::new("assistant", "Last"),
            ],
            info: [
                (1, json!({"request_at":100, "call":"read"})),
                (2, json!({"tool_result":true})),
                (3, json!({"request_at":250})),
                (5, json!({"reply_at":310})),
            ]
            .into(),
            ..Default::default()
        };
        let chat = state.chat_id;
        state
            .space
            .as_mut()
            .unwrap()
            .branches
            .insert(chat, vec![alt]);
        let rows = Timeline::build(&state);
        assert_eq!(rows.0[&0].len(), 1);
        assert_eq!(rows.0[&0][0].prompt, Some(0));
        assert_eq!(rows.0[&0][0].answer, 3);
        assert_eq!(rows.0[&2][0].prompt, Some(4));
        state.thread.edited_messages.insert(0);
        assert!(Timeline::build(&state).0.is_empty());
        state
            .space
            .as_mut()
            .unwrap()
            .branches
            .get_mut(&chat)
            .unwrap()[0]
            .new_from = 4;
        let rows = Timeline::build(&state);
        assert_eq!(rows.0.len(), 1);
        assert_eq!(rows.0[&2][0].answer, 5);
    }
}
