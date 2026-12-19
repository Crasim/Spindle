//! Routine snapshots share the session's single ordered writer with durable saves.
//! A queued snapshot can be replaced; the one being written cannot be overtaken.

use super::{SESSION_MAGIC, State, pages};
use anyhow::{Context, Result, bail, ensure};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

#[cfg(all(test, windows))]
mod scaling;

struct Disk {
    path: PathBuf,
    digest: Option<[u8; 32]>,
    paged: Option<pages::Paged>,
}

impl Disk {
    fn persist(&mut self, state: &State) -> Result<()> {
        let _time = crate::diagnostics::Timing::start("Session save");
        state.storage_error.check()?;
        if let Some(paged) = &mut self.paged {
            return paged.save(&self.path, state);
        }
        // Keep one-page workspaces compatible with the original single file.
        // Upgrade only at a successful save, under the same writer ordering.
        if state.history.len() > pages::ROWS || state.chats.values().any(|c| c.history.len() > pages::ROWS) {
            let mut paged = pages::Paged::new()?;
            paged.save(&self.path, state)?;
            self.paged = Some(paged);
            return Ok(());
        }
        let plain = serde_json::to_vec(state)?;
        let digest = crate::sync::core::sha256(&plain);
        if self.digest == Some(digest) {
            return Ok(());
        }
        let sealed = crate::vault::local(&plain, true)?;
        let mut tmp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        tmp.write_all(SESSION_MAGIC)?;
        tmp.write_all(&sealed)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        self.digest = Some(digest);
        Ok(())
    }
}

#[derive(Default)]
struct Pending {
    revision: Option<u64>,
    latest: Option<Box<State>>,
    failure: Option<anyhow::Error>,
}

pub(super) struct SessionWriter {
    disk: Arc<Mutex<Disk>>,
    pending: Arc<Mutex<Pending>>,
    wake: Option<mpsc::SyncSender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl SessionWriter {
    pub(super) fn new(path: PathBuf, digest: Option<[u8; 32]>, paged: Option<pages::Paged>) -> Result<Self> {
        let disk = Arc::new(Mutex::new(Disk { path, digest, paged }));
        let pending = Arc::new(Mutex::new(Pending::default()));
        let (wake, rx) = mpsc::sync_channel(1);
        let target = Arc::clone(&disk);
        let slot = Arc::clone(&pending);
        let worker = thread::Builder::new()
            .name("spindle-session".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    // Take the disk lock *before* removing the snapshot. A durable
                    // save can then supersede every snapshot that has not started.
                    let mut disk = target.lock().unwrap();
                    let latest = slot.lock().unwrap().latest.take();
                    if let Some(state) = latest
                        && let Err(error) = disk.persist(&state)
                    {
                        let mut pending = slot.lock().unwrap();
                        pending.failure.get_or_insert(error);
                        pending.revision = None;
                    }
                }
            })
            .context("Start session writer")?;
        Ok(Self {
            disk,
            pending,
            wake: Some(wake),
            worker: Some(worker),
        })
    }

    pub(super) fn checkpoint(&self, state: &State, revision: u64) -> Result<()> {
        ensure!(
            !self.worker.as_ref().unwrap().is_finished(),
            "Session writer stopped"
        );
        let mut pending = self.pending.lock().ok().context("Session writer stopped")?;
        if let Some(error) = pending.failure.take() {
            return Err(error).context("The last session checkpoint could not be saved");
        }
        if pending.revision == Some(revision) {
            return Ok(());
        }
        let _time = crate::diagnostics::Timing::start("Session snapshot");
        pending.latest = Some(Box::new(state.clone()));
        pending.revision = Some(revision);
        match self.wake.as_ref().unwrap().try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(())) => bail!("Session writer stopped"),
        }
    }

    pub(super) fn save(&self, state: &State) -> Result<()> {
        let mut disk = self.disk.lock().ok().context("Session writer stopped")?;
        let mut pending = self.pending.lock().ok().context("Session writer stopped")?;
        pending.latest = None;
        pending.revision = None;
        drop(pending);
        // A failed background write is reported by checkpoint even if this
        // mandatory barrier successfully saved the latest state in the meantime.
        disk.persist(state)
    }
}

