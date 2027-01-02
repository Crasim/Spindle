pub mod adapter;
pub(crate) mod bobbin;
pub(crate) mod item_share;
pub mod remote;
pub mod placement;
pub mod checkins;
pub mod chat;
mod compression;
pub mod core;
pub(crate) mod diagnostics;
pub mod hosted;
pub mod live;
pub(crate) mod thread_live;
pub(crate) mod model_relay;
pub(crate) mod model_api;
pub(crate) mod model_gateway;
mod provider_sync;
pub(crate) mod project_sync;
pub mod pair;
pub mod peer;
pub(super) mod routes;
pub mod space;
pub mod transport;

#[cfg(test)]
pub(crate) fn receive_test_inbox(dir: &std::path::Path, host: &mut space::Space) -> anyhow::Result<usize> {
    peer::drain_inbox(dir, host)
}

use crate::{
    projects,
    state::{Conversation, State},
    vault,
};
use anyhow::{Context, Result, ensure};
use ring::{digest, hmac};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 16 * 1024 * 1024;
const CHECK: &[u8] = b"Spindle project sync v1";

fn sync_write_dir(dir: std::path::PathBuf) -> std::io::Result<std::path::PathBuf> {
    fs::create_dir_all(&dir)?;
    // tempfile passes paths directly to MoveFileExW. Give it an extended-length
    // directory for both sides of the atomic rename, including on network shares.
    #[cfg(windows)]
    let dir = dir.canonicalize()?;
    Ok(dir)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Pairing {
    pub enabled: bool,
    device: [u8; 16],
    key: [u8; 32],
    salt: [u8; 16],
    heads: BTreeMap<u64, String>,
    fingerprints: BTreeMap<u64, String>,
    seen: BTreeSet<String>,
    #[serde(default)]
    pending_deletes: BTreeSet<String>,
    #[serde(default)]
    own_chats: BTreeSet<u64>,
    #[serde(default)]
    local_removals: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pending_reads: BTreeMap<u64, String>,
    pub remote_work: BTreeMap<u64, String>,
}

impl Pairing {
    pub(crate) fn originated_here(&self, id: u64) -> bool {
        self.own_chats.contains(&id) && self.tracks(id)
    }

    pub(crate) fn remove_local(&mut self, id: u64) {
        self.pending_reads.remove(&id);
        if let Some(head) = self.heads.remove(&id) {
            self.local_removals.insert(head);
        }
        self.own_chats.remove(&id);
        self.fingerprints.remove(&id);
        self.remote_work.remove(&id);
    }

    pub fn delete(&mut self, id: u64) {
        self.pending_reads.remove(&id);
        self.own_chats.remove(&id);
        if let Some(head) = self.heads.remove(&id) {
            self.local_removals.insert(head.clone());
            self.pending_deletes.insert(head);
        }
        self.fingerprints.remove(&id);
        self.remote_work.remove(&id);
    }

    pub fn tracks(&self, id: u64) -> bool {
        self.heads.contains_key(&id)
    }
}

#[derive(Serialize, Deserialize)]
struct Header {
    version: u8,
    salt: [u8; 16],
    check: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    parent: Option<String>,
    conversation: Conversation,
    pending: Option<String>,
    provider_base: Option<String>,
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    ensure!(
        fs::symlink_metadata(path)?.is_file() && path.canonicalize()? == path,
        "Invalid project sync file"
    );
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "Project sync record exceeds its size limit"
    );
    Ok(bytes)
}

fn write(path: &Path, data: &[u8]) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().context("Missing sync folder")?)?;
    f.write_all(data)?;
    f.as_file().sync_all()?;
    f.persist_noclobber(path)?;
    Ok(())
}

pub fn pair(root: &Path, pass: &str) -> Result<Pairing> {
    ensure!(
        projects::existing(root)?.is_some(),
        "Open or create a project first"
    );
    ensure!(
        pass.chars().count() >= 12,
        "Use a project passphrase of at least 12 characters"
    );
    let dir = projects::shared_dir(root, false)?;
    let path = dir.join("sync-v1.json");
    if !path.try_exists()? {
        let salt = vault::random()?;
        let header = Header {
            version: 1,
            salt,
            check: vault::seal(&vault::derive(pass, &salt), CHECK, CHECK.to_vec())?,
        };
        if let Err(e) = write(&path, &serde_json::to_vec(&header)?) {
            if !path.try_exists()? {
                return Err(e);
            }
        }
    }
    let header: Header = serde_json::from_slice(&read(&path, 4096)?)?;
    ensure!(header.version == 1, "Unsupported sync format");
    let key = vault::derive(pass, &header.salt);
    ensure!(
        vault::open(&key, CHECK, &header.check)? == CHECK,
        "Invalid project key"
    );
    Ok(Pairing {
        enabled: true,
        device: vault::random()?,
        key,
        salt: header.salt,
        heads: Default::default(),
        fingerprints: Default::default(),
        seen: Default::default(),
        pending_deletes: Default::default(),
        own_chats: Default::default(),
        local_removals: Default::default(),
        pending_reads: Default::default(),
        remote_work: Default::default(),
    })
}

