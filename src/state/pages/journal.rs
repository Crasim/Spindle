use super::*;

const MANIFEST: &[u8] = b"Spindle session manifest v2";
const COMPACT_AFTER: u64 = 16 * 1024 * 1024;

#[cfg(all(test, windows))]
#[test]
fn compaction_reclaims_obsolete_pages_without_loading_old_readers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("session.json");
    let mut disk = Paged::new()?;
    let mut s = State::default();
    for i in 0..512 {
        s.history
            .push(crate::ollama::Message::new("user", format!("message {i}")));
    }
    disk.save(&path, &s)?;
    let (mut state, mut disk) = Paged::open(dir.path(), &fs::read(&path)?[MAGIC.len()..])?;
    let marker = state.history[0].clone();
    let old = disk.generation;
    // Allocate a sparse dead tail to exercise the production compaction threshold.
    disk.end += COMPACT_AFTER + 1;
    File::options()
        .write(true)
        .open(journal_path(dir.path(), &old))?
        .set_len(disk.end)?;
    state.history[511].content = "latest".into();
    disk.save(&path, &state)?;
    assert_ne!(disk.generation, old);
    assert!(disk.end < COMPACT_AFTER);
    assert_eq!(marker.pages_read(), 1);
    assert_eq!(marker.content, "message 0");
    let (new, _) = Paged::open(dir.path(), &fs::read(&path)?[MAGIC.len()..])?;
    assert_eq!(new.history[0].content, "message 0");
    assert_eq!(new.history[511].content, "latest");
    Ok(())
}

// The OS/passphrase vault protects the random session key once. All subsequent
// records use independent nonces and separate authenticated domains.
#[derive(Serialize, Deserialize)]
struct Manifest {
    state: State,
    generation: [u8; 16],
    end: u64,
    tables: BTreeMap<u64, Vec<Span>>,
}

fn journal_path(dir: &Path, id: &[u8; 16]) -> PathBuf {
    dir.join(format!("history-{}.pages", crate::sync::core::hex(id)))
}

fn unpack(bytes: &[u8]) -> Result<([u8; 32], Vec<u8>, Vec<u8>)> {
    let size = u32::from_le_bytes(
        bytes
            .get(..4)
            .context("Truncated session key")?
            .try_into()?,
    ) as usize;
    let (wrapped, sealed) = bytes[4..]
        .split_at_checked(size)
        .context("Truncated session key")?;
    let key: [u8; 32] = vault::local(wrapped, false)?.as_slice().try_into()?;
    let plain = vault::open(&key, MANIFEST, sealed)?;
    Ok((key, wrapped.to_vec(), plain))
}

pub(in crate::state) fn diagnostics(bytes: &[u8]) -> Result<crate::diagnostics::SavedDiagnostics> {
    #[derive(Deserialize)]
    struct Report {
        state: crate::diagnostics::SavedDiagnostics,
    }
    Ok(serde_json::from_slice::<Report>(&unpack(bytes)?.2)?.state)
}

pub(in crate::state) struct Paged {
    generation: [u8; 16],
    key: [u8; 32],
    wrapped: Vec<u8>,
    end: u64,
    live: u64,
    cache: BTreeMap<u64, Snapshot>,
    digest: Option<[u8; 32]>,
    #[cfg(test)]
    pub(in crate::state) interrupt: bool,
}

impl Paged {
    pub(in crate::state) fn new() -> Result<Self> {
        let key = vault::random()?;
        Ok(Self {
            generation: vault::random()?,
            wrapped: vault::local(&key, true)?,
            key,
            end: 0,
            live: 0,
            cache: Default::default(),
            digest: None,
            #[cfg(test)]
            interrupt: false,
        })
    }