impl Drop for SessionWriter {
    fn drop(&mut self) {
        // Disconnect after the final wake. The receiver drains outstanding work
        // before exiting, including on early returns from the engine.
        self.wake.take();
        if self.worker.take().unwrap().join().is_err() {
            eprintln!("Session writer stopped unexpectedly");
        }
        if let Ok(mut pending) = self.pending.lock()
            && let Some(error) = pending.failure.take()
        {
            eprintln!("Could not save session checkpoint: {error:#}");
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::state::Store;

    #[test]
    fn idle_wakes_skip_clones_and_newer_revisions_coalesce() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (store, mut state) = Store::open_directory(root.path())?;
        // Hold the disk so only the last queued revision can be written.
        let disk = store.writer.disk.lock().unwrap();
        state.goal = "first".into();
        store.checkpoint(&state, 1)?;
        state.goal = "newer".into();
        store.checkpoint(&state, 2)?;
        state.goal = "should not be cloned".into();
        for _ in 0..20 {
            store.checkpoint(&state, 2)?;
        }
        assert_eq!(
            store
                .writer
                .pending
                .lock()
                .unwrap()
                .latest
                .as_ref()
                .unwrap()
                .goal,
            "newer"
        );
        drop(disk);
        drop(store);
        assert_eq!(Store::open_directory(root.path())?.1.goal, "newer");
        Ok(())
    }

    #[test]
    fn queued_work_never_overwrites_a_durable_save() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (store, mut state) = Store::open_directory(root.path())?;
        for i in 1..=10 {
            state.goal = format!("queued {i}");
            store.checkpoint(&state, i)?;
        }
        state.goal = "approved action recorded".into();
        store.save(&state)?;
        let bytes = std::fs::read(root.path().join("session.json"))?;
        let plain = crate::vault::local(bytes.strip_prefix(SESSION_MAGIC).unwrap(), false)?;
        assert_eq!(serde_json::from_slice::<State>(&plain)?.goal, state.goal);
        drop(store);
        assert_eq!(Store::open_directory(root.path())?.1.goal, state.goal);
        Ok(())
    }

    #[test]
    #[ignore = "compares idle and durable checks on large synthetic Windows sessions"]
    fn review_scale_session_saves() -> Result<()> {
        for count in [500, 5_000, 20_000] {
            let root = tempfile::tempdir()?;
            let (store, mut state) = Store::open_directory(root.path())?;
            let sample = "abcdefgh".repeat(128);
            for i in 0..count {
                let role = if i % 2 == 0 { "user" } else { "assistant" };
                state
                    .history
                    .push(crate::ollama::Message::new(role, sample.clone()));
            }
            store.save(&state)?;
            store.checkpoint(&state, 1)?;
            for step in ["idle checkpoint", "unchanged barrier", "changed barrier"] {
                let mut times = Vec::new();
                for _ in 0..11 {
                    if step == "changed barrier" {
                        state.serial += 1;
                    }
                    let start = std::time::Instant::now();
                    if step == "idle checkpoint" {
                        store.checkpoint(&state, 1)?;
                    } else {
                        store.save(&state)?;
                    }
                    times.push(start.elapsed().as_secs_f64() * 1000.);
                }
                times.sort_by(f64::total_cmp);
                println!("{count} messages, {step}, median {:.6} ms", times[5]);
            }
        }
        Ok(())
    }

    #[test]
    fn failed_checkpoint_is_reported_and_retries_an_unchanged_revision() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (store, mut state) = Store::open_directory(root.path())?;
        state.goal = "retry this".into();
        let path = root.path().join("session.json");
        std::fs::create_dir(&path)?;
        store.checkpoint(&state, 7)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while store.checkpoint(&state, 7).is_ok() {
            assert!(
                std::time::Instant::now() < deadline,
                "failed save was never reported"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::fs::remove_dir(&path)?;
        store.checkpoint(&state, 7)?;
        drop(store);
        assert_eq!(Store::open_directory(root.path())?.1.goal, state.goal);
        Ok(())
    }
}
