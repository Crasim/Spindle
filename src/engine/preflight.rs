//! A slow peer should delay only a prompt that asked for a fresh transcript.
use crate::state::{State, Task};
use crate::sync::adapter::Want;
use std::collections::{BTreeMap, BTreeSet};
use tokio::time::{Duration, Instant};

pub(crate) const HOLD: &str = "Check shared history. ";
const QUICK_WAIT: Duration = Duration::from_millis(750);
const CONFIRM_WAIT: Duration = Duration::from_secs(3);

pub(crate) fn held(task: &Task) -> bool {
    task.hold_reason
        .as_deref()
        .is_some_and(|r| r.starts_with(HOLD))
}

/// A confirmed conflict always needs review, regardless of the timeout preference.
pub(crate) fn hold(state: &mut State, chat: u64, reason: &str) {
    review(state, chat, reason, true);
}

pub(super) fn check_result(state: &mut State, eligible: &[u64]) {
    let unverified = state.space.as_ref().is_some_and(|s| {
        s.status.error.is_some()
            || s.status.syncing
            || (!s.status.waiting.is_empty() && s.status.waiting.len() >= s.links.len())
    });
    for &chat in eligible {
        if state.space.as_ref().is_some_and(|s| s.history_gap(chat)) {
            review(state, chat, "Some shared messages haven't arrived yet.", false);
        } else if unverified && !state.space.as_ref().is_some_and(|s|
            s.confirmed_contact(state,chat,crate::automation::now()).is_some()) {
            review(
                state,
                chat,
                "The latest history could not be confirmed.",
                false,
            );
        }
    }
}

fn review(state: &mut State, chat: u64, reason: &str, conflict: bool) -> bool {
    if !crate::sync::adapter::unsent_prompt(state, chat) {
        return false;
    }
    let Some(s) = state
        .space
        .as_ref()
        .filter(|s| s.chats.contains_key(&chat) && !s.paused && s.switches.before_send)
    else {
        return false;
    };
    if !state
        .thread_data(chat)
        .is_some_and(|(t, h)| !h.is_empty() && s.project_conversations(t.project.as_deref()))
    {
        return false;
    }
    if !conflict && !s.switches.confirm_unverified_history {
        if let Some(sync) = state.space.as_mut() {
            sync.log(format!("{reason} Using local history for chat #{chat}."));
        }
        return false;
    }
    let last = s
        .status
        .last_ok
        .map(crate::automation::local_time)
        .unwrap_or_else(|| "never".into());
    if let Some(q) = state
        .queue
        .iter_mut()
        .find(|q| q.origin.unwrap_or(state.chat_id) == chat)
    {
        q.hold_reason = Some(format!("{HOLD}{reason} Last successful sync · {last}."));
        return true;
    }
    false
}

pub(super) fn choose(state: &mut State, args: &str) -> anyhow::Result<String> {
    use anyhow::{Context, ensure};
    let (id, action) = args.split_once(' ').context("Choose retry or local")?;
    let id = id.parse::<u64>()?;
    let q = state
        .queue
        .iter_mut()
        .find(|q| q.id == id && held(q) && q.origin.unwrap_or(state.chat_id) == state.chat_id)
        .context("This message is no longer waiting for sync in this chat.")?;
    ensure!(
        action == "retry" || action == "local",
        "Choose retry or local"
    );
    if action == "retry" {
        let sync = state
            .space
            .as_mut()
            .filter(|s| {
                !s.paused
                    && !s.links.is_empty()
                    && s.switches.before_send
                    && s.project_conversations(state.thread.project.as_deref())
            })
            .context("Enable sync for this chat before retrying.")?;
        sync.wanted = Some(Want::Send);
    }
    q.hold_reason = None;
    Ok(if action == "retry" {
        "Checking for newer history"
    } else {
        "Using local history for this message"
    }
    .into())
}

#[derive(Default)]
pub(super) struct Pending {
    // Task ID, originating chat, and a single deadline shared by all transports.
    waiting: BTreeMap<u64, (u64, Instant)>,
    in_flight: BTreeSet<u64>,
    checked: BTreeSet<u64>,
}

