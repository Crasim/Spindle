//! Device-local, opt-in continuation of a saved import. The source is read
//! only. Never replace, reorder or merge an independently edited transcript.
use super::*;

#[derive(Clone, Default)]
pub struct Status {
    pub checked: i64,
    pub warning: Option<String>,
}

pub(super) fn append(state: &mut State, chat: u64, row: &Session) -> Result<usize> {
    let origin = format!("{}:{}", row.kind, row.sid);
    let (thread, saved) = state.thread_data(chat).context("Chat no longer exists.")?;
    ensure!(
        state.libraries.followed.get(&chat) == Some(&origin)
            && thread.imported_from.as_ref() == Some(&origin)
            && row.host.is_empty()
            && SOURCES.iter().any(|(kind, _)| *kind == row.kind)
            && !row.sid.is_empty(),
        "Original session changed. Saved chat kept."
    );
    ensure!(
        !row.unavailable
            && !row.history_gap
            && !row.revision.is_empty()
            && !row.lines.is_empty()
            && !saved.is_empty(),
        "Waiting for a complete original."
    );
    ensure!(
        !state
            .queue
            .iter()
            .any(|q| q.origin.unwrap_or(state.chat_id) == chat)
            && !state.requests.iter().any(|p| p.chat == chat)
            && !state.space.as_ref().is_some_and(|s| s.history_gap(chat)),
        "Waiting for this conversation to be idle and complete."
    );
    let len = saved.len();
    ensure!(
        len <= row.lines.len()
            && saved
                .iter()
                .zip(row.lines.iter())
                .all(|(a, b)| a.role == b.role && a.content == b.content && a.images.is_empty()),
        "History differs. Saved chat kept. Open the source to compare."
    );
    state.storage_error.check()?;
    let added = row.lines.len() - len;
    if added == 0 {
        return Ok(0);
    }
    let new = row.lines[len..]
        .iter()
        .map(|l| {
            crate::conversation_import::message(&l.role, l.content.clone())
                .context("Unsupported message. Saved chat kept.")
        })
        .collect::<Result<Vec<_>>>()?;
    if state.chat_id == chat {
        state.history.extend(new);
    } else {
        state
            .chats
            .get_mut(&chat)
            .context("Chat closed")?
            .history
            .extend(new);
    }
    state.note_thread_update(chat);
    crate::sync::live::want(state, crate::sync::adapter::Want::Activity);
    Ok(added)
}

#[cfg(not(target_os = "android"))]
pub(super) async fn fetch(origin: &str, previous: Option<Session>) -> Result<Session> {
    let (kind, sid) = origin.split_once(':').context("Missing session ID.")?;
    ensure!(
        !sid.is_empty() && SOURCES.iter().any(|(k, _)| *k == kind),
        "Unknown source."
    );
    let mut one = Library::default();
    one.enabled.insert(kind.to_owned());
    let mut key = String::new();
    if let Some(old) = previous.filter(|s| s.kind == kind && s.sid == sid) {
        key.clone_from(&old.key);
        Arc::make_mut(&mut one.index)
            .entries
            .insert(key.clone(), old);
    }
    let mut index = reader::focused(&one, &key, false, kind, sid).await?;
    let matches = |s: &&Session| s.kind == kind && s.sid == sid && s.host.is_empty();
    let row = index
        .entries
        .values()
        .find(matches)
        .context("Original session unavailable on this device.")?;
    if !row.unavailable && row.lines.is_empty() && !index.focused {
        key.clone_from(&row.key);
        one.index = Arc::new(index);
        index = reader::scan(&one, &key, true).await?;
    }
    index
        .entries
        .into_values()
        .find(|s| matches(&s))
        .context("Original session unavailable on this device.")
}

#[derive(Default)]
pub(crate) struct Watcher {
    job: Option<(u64, String, tokio::task::JoinHandle<Result<Session>>)>,
    cached: Option<(u64, Session)>,
    next: Option<Instant>,
    viewed: Option<u64>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some((_, _, job)) = self.job.take() {
            job.abort();
        }
    }
}