    pub(in crate::state) fn open(dir: &Path, bytes: &[u8]) -> Result<(State, Self)> {
        let (key, wrapped, plain) = unpack(bytes)?;
        let digest = Some(crate::sync::core::sha256(&plain));
        let Manifest {
            mut state,
            generation,
            end,
            mut tables,
        } = serde_json::from_slice(&plain)?;
        let path = journal_path(dir, &generation);
        let meta = fs::symlink_metadata(&path)
            .context("Missing conversation journal. Restore the matching workspace files")?;
        ensure!(
            meta.is_file() && meta.len() >= end,
            "Conversation journal is truncated or invalid"
        );
        let source = Arc::new(Source {
            file: Mutex::new(File::open(&path)?),
            key,
            end,
            failure: state.storage_error.clone(),
            #[cfg(test)]
            reads: Default::default(),
        });
        let mut cache = BTreeMap::new();
        let mut restore = |id: u64, history: &mut History, thread: &mut ThreadInfo| -> Result<()> {
            let refs = tables.remove(&id).context("Missing chat index")?;
            let groups = load_index(&source, refs, history, thread)?;
            cache.insert(id, Snapshot::new(history, thread, Arc::new(groups)));
            Ok(())
        };
        restore(state.chat_id, &mut state.history, &mut state.thread)?;
        for (&id, c) in &mut state.chats {
            restore(id, &mut c.history, &mut c.thread)?;
        }
        ensure!(tables.is_empty(), "Unexpected chat index");
        if let Some(newest) = state.history.last() {
            newest.check_page()?;
        }
        let live = live_size(&cache);
        Ok((
            state,
            Self {
                generation,
                key,
                wrapped,
                end,
                live,
                cache,
                digest,
                #[cfg(test)]
                interrupt: false,
            },
        ))
    }

    // Only the locked session writer can publish. Old readers hold the original
    // file handle, so changing generations cannot invalidate a borrowed row.
    pub(in crate::state) fn save(&mut self, path: &Path, state: &State) -> Result<()> {
        state.storage_error.check()?;
        let dir = path.parent().context("Session directory missing")?;
        let compact = self.end.saturating_sub(self.live) > COMPACT_AFTER.max(self.live);
        let fresh = compact || self.digest.is_none();
        let generation = if fresh {
            vault::random()?
        } else {
            self.generation
        };
        let pages = journal_path(dir, &generation);
        let mut output = Output {
            path: &pages,
            key: &self.key,
            at: if fresh { 0 } else { self.end },
            file: None,
            fresh,
            copy: if compact {
                Some(File::open(journal_path(dir, &self.generation))?)
            } else {
                None
            },
        };
        let mut header = state.clone();
        let mut cache = BTreeMap::new();
        let mut tables = BTreeMap::new();
        let mut store = |id: u64, h: &mut History, t: &mut ThreadInfo| -> Result<()> {
            let old = self.cache.get(&id);
            let groups = output.update(h, t, old)?;
            ensure!(
                tables
                    .insert(id, groups.iter().map(|g| g.span.clone()).collect())
                    .is_none(),
                "Duplicate chat identifier"
            );
            cache.insert(id, Snapshot::new(h, t, groups));
            // Preserve pending turns and markers beyond the final saved message.
            t.turns = t
                .turns
                .range(h.len()..)
                .map(|(&i, t)| (i, t.clone()))
                .collect();
            t.tool_results = t.tool_results.range(h.len()..).copied().collect();
            *h = History::default();
            Ok(())
        };
        store(state.chat_id, &mut header.history, &mut header.thread)?;
        for (&id, c) in &mut header.chats {
            store(id, &mut c.history, &mut c.thread)?;
        }
        state.storage_error.check()?;
        let end = output.at;
        let plain = serde_json::to_vec(&Manifest {
            state: header,
            generation,
            end,
            tables,
        })?;
        let digest = crate::sync::core::sha256(&plain);
        if self.digest == Some(digest) {
            return Ok(());
        }
        if !fresh && output.file.is_none() {
            let meta = fs::symlink_metadata(&pages)?;
            ensure!(
                meta.is_file() && meta.len() >= end,
                "Conversation journal unavailable"
            );
        }
        let sealed = vault::seal(&self.key, MANIFEST, plain)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(MAGIC)?;
        tmp.write_all(&u32::try_from(self.wrapped.len())?.to_le_bytes())?;
        tmp.write_all(&self.wrapped)?;
        tmp.write_all(&sealed)?;
        tmp.as_file().sync_all()?;
        // A failed or interrupted commit leaves only unreachable bytes. The
        // previous manifest's exact end is the starting offset for the retry.
        output.flush()?;
        #[cfg(test)]
        if self.interrupt {
            anyhow::bail!("Injected interruption before manifest publication");
        }
        tmp.persist(path)?;
        output.fresh = false;
        drop(output);
        let old = self.generation;
        self.generation = generation;
        self.end = end;
        self.live = live_size(&cache);
        self.cache = cache;
        self.digest = Some(digest);
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        if compact {
            let _ = fs::remove_file(journal_path(dir, &old));
        }
        Ok(())
    }
}