impl Pending {
    pub fn track(&mut self, state: &mut State) -> Option<String> {
        let Some(sync) = state
            .space
            .as_ref()
            .filter(|s| !s.paused && s.switches.before_send && !s.links.is_empty())
        else {
            self.waiting.clear();
            self.checked.clear();
            self.in_flight.clear();
            return None;
        };
        self.checked
            .retain(|id| state.queue.iter().any(|t| t.id == *id && !held(t)));
        self.waiting.retain(|id, _| self.checked.contains(id));
        if sync.wanted == Some(Want::Send) {
            let wait = if sync.switches.confirm_unverified_history {
                CONFIRM_WAIT
            } else {
                QUICK_WAIT
            };
            for task in &state.queue {
                let chat = task.origin.unwrap_or(state.chat_id);
                if !self.checked.contains(&task.id)
                    && crate::sync::adapter::unsent_prompt(state, chat)
                    && state
                        .thread_data(chat)
                        .is_some_and(|(t, _)| sync.project_conversations(t.project.as_deref()))
                    && self.checked.insert(task.id)
                {
                    self.waiting
                        .entry(task.id)
                        .or_insert_with(|| (chat, Instant::now() + wait));
                }
            }
        }
        let now = Instant::now();
        let mut late = Vec::new();
        self.waiting.retain(|_, (chat, until)| {
            if *until > now {
                return true;
            }
            late.push(*chat);
            false
        });
        let mut paused = false;
        for &chat in &late {
            paused |= review(state, chat, "The check timed out.", false);
        }
        // A retry for the same queue ID must wait for a fresh round, even
        // when the expired transport is still running.
        self.in_flight.retain(|id| self.waiting.contains_key(id));
        if paused {
            self.checked
                .retain(|id| !state.queue.iter().any(|q| q.id == *id && held(q)));
        }
        paused.then(|| "Sync timed out. Review any paused messages in Runs.".into())
    }

    pub fn ids(&self) -> BTreeSet<u64> {
        self.waiting.keys().copied().collect()
    }

    pub fn begin(&mut self) {
        self.in_flight = self.waiting.keys().copied().collect();
    }

    pub fn waiting(&self, task: u64) -> bool {
        self.waiting.contains_key(&task)
    }

    pub async fn deadline(&self) {
        if let Some(deadline) = self.waiting.values().map(|(_, until)| *until).min() {
            tokio::time::sleep_until(deadline).await;
        } else {
            std::future::pending::<()>().await;
        }
    }

    pub fn finish(&mut self, state: &State) -> Vec<u64> {
        std::mem::take(&mut self.in_flight)
            .into_iter()
            .filter_map(|id| {
                let (chat, _) = self.waiting.remove(&id)?;
                state
                    .queue
                    .iter()
                    .any(|t| t.id == id && t.origin.unwrap_or(state.chat_id) == chat)
                    .then_some(chat)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::adapter::{Link, Place, SyncState};
    use crate::sync::space::Space;

    fn shared_chat(root: &std::path::Path) -> anyhow::Result<crate::engine::Engine> {
        let mut engine = super::super::tests::fixture(root);
        let mut sync = SyncState::new(Space::create("Device", None)?.id);
        sync.links.push(Link {
            place: Place::Folder { path: root.into() },
            progress: Default::default(),
        });
        sync.chats.insert(engine.state.chat_id, "shared".into());
        engine.state.space = Some(sync);
        engine
            .state
            .history
            .push(crate::ollama::Message::new("user", "Shared context"));
        engine.command("Continue this chat", false)?;
        Ok(engine)
    }

    #[test]
    fn slow_sync_releases_the_same_prompt_without_a_notice_or_second_check() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = shared_chat(tmp.path())?;
        let id = engine.state.queue[0].id;
        let mut pending = Pending::default();
        pending.track(&mut engine.state);
        pending.begin();
        assert!(pending.waiting(id));
        assert!(pending.waiting[&id].1 <= Instant::now() + QUICK_WAIT);
        assert!(
            engine
                .next_reply_task(&Default::default(), false, 0, |n| pending.waiting(n))
                .is_none()
        );
        pending.waiting.get_mut(&id).unwrap().1 = Instant::now();
        assert!(pending.track(&mut engine.state).is_none());
        assert!(
            pending.finish(&engine.state).is_empty(),
            "late sync cannot change the prompt"
        );
        engine.state.space.as_mut().unwrap().wanted = Some(Want::Send);
        pending.track(&mut engine.state);
        assert_eq!(
            engine.next_reply_task(&Default::default(), false, 0, |n| pending.waiting(n)),
            Some(id)
        );
        assert_eq!(engine.state.queue.len(), 1);
        assert!(engine.state.queue[0].hold_reason.is_none());
        assert!(
            engine
                .state
                .space
                .unwrap()
                .activity
                .last()
                .unwrap()
                .contains("Using local history")
        );
        Ok(())
    }

    #[test]
    fn missing_records_only_pause_in_confirmation_mode() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = shared_chat(tmp.path())?;
        let chat = engine.state.chat_id;
        engine.state.space.as_mut().unwrap().seen.insert("chat-gap:shared".into(), String::new());
        check_result(&mut engine.state, &[chat]);
        assert!(!held(&engine.state.queue[0]));
        engine.command("/sync switch confirm-history on", false)?;
        check_result(&mut engine.state, &[chat]);
        assert!(held(&engine.state.queue[0]));
        assert!(engine.state.queue[0].hold_reason.as_deref().unwrap().contains("haven't arrived"));
        Ok(())
    }

    #[test]
    fn unavailable_history_is_optional_but_detected_conflicts_always_pause() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = shared_chat(tmp.path())?;
        let chat = engine.state.chat_id;
        engine.state.space.as_mut().unwrap().status.error = Some("Offline".into());
        check_result(&mut engine.state, &[chat]);
        assert!(!held(&engine.state.queue[0]));
        hold(&mut engine.state, chat, "Different versions.");
        check_result(&mut engine.state, &[chat]);
        assert!(held(&engine.state.queue[0]));
        assert!(
            engine.state.queue[0]
                .hold_reason
                .as_ref()
                .unwrap()
                .contains("Different versions.")
        );
        let id = engine.state.queue[0].id;
        choose(&mut engine.state, &format!("{id} local"))?;
        engine.command("/sync switch confirm-history on", false)?;
        check_result(&mut engine.state, &[chat]);
        assert!(held(&engine.state.queue[0]));
        Ok(())
    }