impl Watcher {
    pub fn tick(&mut self, s: &mut State) {
        let l = &mut s.libraries;
        if let Some((id, origin, _)) = &self.job
            && l.followed.get(id) != Some(origin)
        {
            self.job.take().unwrap().2.abort();
        }
        if self
            .cached
            .as_ref()
            .is_some_and(|(id, _)| !l.followed.contains_key(id))
        {
            self.cached = None;
        }
        if self.job.is_some() {
            return;
        }
        let now = now();
        let mut first = None;
        for (&id, origin) in &l.followed {
            let active = s.viewed_chat == Some(id);
            let due = match l.follow_status.get(&id) {
                None => 0,
                Some(_) if active && self.viewed != Some(id) => 0,
                Some(status) => {
                    status.checked.min(now)
                        + if !active {
                            45
                        } else if status.warning.is_some() {
                            8
                        } else {
                            2
                        }
                }
            };
            if first.is_none_or(|(t, _, _)| due < t) {
                first = Some((due, id, origin));
            }
        }
        self.viewed = s.viewed_chat;
        self.next = None;
        let Some((due, id, origin)) = first else {
            return;
        };
        if due > now {
            self.next = Some(Instant::now() + Duration::from_secs((due - now) as u64));
            return;
        }
        let last = self
            .cached
            .take()
            .filter(|(old, _)| *old == id)
            .map(|(_, row)| row);
        let source = origin.clone();
        #[cfg(not(target_os = "android"))]
        {
            self.job = Some((
                id,
                source.clone(),
                tokio::spawn(async move { fetch(&source, last).await }),
            ));
        }
        #[cfg(target_os = "android")]
        let _ = (last, source);
    }

    pub async fn wait(&mut self) -> Option<(u64, String, Result<Session>)> {
        if let Some((_, _, job)) = &mut self.job {
            let result = job.await.context("Source reader stopped.").and_then(|v| v);
            let (id, origin, _) = self.job.take().unwrap();
            Some((id, origin, result))
        } else if let Some(at) = self.next {
            tokio::time::sleep_until(at).await;
            None
        } else {
            std::future::pending().await
        }
    }

    pub fn finish(
        &mut self,
        state: &mut State,
        id: u64,
        origin: String,
        result: Result<Session>,
        busy: bool,
    ) {
        if state.libraries.followed.get(&id) != Some(&origin) {
            return;
        }
        let result = result.and_then(|row| {
            ensure!(!busy, "Waiting for the current run.");
            let count = append(state, id, &row)?;
            let more = row.catching_up;
            self.cached = Some((id, row));
            Ok((count, more))
        });
        let checked = now()
            - if matches!(result, Ok((_, true))) {
                1
            } else {
                0
            };
        state.libraries.follow_status.insert(
            id,
            Status {
                checked,
                warning: result.err().map(|e| e.to_string()),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (State, Session) {
        let mut s = State::default();
        s.history
            .push(crate::ollama::Message::new("user", "Unicode 🌊"));
        s.thread.imported_from = Some("codex:test".into());
        s.thread.imported_messages = Some(1);
        let row = Session {
            kind: "codex".into(),
            sid: "test".into(),
            revision: "current".into(),
            lines: Arc::new(vec![
                Line {
                    role: "user".into(),
                    content: "Unicode 🌊".into(),
                },
                Line {
                    role: "assistant".into(),
                    content: "A new answer".into(),
                },
            ]),
            ..Default::default()
        };
        (s, row)
    }

    #[test]
    fn follows_only_the_selected_import_and_never_replaces_edits() -> Result<()> {
        let (mut s, row) = sample();
        let id = s.chat_id;
        assert!(append(&mut s, id, &row).is_err());
        let mut controller = Controller::default();
        controller.apply(&mut s, Action::Follow(id, true), &[])?;
        assert!(s.libraries.enabled.is_empty() && s.libraries.shares.is_empty());
        let mut other = row.clone();
        other.sid = "another".into();
        assert!(append(&mut s, id, &other).is_err());
        other = row.clone();
        other.unavailable = true;
        assert!(append(&mut s, id, &other).is_err());
        other = row.clone();
        Arc::make_mut(&mut other.lines)[0].content = "changed".into();
        assert!(append(&mut s, id, &other).is_err());
        assert_eq!(s.history.len(), 1);
        s.switch_chat(None)?;
        assert_eq!(append(&mut s, id, &row)?, 1);
        assert_eq!(append(&mut s, id, &row)?, 0);
        assert!(s.history.is_empty() && s.unread.contains(&id));
        assert_eq!(s.chats[&id].thread.imported_messages, Some(1));
        assert_eq!(s.chats[&id].history[1].content, "A new answer");
        controller.apply(&mut s, Action::Follow(id, false), &[])?;
        assert!(append(&mut s, id, &row).is_err());
        Ok(())
    }
}