fn live_size(cache: &BTreeMap<u64, Snapshot>) -> u64 {
    cache
        .values()
        .flat_map(|s| s.groups.iter())
        .map(|g| g.span.size + g.pages.iter().map(|p| p.span.size).sum::<u64>())
        .sum()
}

fn load_index(
    source: &Arc<Source>,
    refs: Vec<Span>,
    history: &mut History,
    thread: &mut ThreadInfo,
) -> Result<Vec<Group>> {
    ensure!(
        history.is_empty(),
        "Unexpected inline rows in paged history"
    );
    let mut groups = Vec::with_capacity(refs.len());
    let mut messages = crate::state::segments::Messages::default();
    let mut turns = Vec::new();
    let mut results = Vec::new();
    for span in refs {
        let pages: Vec<Arc<Entry>> = source.read(&span, INDEX)?;
        ensure!(
            !pages.is_empty() && pages.len() <= GROUP && messages.len() % (ROWS * GROUP) == 0,
            "Invalid conversation block"
        );
        for entry in &pages {
            ensure!(
                !entry.rows.is_empty() && entry.rows.len() <= ROWS && messages.len() % ROWS == 0,
                "Invalid conversation page"
            );
            ensure!(
                entry.span.size >= 28
                    && entry
                        .span
                        .at
                        .checked_add(entry.span.size)
                        .is_some_and(|end| end <= source.end),
                "Conversation page outside journal"
            );
            let page = Arc::new(Page {
                source: source.clone(),
                entry: entry.clone(),
                loaded: OnceLock::new(),
            });
            let mut rows = Vec::with_capacity(entry.rows.len());
            for (offset, &v) in entry.rows.iter().enumerate() {
                let i = messages.len() + offset;
                if v & TURN != 0 {
                    turns.push((i, Record(Location::Stored(page.clone(), offset as u8))));
                }
                if v & RESULT != 0 {
                    results.push(i);
                }
                rows.push(Record(Location::Stored(page.clone(), offset as u8)));
            }
            messages.append_page(rows);
        }
        groups.push(Group { span, pages });
    }
    ensure!(
        thread.turns.keys().all(|&i| i >= messages.len())
            && thread.tool_results.iter().all(|&i| i >= messages.len()),
        "Overlapping conversation index"
    );
    *history = messages.into();
    turns.extend(std::mem::take(&mut thread.turns));
    results.extend(std::mem::take(&mut thread.tool_results));
    thread.turns = turns.into_iter().collect();
    thread.tool_results = results.into_iter().collect();
    Ok(groups)
}

struct Output<'a> {
    path: &'a Path,
    key: &'a [u8; 32],
    file: Option<std::io::BufWriter<File>>,
    at: u64,
    fresh: bool,
    copy: Option<File>,
}

impl Drop for Output<'_> {
    fn drop(&mut self) {
        if self.fresh && self.file.take().is_some() {
            let _ = fs::remove_file(self.path);
        }
    }
}

