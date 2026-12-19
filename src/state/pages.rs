//! A session owns a small encrypted manifest and one append-only page file.
//! Public history indices stay absolute. A shared handle faults in just one
//! page, even when the caller asks for the turn and its message separately.
use super::{History, State, ThreadInfo, ToolResults, Turn, Turns};
use crate::{ollama::MessageData, vault};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

mod journal;
#[cfg(all(test, windows))]
mod tests;
pub(super) use journal::{Paged, diagnostics};
pub(super) const MAGIC: &[u8] = b"SPINDLE-SESSION-2\0";
pub(crate) const ROWS: usize = 64;
const GROUP: usize = 16;
const USER: u64 = 1;
const ASSISTANT: u64 = 2;
const PROGRESS: u64 = 4;
const TURN: u64 = 8;
const CALL: u64 = 16;
const DIVIDER: u64 = 32;
const RESULT: u64 = 64;

#[derive(Default, Clone)]
pub(crate) struct ReadFailure(Arc<OnceLock<String>>);

impl ReadFailure {
    pub(crate) fn message(&self) -> Option<&str> {
        self.0.get().map(String::as_str)
    }
    pub(crate) fn check(&self) -> Result<()> {
        if let Some(msg) = self.message() {
            anyhow::bail!("{msg}");
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Record<T>(Location<T>);

#[derive(Clone)]
enum Location<T> {
    // Use the spare space beside the discriminant for a layout hint. This
    // avoids chasing every message and turn allocation on the first frame.
    Memory(Arc<T>, u32),
    Stored(Arc<Page>, u8),
}

pub trait Element: Clone + 'static {
    fn layout(&self) -> u64;
    fn fetch(page: &Page, row: u8) -> Result<&Arc<Self>>;
    fn unreadable() -> &'static Arc<Self>;
}

impl Element for MessageData {
    fn layout(&self) -> u64 {
        summary(self, None, false)
    }
    fn fetch(page: &Page, row: u8) -> Result<&Arc<Self>> {
        page.load()?
            .messages
            .get(row as usize)
            .context("Missing message in page")
    }
    fn unreadable() -> &'static Arc<Self> {
        static ERROR: OnceLock<Arc<MessageData>> = OnceLock::new();
        ERROR.get_or_init(|| {
            Arc::new(MessageData {
                role: "system".into(),
                content: "This saved page could not be read.".into(),
                tool_focus: None,
                images: vec![],
            })
        })
    }
}
impl Element for Turn {
    fn layout(&self) -> u64 {
        let mut v = TURN;
        if self.tool.is_some() || self.call.is_some() {
            v |= CALL;
        }
        if self.model_selection.is_some() || self.fallback_from.is_some() {
            v |= DIVIDER;
        }
        v
    }
    fn fetch(page: &Page, row: u8) -> Result<&Arc<Self>> {
        page.load()?.turns.get(&row).context("Missing turn in page")
    }
    fn unreadable() -> &'static Arc<Self> {
        static ERROR: OnceLock<Arc<Turn>> = OnceLock::new();
        ERROR.get_or_init(|| {
            Arc::new(Turn {
                failed: true,
                ..Default::default()
            })
        })
    }
}

impl<T: Element> From<T> for Record<T> {
    fn from(x: T) -> Self {
        let hint = u32::try_from(x.layout()).unwrap_or(u32::MAX);
        Self(Location::Memory(Arc::new(x), hint))
    }
}

impl<T: Element + Default> Default for Record<T> {
    fn default() -> Self {
        T::default().into()
    }
}

impl<T> Record<T> {
    pub(crate) fn shares_storage(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Location::Memory(a, _), Location::Memory(b, _)) => Arc::ptr_eq(a, b),
            (Location::Stored(a, i), Location::Stored(b, j)) => i == j && Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    #[inline]
    fn project<R>(&self, resident: impl FnOnce(&T) -> R, indexed: impl FnOnce(u64) -> R) -> R {
        match &self.0 {
            Location::Stored(page, i) => indexed(page.entry.rows[*i as usize]),
            Location::Memory(_, hint) if *hint != u32::MAX => indexed(u64::from(*hint)),
            Location::Memory(data, _) => resident(data),
        }
    }
}

impl Record<MessageData> {
    pub(crate) fn first_line(&self) -> Option<&str> {
        if let Location::Stored(page, 0) = &self.0
            && let Some(title) = page.entry.first_line.as_deref()
        {
            return Some(title);
        }
        self.content.lines().next()
    }