    #[test]
    fn send_waits_only_for_its_own_exchange_and_can_expire() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(tmp.path());
        let mut sync = SyncState::new(Space::create("Device", None)?.id);
        sync.switches.confirm_unverified_history = true;
        sync.links.push(Link {
            place: Place::Folder {
                path: tmp.path().into(),
            },
            progress: Default::default(),
        });
        engine.state.space = Some(sync);
        engine.command("First", false)?;
        let first = engine.state.queue[0].id;
        let chat = engine.state.chat_id;
        let mut pending = Pending::default();
        pending.track(&mut engine.state);
        pending.begin();
        engine.command("/new", false)?;
        engine.command("Second", false)?;
        let second = engine.state.queue.back().unwrap().id;
        let second_chat = engine.state.chat_id;
        engine
            .state
            .space
            .as_mut()
            .unwrap()
            .chats
            .insert(second_chat, "shared".into());
        engine
            .state
            .history
            .push(crate::ollama::Message::new("user", "Shared context"));
        pending.track(&mut engine.state);
        assert_eq!(pending.finish(&engine.state), [chat]);
        assert!(!pending.waiting(first) && pending.waiting(second));
        pending.begin();
        pending.waiting.get_mut(&second).unwrap().1 = Instant::now();
        engine.state.space.as_mut().unwrap().wanted = None;
        assert!(pending.track(&mut engine.state).is_some());
        assert!(!pending.waiting(second));
        engine.state.space.as_mut().unwrap().wanted = Some(Want::Send);
        pending.track(&mut engine.state);
        assert!(
            pending.ids().is_empty(),
            "a later send must not re-arm either task"
        );
        assert!(held(&engine.state.queue[1]));
        assert!(crate::automation::manual_hold(&engine.state.queue[1]));
        assert!(choose(&mut engine.state, &format!("{first} local")).is_err());
        choose(&mut engine.state, &format!("{second} retry"))?;
        pending.track(&mut engine.state);
        assert!(pending.waiting(second));
        assert!(
            pending.finish(&engine.state).is_empty(),
            "expired exchange cannot consume retry"
        );
        assert!(pending.waiting(second));
        hold(&mut engine.state, second_chat, "Different versions.");
        choose(&mut engine.state, &format!("{second} local"))?;
        assert!(engine.state.queue[1].hold_reason.is_none());
        Ok(())
    }
}