impl Output<'_> {
    fn file(&mut self) -> Result<&mut std::io::BufWriter<File>> {
        if self.file.is_none() {
            let file = if self.fresh {
                File::options()
                    .write(true)
                    .create_new(true)
                    .open(self.path)?
            } else {
                let meta = fs::symlink_metadata(self.path)?;
                ensure!(
                    meta.is_file() && meta.len() >= self.at,
                    "Conversation journal unavailable"
                );
                let mut f = File::options().write(true).open(self.path)?;
                f.seek(SeekFrom::Start(self.at))?;
                f
            };
            self.file = Some(std::io::BufWriter::new(file));
        }
        Ok(self.file.as_mut().unwrap())
    }

    fn flush(&mut self) -> Result<()> {
        if self.file.is_none() && !self.fresh {
            return Ok(());
        }
        let f = self.file()?;
        f.flush()?;
        f.get_ref().sync_all()?;
        #[cfg(unix)]
        if self.fresh {
            File::open(self.path.parent().unwrap())?.sync_all()?;
        }
        Ok(())
    }

    fn append(&mut self, tag: &[u8], body: &impl Serialize) -> Result<Span> {
        let bytes = vault::seal(self.key, tag, serde_json::to_vec(body)?)?;
        let span = Span {
            at: self.at,
            size: bytes.len() as u64,
            nonce: bytes[..12].try_into()?,
        };
        self.file()?.write_all(&bytes)?;
        self.at += span.size;
        Ok(span)
    }

    // Compact one authenticated record at a time without populating any
    // reader caches or retaining the entire decoded transcript in memory.
    fn copy_page(&mut self, entry: &Arc<Entry>) -> Result<Arc<Entry>> {
        let Some(from) = self.copy.as_mut() else {
            return Ok(entry.clone());
        };
        let mut sealed = vec![0; usize::try_from(entry.span.size)?];
        from.seek(SeekFrom::Start(entry.span.at))?;
        from.read_exact(&mut sealed)?;
        ensure!(
            sealed.starts_with(&entry.span.nonce),
            "Conversation record was replaced"
        );
        vault::open(self.key, DATA, &sealed)?;
        let mut next = (**entry).clone();
        next.span.at = self.at;
        self.file()?.write_all(&sealed)?;
        self.at += next.span.size;
        Ok(Arc::new(next))
    }

    fn update(
        &mut self,
        h: &History,
        t: &ThreadInfo,
        old: Option<&Snapshot>,
    ) -> Result<Arc<Vec<Group>>> {
        let compact = self.copy.is_some();
        if !compact
            && let Some(prev) = old
            && h.shares_storage(&prev.history)
            && t.turns.shares_storage(&prev.turns)
            && t.tool_results.shares_storage(&prev.results)
        {
            return Ok(prev.groups.clone());
        }
        let prefix = old.map_or(0, |s| {
            h.unchanged_before(&s.history)
                .min(t.turns.unchanged_before(&s.turns))
                .min(t.tool_results.unchanged_before(&s.results))
                .min(s.history.len())
        });
        let mut groups = Vec::new();
        for (g, base) in (0..h.len()).step_by(GROUP * ROWS).enumerate() {
            let prev = old.and_then(|s| s.groups.get(g));
            let limit = h.len().min(base + GROUP * ROWS);
            if !compact
                && limit <= prefix
                && limit == base + GROUP * ROWS
                && let Some(prev) = prev
            {
                groups.push(prev.clone());
                continue;
            }
            let mut changed =
                compact || prev.is_none_or(|p| p.pages.len() != (limit - base).div_ceil(ROWS));
            let mut pages = Vec::new();
            for (p, start) in (base..limit).step_by(ROWS).enumerate() {
                let end = limit.min(start + ROWS);
                if let Some(entry) = prev.and_then(|group| group.pages.get(p))
                    && ((end <= prefix && end == start + ROWS)
                        || old.unwrap().same_page(h, t, start, end))
                {
                    pages.push(self.copy_page(entry)?);
                    continue;
                }
                changed = true;
                let rows = (start..end)
                    .map(|i| summary(&h[i], t.turns.get(&i), t.tool_results.contains(&i)))
                    .collect();
                let turns: BTreeMap<_, _> = t
                    .turns
                    .range(start..end)
                    .map(|(&i, t)| ((i - start) as u8, t))
                    .collect();
                // The wide summary panel can find the current work interval
                // without decoding older sessions. Bound the untitled-chat label.
                let first_line = (start == 0)
                    .then(|| h[0].first_line())
                    .flatten()
                    .filter(|line| line.len() <= 4096)
                    .map(str::to_owned);
                let work = turns
                    .iter()
                    .filter_map(|(&i, t)| t.work_interval().map(|span| (i, span)))
                    .collect();
                let span = self.append(
                    DATA,
                    &BorrowedBody {
                        messages: h.page(start..end),
                        turns,
                    },
                )?;
                pages.push(Arc::new(Entry {
                    span,
                    rows,
                    first_line,
                    work,
                }));
            }
            let span = if changed {
                self.append(INDEX, &pages)?
            } else {
                prev.unwrap().span.clone()
            };
            groups.push(Group { span, pages });
        }
        Ok(Arc::new(groups))
    }
}