use crate::sync::core::hex;
fn revision_id(key: &[u8; 32], bytes: &[u8]) -> String {
    let domain = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, key),
        b"Spindle revision identifiers v1",
    );
    hex(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, domain.as_ref()), bytes).as_ref())
}

use crate::sync::core::is_digest_id as valid_id;

fn fingerprint(c: &Conversation, pending: &Option<String>) -> Result<String> {
    Ok(hex(digest::digest(
        &digest::SHA256,
        &serde_json::to_vec(&(c, pending))?,
    )
    .as_ref()))
}

pub fn refresh(root: &Path, state: &mut State) -> Result<usize> {
    let mut pair = state.sync.take().context("Unlock project sync first")?;
    let result = reconcile(root, state, &mut pair);
    state.sync = Some(pair);
    result
}

fn publish_record(dir: &Path, pair: &Pairing, record: &Record) -> Result<String> {
    publish_file(dir, pair, "thread", serde_json::to_vec(&record)?)
}

fn publish_file(dir: &Path, pair: &Pairing, prefix: &str, bytes: Vec<u8>) -> Result<String> {
    ensure!(
        bytes.len() as u64 + 28 <= LIMIT,
        "Thread exceeds the 16 MiB sync limit"
    );
    let revision = revision_id(&pair.key, &bytes);
    let path = dir.join(format!("{prefix}-{revision}.spindle"));
    if !path.try_exists()? {
        let sealed = vault::seal(&pair.key, revision.as_bytes(), bytes.clone())?;
        if let Err(e) = write(&path, &sealed) {
            if !path.try_exists()? {
                return Err(e);
            }
        }
    }
    ensure!(
        vault::open(&pair.key, revision.as_bytes(), &read(&path, LIMIT)?)? == bytes,
        "Conflicting revision on disk"
    );
    Ok(revision)
}