    pub(crate) fn is_user(&self) -> bool {
        self.project(|m| m.role == "user", |v| v & USER != 0)
    }
    pub(crate) fn progress(&self) -> bool {
        self.project(
            |m| m.role == "assistant" && !m.content.trim().is_empty(),
            |v| v & PROGRESS != 0,
        )
    }
    pub(crate) fn body_len(&self) -> usize {
        self.project(|m| m.content.len(), |v| (v >> 8) as usize)
    }
    pub(crate) fn check_page(&self) -> Result<()> {
        self.value().map(|_| ())
    }
    #[cfg(all(test, windows))]
    pub(crate) fn pages_read(&self) -> usize {
        match &self.0 {
            Location::Stored(page, _) => {
                page.source.reads.load(std::sync::atomic::Ordering::Relaxed)
            }
            _ => 0,
        }
    }
}

impl Record<Turn> {
    pub(crate) fn work_interval(&self) -> Option<(i64, i64)> {
        match &self.0 {
            Location::Stored(page, i) => page.entry.work.get(i).copied(),
            Location::Memory(t, _) => {
                let end = t.reply_at.or(t.request_at)?;
                Some((t.request_at.unwrap_or(end).min(end), end))
            }
        }
    }

    pub(crate) fn has_step(&self) -> bool {
        self.project(|t| t.tool.is_some() || t.call.is_some(), |v| v & CALL != 0)
    }
    pub(crate) fn has_divider(&self) -> bool {
        self.project(
            |t| t.model_selection.is_some() || t.fallback_from.is_some(),
            |v| v & DIVIDER != 0,
        )
    }
}

impl<T: Element> Record<T> {
    fn value(&self) -> Result<&Arc<T>> {
        match &self.0 {
            Location::Memory(t, _) => Ok(t),
            Location::Stored(p, i) => T::fetch(p, *i),
        }
    }
}

impl<T: Element> std::ops::Deref for Record<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // Widgets require a borrowed value. A failed page latches the workspace
        // read error and makes serialization, model context and saving fail.
        match &self.0 {
            Location::Memory(t, _) => t,
            Location::Stored(p, i) => T::fetch(p, *i).unwrap_or_else(|_| T::unreadable()),
        }
    }
}
impl<T: Element> std::ops::DerefMut for Record<T> {
    fn deref_mut(&mut self) -> &mut T {
        if let Location::Stored(_, _) = &self.0 {
            self.0 = Location::Memory(
                self.value().unwrap_or_else(|_| T::unreadable()).clone(),
                u32::MAX,
            );
        }
        let Location::Memory(v, hint) = &mut self.0 else {
            unreachable!()
        };
        // A caller can change role, content or tool status through this borrow.
        *hint = u32::MAX;
        Arc::make_mut(v)
    }
}
impl<T: Element + PartialEq> PartialEq for Record<T> {
    fn eq(&self, other: &Self) -> bool {
        self.shares_storage(other) || **self == **other
    }
}
impl<T: Element + std::fmt::Debug> std::fmt::Debug for Record<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}
impl<T: Element + Serialize> Serialize for Record<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.value()
            .map_err(serde::ser::Error::custom)?
            .serialize(s)
    }
}
impl<'de, T: Element + Deserialize<'de>> Deserialize<'de> for Record<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        T::deserialize(d).map(Into::into)
    }
}

// Low byte is layout metadata. Remaining bits hold the UTF-8 byte count.
fn summary(m: &MessageData, t: Option<&Turn>, result: bool) -> u64 {
    let mut v = (m.content.len() as u64) << 8;
    if m.role == "user" {
        v |= USER;
    }
    if m.role == "assistant" {
        v |= ASSISTANT;
        if !m.content.trim().is_empty() {
            v |= PROGRESS;
        }
    }
    if let Some(t) = t {
        v |= t.layout();
    }
    if result {
        v |= RESULT;
    }
    v
}

#[derive(Deserialize)]
struct Body {
    messages: Vec<Arc<MessageData>>,
    turns: BTreeMap<u8, Arc<Turn>>,
}

#[derive(Serialize)]
struct BorrowedBody<'a> {
    messages: &'a [crate::ollama::Message],
    turns: BTreeMap<u8, &'a Record<Turn>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    span: Span,
    rows: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_line: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    work: BTreeMap<u8, (i64, i64)>,
}

pub struct Page {
    source: Arc<Source>,
    entry: Arc<Entry>,
    loaded: OnceLock<std::result::Result<Body, String>>,
}

/// Sequential scans can cover the entire library. Reuse resident messages,
/// but keep just one cold page in a private cache. Dropping the scan releases
/// that page without changing what the transcript keeps in memory.
#[derive(Default)]
pub(crate) struct MessageScan(Option<Page>);