fn reconcile(root: &Path, state: &mut State, pair: &mut Pairing) -> Result<usize> {
    let dir = projects::shared_dir(root, false)?;
    let header: Header = serde_json::from_slice(&read(&dir.join("sync-v1.json"), 4096)?)?;
    ensure!(
        header.salt == pair.salt
            && header.version == 1
            && vault::open(&pair.key, CHECK, &header.check)? == CHECK,
        "Project sync identity changed"
    );
    let ids: Vec<_> = state.chats.keys().copied().chain([state.chat_id]).collect();
    let mut changes = 0;
    for head in pair.pending_deletes.clone() {
        let tombstone = Record {
            deleted: true,
            origin: None,
            parent: Some(head.clone()),
            conversation: Conversation::default(),
            pending: None,
            provider_base: None,
        };
        let revision = publish_record(&dir, pair, &tombstone)?;
        pair.seen.insert(revision);
        pair.pending_deletes.remove(&head);
        changes += 1;
    }
    for id in ids {
        let conversation = state.conversation(id)?;
        let pending = state
            .queue
            .iter()
            .find(|t| t.origin.unwrap_or(state.chat_id) == id)
            .map(|t| {
                format!(
                    "{} · {}",
                    if state.held { "Held" } else { "Pending" },
                    t.text
                )
            })
            .or_else(|| pair.remote_work.get(&id).cloned());
        if conversation.history.is_empty()
            && !conversation.thread.started
            && conversation.thread.title.is_empty()
            && !conversation.thread.pinned
            && !conversation.thread.archived
            && conversation.thread.section.is_empty()
            && conversation.goal.is_empty()
            && pending.is_none()
            && !pair.heads.contains_key(&id)
        {
            continue;
        }
        let hash = fingerprint(&conversation, &pending)?;
        if pair.fingerprints.get(&id) == Some(&hash) {
            continue;
        }
        let scope = crate::providers::route(&conversation.thread.model).0;
        let provider_base = state
            .providers
            .iter()
            .find(|p| p.id == scope)
            .map(|p| p.base.clone());
        let record = Record {
            deleted: false,
            origin: (!pair.heads.contains_key(&id)).then(|| format!("{}-{id}", hex(&pair.device))),
            parent: pair.heads.get(&id).cloned(),
            conversation,
            pending,
            provider_base,
        };
        let revision = publish_record(&dir, pair, &record)?;
        if record.parent.is_none() { pair.own_chats.insert(id); }
        pair.seen.insert(revision.clone());
        pair.heads.insert(id, revision);
        pair.fingerprints.insert(id, hash);
        changes += 1;
    }
    // Receipts refer to a specific encrypted revision and never advance the
    // conversation head. Old clients only look for thread-*.spindle.
    for (id, mark) in pair.pending_reads.clone() {
        if let Some(head) = pair.heads.get(&id)
            && state.folder_read_version(id).as_ref() == Some(&mark)
        {
            let payload = format!("read:{head}").into_bytes();
            let key = format!("read-{}", revision_id(&pair.key, &payload));
            if !pair.seen.contains(&key) {
                publish_file(&dir, pair, "read", payload)?;
                pair.seen.insert(key);
                changes += 1;
            }
        }
        pair.pending_reads.remove(&id);
    }
    let mut waiting = BTreeMap::new();
    let mut receipts = BTreeSet::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(key) = name.to_str().and_then(|s| s.strip_suffix(".spindle"))
            && key.starts_with("read-") && !pair.seen.contains(key)
        {
            receipts.insert(key.to_owned());
            continue;
        }
        let Some(rev) = name
            .to_str()
            .and_then(|s| s.strip_prefix("thread-"))
            .and_then(|s| s.strip_suffix(".spindle"))
        else {
            continue;
        };
        if !valid_id(rev) || pair.seen.contains(rev) {
            continue;
        }
        let data = vault::open(&pair.key, rev.as_bytes(), &read(&entry.path(), LIMIT)?)?;
        let tag = revision_id(&pair.key, &data);
        ensure!(
            tag == rev,
            "Thread revision identifier does not match its contents"
        );
        let record: Record = serde_json::from_slice(&data)?;
        ensure!(
            record.conversation.history.len() % 2 == 0
                && record
                    .conversation
                    .history
                    .iter()
                    .enumerate()
                    .all(|(i, m)| m.role == if i % 2 == 0 { "user" } else { "assistant" }),
            "Invalid synced thread roles"
        );
        waiting.insert(rev.to_owned(), record);
    }
    loop {
        let Some(rev) = waiting
            .iter()
            .find(|(_, r)| r.parent.as_ref().is_none_or(|p| pair.seen.contains(p)))
            .map(|(rev, _)| rev.clone())
        else {
            break;
        };
        let r = waiting.remove(&rev).unwrap();
        if r.parent.as_ref().is_some_and(|p| pair.local_removals.contains(p)) {
            pair.local_removals.insert(rev.clone());
            pair.seen.insert(rev);
            continue;
        }
        if r.deleted {
            let parent = r
                .parent
                .as_ref()
                .context("Deleted revision must identify a parent")?;
            if let Some(id) = pair
                .heads
                .iter()
                .find(|(_, h)| *h == parent)
                .map(|(&id, _)| id)
            {
                state.forget_thread(id)?;
                pair.remove_local(id);
            }
            pair.seen.insert(rev);
            changes += 1;
            continue;
        }
        let parent_id = r
            .parent
            .as_ref()
            .and_then(|p| {
                pair.heads
                    .iter()
                    .find(|(_, head)| *head == p)
                    .map(|(id, _)| *id)
            });
        let active_local_work = parent_id.is_some_and(|id| state.queue.iter().any(|t| t.origin.unwrap_or(state.chat_id) == id));
        let reused = parent_id.filter(|_| !active_local_work);
        let preserved_conflict = r.parent.is_some() && reused.is_none();
        let id = reused.unwrap_or_else(|| {
                state.serial += 1;
                state.serial
            });
        let mut c = r.conversation;
        crate::artifacts::upgrade_history(&mut c.thread, &mut c.history);
        if let Some(base) = r.provider_base {
            let tag = crate::providers::route(&c.thread.model).1;
            c.thread.model = state
                .providers
                .iter()
                .find(|p| p.base == base && p.models.iter().any(|m| m == tag))
                .map(|p| format!("@{}/{tag}", p.id))
                .unwrap_or_else(|| format!("@unavailable/{tag}"));
        }
        pair.fingerprints.insert(id, fingerprint(&c, &r.pending)?);
        if let Some(work) = r.pending {
            pair.remote_work.insert(id, work);
        } else {
            pair.remote_work.remove(&id);
        }
        if id == state.chat_id {
            if state.model != c.thread.model {
                state.attachment = None;
                state.pending = None;
            }
            state.model.clone_from(&c.thread.model);
            state.history = c.history;
            state.thread = c.thread;
            state.goal = c.goal;
            state.plan = c.plan;
        } else {
            state.chats.insert(id, c);
        }
        state.note_synced_chat(id, reused.is_none() && !preserved_conflict);
        if state.viewed_chat == Some(id) && let Some(mark) = state.folder_read_version(id) {
            pair.pending_reads.insert(id, mark);
        }
        if preserved_conflict {
            crate::diagnostics::sync(state, id, crate::diagnostics::SyncDecision::PreservedSeparateChat { active_local_work }, parent_id.into_iter().collect());
        }
        if reused.is_none() {
            crate::diagnostics::synced_title(state, id, true);
        }
        pair.heads.insert(id, rev.clone());
        pair.seen.insert(rev);
        changes += 1;
    }
    if !receipts.is_empty() {
        for (&id, head) in &pair.heads {
            let payload = format!("read:{head}").into_bytes();
            let tag = revision_id(&pair.key, &payload);
            let key = format!("read-{tag}");
            if !receipts.contains(&key) { continue; }
            let bytes = read(&dir.join(format!("{key}.spindle")), 256)?;
            ensure!(vault::open(&pair.key, tag.as_bytes(), &bytes)? == payload, "Invalid read marker");
            pair.seen.insert(key);
            changes += usize::from(state.unread.remove(&id));
        }
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::Message;
    fn reply(state: &mut State, q: &str, a: &str) {
        state.history.push(Message::new("user", q));
        state.history.push(Message::new("assistant", a));
    }
    #[test]
    fn synced_read_status_in_a_paired_project_folder_does_not_fork_the_thread() -> Result<()> {
        let dir = tempfile::tempdir()?;
        projects::create(dir.path(), "Shared")?;
        let paired = || -> Result<State> {
            Ok(State {
                sync: Some(pair(dir.path(), "shared project test")?),
                ..Default::default()
            })
        };
        let mut a = paired()?;
        let mut b = paired()?;
        let id = a.chat_id;
        reply(&mut a, "question", "first");
        a.note_thread_update(id);
        refresh(dir.path(), &mut a)?;
        refresh(dir.path(), &mut b)?;
        let remote = *b.chats.keys().next().unwrap();
        assert!(b.unread.contains(&remote));
        b.switch_chat(Some(remote))?;
        refresh(dir.path(), &mut b)?;
        refresh(dir.path(), &mut a)?;
        assert!(!a.unread.contains(&id));
        assert!(a.chats.is_empty());
        assert_eq!(refresh(dir.path(), &mut a)?, 0);
        reply(&mut a, "again", "second");
        a.note_thread_update(id);
        refresh(dir.path(), &mut a)?;
        refresh(dir.path(), &mut b)?;
        assert!(b.unread.contains(&remote));
        assert_eq!(b.history.len(), 4);
        assert!(b.chats.is_empty());
        b.mark_chat_read(remote);
        reply(&mut a, "once more", "third");
        refresh(dir.path(), &mut a)?;
        refresh(dir.path(), &mut b)?;
        refresh(dir.path(), &mut a)?;
        assert!(a.unread.contains(&id) && b.unread.contains(&remote));
        Ok(())
    }
    #[test]
    fn identical_first_turns_belong_to_distinct_threads() {
        let dir = tempfile::tempdir().unwrap();
        projects::create(dir.path(), "Project").unwrap();
        let pass = "two equal conversations";
        let mut a = State {
            sync: Some(pair(dir.path(), pass).unwrap()),
            ..Default::default()
        };
        reply(&mut a, "hello", "hi");
        a.switch_chat(None).unwrap();
        reply(&mut a, "hello", "hi");
        refresh(dir.path(), &mut a).unwrap();
        let mut b = State {
            sync: Some(pair(dir.path(), pass).unwrap()),
            ..Default::default()
        };
        refresh(dir.path(), &mut b).unwrap();
        assert_eq!(b.chats.len(), 2);
    }

    #[test]
    fn removing_legacy_copy_suppresses_later_revisions_without_deleting_the_source() -> Result<()> {
        let root = tempfile::tempdir()?;
        projects::create(root.path(), "Project")?;
        let mut a = State { sync: Some(pair(root.path(), "local deletion test")?), ..Default::default() };
        let mut b = State { sync: Some(pair(root.path(), "local deletion test")?), ..Default::default() };
        reply(&mut a, "first", "reply");
        refresh(root.path(), &mut a)?;
        refresh(root.path(), &mut b)?;
        let id = *b.chats.keys().next().unwrap();
        assert!(b.delete_chat(id, true).is_err());
        b.delete_chat(id, false)?;
        reply(&mut a, "second", "reply");
        refresh(root.path(), &mut a)?;
        refresh(root.path(), &mut b)?;
        assert!(b.chats.is_empty());
        assert_eq!(a.history.len(), 4);
        Ok(())
    }

    #[test]
    fn paused_deletion_removes_thread_on_existing_and_fresh_devices() {
        let root = tempfile::tempdir().unwrap();
        projects::create(root.path(), "Project").unwrap();
        let pass = "encrypted thread deletion";
        let mut a = State {
            sync: Some(pair(root.path(), pass).unwrap()),
            ..Default::default()
        };
        let mut b = State {
            sync: Some(pair(root.path(), pass).unwrap()),
            ..Default::default()
        };
        reply(&mut a, "private message", "response");
        refresh(root.path(), &mut a).unwrap();
        refresh(root.path(), &mut b).unwrap();
        let id = *b.chats.keys().next().unwrap();
        b.switch_chat(Some(id)).unwrap();
        a.delete_chat(0, true).unwrap();
        let mut a: State = serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
        refresh(root.path(), &mut a).unwrap();
        refresh(root.path(), &mut b).unwrap();
        assert!(b.thread_data(id).is_none() && b.history.is_empty() && b.chats.is_empty());
        let mut fresh = State {
            sync: Some(pair(root.path(), pass).unwrap()),
            ..Default::default()
        };
        refresh(root.path(), &mut fresh).unwrap();
        assert!(fresh.chats.is_empty() && fresh.history.is_empty());
        assert_eq!(refresh(root.path(), &mut fresh).unwrap(), 0);
    }
    #[test]
    fn two_devices_continue_and_preserve_offline_forks() {
        let root = tempfile::tempdir().unwrap();
        projects::create(root.path(), "Shared").unwrap();
        let pass = "a project secret for testing";
        let mut a = State {
            sync: Some(pair(root.path(), pass).unwrap()),
            model: "test".into(),
            ..Default::default()
        };
        let mut b = State {
            sync: Some(pair(root.path(), pass).unwrap()),
            ..Default::default()
        };
        assert!(pair(root.path(), "wrong password entered").is_err());
        reply(&mut a, "sensitive-message", "one");
        refresh(root.path(), &mut a).unwrap();
        refresh(root.path(), &mut b).unwrap();
        assert_eq!(b.chats.len(), 1);
        b.switch_chat(b.chats.keys().next().copied()).unwrap();
        assert_eq!(b.history[0].content, "sensitive-message");
        reply(&mut b, "from device B", "two");
        refresh(root.path(), &mut b).unwrap();
        refresh(root.path(), &mut a).unwrap();
        assert_eq!(a.history.len(), 4);
        reply(&mut a, "change offline A", "three");
        reply(&mut b, "change offline B", "other");
        refresh(root.path(), &mut a).unwrap();
        refresh(root.path(), &mut b).unwrap();
        refresh(root.path(), &mut a).unwrap();
        assert_eq!(a.chats.len(), 1);
        assert_eq!(b.chats.len(), 1);
        assert!(a.sync_diagnostics.iter().chain(&b.sync_diagnostics).any(|event|
            matches!(event.decision, crate::diagnostics::SyncDecision::PreservedSeparateChat { .. })));
        assert!(a.queue.is_empty() && b.queue.is_empty());
        assert_eq!(refresh(root.path(), &mut a).unwrap(), 0);
        let dir = projects::shared_dir(root.path(), false).unwrap();
        let file = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|x| x == "spindle"))
            .unwrap();
        let mut bytes = fs::read(&file).unwrap();
        assert!(!bytes.windows(17).any(|s| s == b"sensitive-message"));
        bytes[14] ^= 1;
        fs::write(file, bytes).unwrap();
        let mut c = State {
            sync: Some(pair(root.path(), pass).unwrap()),
            ..Default::default()
        };
        assert!(refresh(root.path(), &mut c).is_err());
        assert!(c.queue.is_empty());
    }
}