impl MessageScan {
    pub(crate) fn read<'a>(
        &'a mut self,
        message: &'a Record<MessageData>,
    ) -> Result<&'a MessageData> {
        if let Location::Stored(page, row) = &message.0
            && page.loaded.get().is_none()
        {
            if self.0.as_ref().is_none_or(|prev| {
                !Arc::ptr_eq(&prev.entry, &page.entry) || !Arc::ptr_eq(&prev.source, &page.source)
            }) {
                self.0 = Some(Page {
                    source: page.source.clone(),
                    entry: page.entry.clone(),
                    loaded: OnceLock::new(),
                });
            }
            return MessageData::fetch(self.0.as_ref().unwrap(), *row).map(AsRef::as_ref);
        }
        message.value().map(AsRef::as_ref)
    }
}

impl Page {
    fn load(&self) -> Result<&Body> {
        self.loaded.get_or_init(||self.decode().map_err(|e|{
            let message=format!("A conversation page could not be read. Saving is paused. Reopen the workspace or restore a complete backup. {e:#}");
            let _=self.source.failure.0.set(message.clone());
            message
        })).as_ref().map_err(|msg|anyhow::anyhow!("{msg}"))
    }
    fn decode(&self) -> Result<Body> {
        #[cfg(test)]
        self.source
            .reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let body: Body = self.source.read(&self.entry.span, DATA)?;
        ensure!(
            body.messages.len() == self.entry.rows.len()
                && body
                    .turns
                    .keys()
                    .all(|&k| (k as usize) < body.messages.len()),
            "Invalid page size"
        );
        for (i, (m, &v)) in body.messages.iter().zip(&self.entry.rows).enumerate() {
            ensure!(
                summary(
                    m,
                    body.turns.get(&(i as u8)).map(AsRef::as_ref),
                    v & RESULT != 0
                ) == v,
                "Mismatched page index"
            );
        }
        Ok(body)
    }
}

// Spans in the encrypted parent pin the exact ciphertext, including its nonce.
// A failed write can leave an unreferenced tail, never a committed partial page.
#[derive(Clone, Serialize, Deserialize)]
struct Span {
    at: u64,
    size: u64,
    nonce: [u8; 12],
}

const DATA: &[u8] = b"Spindle conversation page v2";
const INDEX: &[u8] = b"Spindle conversation index v2";

struct Source {
    file: Mutex<File>,
    key: [u8; 32],
    end: u64,
    failure: ReadFailure,
    #[cfg(test)]
    reads: std::sync::atomic::AtomicUsize,
}

impl Source {
    fn read<T: serde::de::DeserializeOwned>(&self, span: &Span, tag: &[u8]) -> Result<T> {
        ensure!(
            span.size >= 28
                && span
                    .at
                    .checked_add(span.size)
                    .is_some_and(|end| end <= self.end),
            "Invalid conversation record bounds"
        );
        let mut data = vec![0; usize::try_from(span.size)?];
        {
            let mut file = self
                .file
                .lock()
                .map_err(|_| anyhow::anyhow!("Conversation reader unavailable"))?;
            file.seek(SeekFrom::Start(span.at))?;
            file.read_exact(&mut data)?;
        }
        ensure!(
            data.starts_with(&span.nonce),
            "Conversation record was replaced"
        );
        Ok(serde_json::from_slice(&vault::open(
            &self.key, tag, &data,
        )?)?)
    }
}

#[derive(Clone)]
struct Group {
    span: Span,
    pages: Vec<Arc<Entry>>,
}

#[derive(Clone)]
struct Snapshot {
    history: History,
    turns: Turns,
    results: ToolResults,
    groups: Arc<Vec<Group>>,
}
impl Snapshot {
    fn new(history: &History, thread: &ThreadInfo, groups: Arc<Vec<Group>>) -> Self {
        Self {
            history: history.clone(),
            turns: thread.turns.clone(),
            results: thread.tool_results.clone(),
            groups,
        }
    }

    fn same_page(&self, history: &History, thread: &ThreadInfo, start: usize, end: usize) -> bool {
        let range = start..end;
        self.history.len().min(start + ROWS) == end
            && (self.history.shares_storage(history) || {
                let old = self.history.page(range.clone());
                let new = history.page(range.clone());
                std::ptr::eq(old, new) || old.iter().zip(new).all(|(a, b)| a.shares_storage(b))
            })
            && (self.turns.shares_storage(&thread.turns) || {
                let mut old = self.turns.range(range.clone());
                thread.turns.range(range.clone()).all(|(i, t)| {
                    old.next()
                        .is_some_and(|(j, u)| i == j && u.shares_storage(t))
                }) && old.next().is_none()
            })
            && (self.results.shares_storage(&thread.tool_results)
                || self
                    .results
                    .range(range.clone())
                    .eq(thread.tool_results.range(range)))
    }
}
