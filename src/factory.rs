//! Device-local reset. There is deliberately no chat, CLI, MCP or sync command.
//! The UI requests it on shutdown. Never synthesize deletes for a peer.
use crate::state::{State, Store};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

pub(crate) struct Device {
    sessions: PathBuf,
    app: PathBuf,
    data: PathBuf,
}

fn plain(path: &Path) -> Result<bool> {
    let m = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        !m.is_symlink() && (m.is_dir() || m.is_file()),
        "Refusing linked or special storage at {}",
        path.display()
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            m.file_attributes() & 0x400 == 0,
            "Refusing redirected storage at {}",
            path.display()
        );
    }
    Ok(true)
}

impl Device {
    // Serialize opening a new workspace with enumeration and reset. Running
    // owners additionally hold their per-session lock for their whole lifetime.
    pub(crate) fn gate(&self) -> Result<File> {
        fs::create_dir_all(&self.sessions)?;
        let path = self.sessions.join("device-change.lock");
        plain(&path)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        crate::state::lock_file(&lock)?;
        Ok(lock)
    }

    pub(crate) fn local() -> Result<Self> {
        Ok(Self {
            sessions: crate::state::workspace_storage()?,
            app: crate::state::data_dir()?.join("Spindle"),
            data: crate::runtime::data_dir(),
        })
    }

    fn spaces(&self) -> Result<Vec<PathBuf>> {
        let mut folders = Vec::new();
        if plain(&self.sessions)? {
            for entry in fs::read_dir(&self.sessions)? {
                let entry = entry?;
                let name = entry.file_name();
                if !name
                    .to_str()
                    .is_some_and(|n| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    continue;
                }
                let p = entry.path();
                if plain(&p)? && p.is_dir() && plain(&p.join("session.lock"))? {
                    folders.push(p);
                }
            }
        }
        folders.sort();
        Ok(folders)
    }

    pub(crate) fn count(&self) -> Result<usize> {
        self.check_location()?;
        Ok(self.spaces()?.len())
    }

    fn check_location(&self) -> Result<()> {
        // SPINDLE_DATA_DIR can point anywhere, even a user's home directory.
        // Never mistake a generic work/ or notes/ folder for private app data.
        ensure!(
            self.data
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("spindle"))
                && self.data.is_absolute(),
            "Factory reset requires a dedicated Spindle data folder. Check SPINDLE_DATA_DIR."
        );
        for path in [&self.data, &self.app, &self.sessions] {
            plain(path)?;
        }
        Ok(())
    }

    // Fixed names only. Never remove the base data directory, the workspace
    // itself, the installed executable, third-party vaults or project files.
    fn targets(&self, spaces: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let mut paths = vec![
            self.sessions.join("projects.json"),
            self.app.join("accounts"),
        ];
        for dir in spaces {
            for e in fs::read_dir(dir)? {
                let e = e?;
                let name = e.file_name();
                let Some(n) = name.to_str() else { continue };
                let page = n
                    .strip_prefix("history-")
                    .and_then(|n| n.strip_suffix(".pages"))
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_hexdigit()));
                if page || matches!(n, "session.json" | "incoming-threads" | "window-mode") {
                    paths.push(e.path());
                }
            }
        }
        if self.app != self.data {
            paths.push(self.data.join("accounts"));
        }
        for name in [
            "sync",
            "item-shares",
            "connectors",
            "connector-apps.json",
            "credentials",
            "notes",
            "note-activity.json",
            "story-scenes",
            "bobbin-avatars",
            "work",
            "builds",
            "checkpoints",
            "screens",
            "file-history",
            "peer-port",
            "browser-link/native-v2/clients",
            "browser-link/native-v2/lookup",
            "browser-link/native-v2/offers",
        ] {
            paths.push(self.data.join(name));
        }
        Ok(paths)
    }

    pub(crate) fn check_export(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .context("Choose a file in a separate folder")?
            .canonicalize()?;
        for root in [&self.sessions, &self.app, &self.data] {
            if root.exists() {
                ensure!(
                    !parent.starts_with(root.canonicalize()?),
                    "Save the export outside Spindle's app data folders"
                );
            }
        }
        Ok(())
    }

    // Called only when the engine's final save succeeded and its writer has
    // released the session. Acquire every other workspace before moving data.
    pub(crate) fn reset(&self, expected: usize) -> Result<()> {
        self.check_location()?;
        let _gate = self.gate()?;
        let spaces = self.spaces()?;
        ensure!(
            spaces.len() == expected,
            "The workspace list changed. Reopen Spindle and review the reset again."
        );
        let mut locks = Vec::new();
        for dir in &spaces {
            let file = File::options().write(true).open(dir.join("session.lock"))?;
            crate::state::try_lock(&file)
                .context("Close all other Spindle windows and services before resetting")?;
            locks.push(file);
        }
        let mut protected = vec![
            std::env::current_dir()?.canonicalize()?,
            std::env::current_exe()?.canonicalize()?,
        ];
        let registry = self.sessions.join("projects.json");
        let vault = self.data.join("connectors/obsidian-vault.json");
        if plain(&self.data.join("connectors"))? && plain(&vault)? {
            let path: PathBuf = serde_json::from_slice(&fs::read(&vault)?)?;
            protected.push(path.canonicalize().unwrap_or(path));
        }
        if plain(&registry)? {
            let projects: Vec<crate::projects::Project> =
                serde_json::from_slice(&fs::read(registry)?)?;
            protected.extend(
                projects
                    .into_iter()
                    .map(|p| p.path.canonicalize().unwrap_or(p.path)),
            );
        }
        let mut targets = Vec::new();
        for root in [
            &self.app,
            &self.data,
            &self.data.join("browser-link"),
            &self.data.join("browser-link/native-v2"),
        ] {
            plain(root)?;
        }
        for file in self.targets(&spaces)? {
            if !plain(&file)? {
                continue;
            }
            let dest = file.canonicalize()?;
            ensure!(
                !protected.iter().any(|p| p.starts_with(&dest)),
                "A workspace or project is inside {}. Move it out before resetting.",
                file.display()
            );
            targets.push(file);
        }
        // The app's own Windows Credential Manager entries live outside the
        // directories we stage. Access only references in local sessions.
        #[cfg(all(windows, not(test)))]
        let accounts = spaces
            .iter()
            .filter(|dir| dir.join("session.json").is_file())
            .map(|dir| Store::read_snapshot(dir).map(|s| (s.preferences.ollama, s.providers)))
            .collect::<Result<Vec<_>>>()?;
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        // A staging folder per parent keeps each rename on its original volume.
        // Roll back earlier moves on a sharing violation, e.g. a locked account.
        let mut bins = std::collections::BTreeMap::new();
        let stage = (|| -> Result<()> {
            for path in targets {
                let parent = path.parent().unwrap();
                if !bins.contains_key(parent) {
                    let dir = tempfile::Builder::new()
                        .prefix(".spindle-reset-")
                        .tempdir_in(parent)?;
                    bins.insert(parent.to_owned(), dir.keep());
                }
                let to = bins[parent].join(path.file_name().unwrap());
                fs::rename(&path, &to)
                    .with_context(|| format!("Close files using {}", path.display()))?;
                moved.push((path, to));
            }
            #[cfg(all(windows, not(test)))]
            for (address, providers) in accounts {
                for provider in providers {
                    provider.forget_key()?;
                }
                crate::ollama::forget_local_key(&address)?;
            }
            Ok(())
        })();
        if let Err(e) = stage {
            for (from, to) in moved.iter().rev() {
                fs::rename(to, from).with_context(|| {
                    format!("Could not restore {} from {}", from.display(), to.display())
                })?;
            }
            for dir in bins.values() {
                let _ = fs::remove_dir(dir);
            }
            return Err(e);
        }
        for dir in bins.values() {
            fs::remove_dir_all(dir)
                .with_context(|| format!("Reset applied, but could not clear {}", dir.display()))?;
        }
        Ok(())
    }
}

// Each file is independently importable. Never split a chat between files.
#[derive(Default)]
struct Parts(Vec<Vec<u8>>);
impl Parts {
    fn push(&mut self, item: serde_json::Value, limit: usize) -> Result<()> {
        let start = br#"{"format":"spindle-data-v1","items":["#;
        let value = serde_json::to_vec(&item)?;
        ensure!(
            start.len() + value.len() + 2 <= limit,
            "A single conversation is larger than the import limit. Export it separately before resetting."
        );
        if self
            .0
            .last()
            .is_none_or(|p| p.len() + value.len() + 3 > limit)
        {
            self.0.push(start.to_vec());
        }
        let part = self.0.last_mut().unwrap();
        if part.len() > start.len() {
            part.push(b',');
        }
        part.extend_from_slice(&value);
        Ok(())
    }
    fn finish(mut self) -> Vec<Vec<u8>> {
        for part in &mut self.0 {
            part.extend_from_slice(b"]}");
        }
        self.0
    }
}
impl Device {
    /// Read only the libraries requested by the user. A notes-only export
    /// should work even if another workspace is unreadable.
    fn each_note(&self, mut visit: impl FnMut(&Path, String) -> Result<()>) -> Result<usize> {
        let folder = self.data.join("notes");
        if !plain(&folder)? {
            return Ok(0);
        }
        let root = folder.canonicalize()?;
        let paths = crate::notebook::list(&root)?;
        for path in &paths {
            visit(path, crate::notebook::read(&root, path)?)?;
        }
        Ok(paths.len())
    }

    pub(crate) fn markdown_zip(&self) -> Result<(Vec<Vec<u8>>, usize, usize)> {
        use std::io::{Cursor, Write};
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut total = 0u64;
        let mut entries = 0usize;
        let count = self.each_note(|path, text| {
            let name = path.to_str().context("Note name is not valid UTF-8")?;
            #[cfg(not(windows))]
            ensure!(!name.contains('\\'), "Rename the note containing a backslash first");
            total += text.len() as u64;
            entries += 1;
            ensure!(total <= crate::conversation_import::MAX_BYTES && entries <= crate::conversation_import::MAX_MARKDOWN_FILES,
                "This notebook is too large for one ZIP. Choose Notes only (JSON) to split the export.");
            zip.start_file(format!("notes/{}",name.replace('\\',"/")), options)?;
            zip.write_all(text.as_bytes())?;
            Ok(())
        })?;
        ensure!(count > 0, "No saved Spindle notes to export");
        let bytes = zip.finish()?.into_inner();
        ensure!(
            bytes.len() as u64 <= crate::conversation_import::MAX_BYTES,
            "ZIP exceeds 64 MiB. Choose Notes only (JSON) instead."
        );
        Ok((vec![bytes], 0, count))
    }

    pub(crate) fn export(
        &self,
        conversations: Option<(&Path, &State)>,
        include_notes: bool,
    ) -> Result<(Vec<Vec<u8>>, usize, usize)> {
        let mut parts = Parts::default();
        let mut chats = 0;
        let mut write = |dir: &Path, s: &State| -> Result<()> {
            let owner = dir.file_name().unwrap().to_string_lossy();
            for id in std::iter::once(s.chat_id).chain(s.chats.keys().copied()) {
                let (thread, history) = s.thread_data(id).unwrap();
                let mut lines = Vec::new();
                for (i, m) in history.iter().enumerate() {
                    m.check_page()?;
                    if !matches!(m.role.as_str(), "user" | "assistant")
                        || thread.tool_results.contains(&i)
                        || m.content.trim().is_empty()
                    {
                        continue;
                    }
                    let mut line = serde_json::json!({"role":m.role,"content":m.content});
                    if let Some(turn) = thread.turns.get(&i) {
                        line["model"] = serde_json::json!(turn.model);
                        line["timestamp"] = serde_json::json!(turn.reply_at);
                    } else if m.role == "user"
                        && let Some(turn) = thread.turns.get(&(i + 1))
                    {
                        line["timestamp"] = serde_json::json!(turn.request_at);
                    }
                    lines.push(line);
                }
                if !lines.iter().any(|l| l["role"] == "user") {
                    continue;
                }
                parts.push(
                    serde_json::json!({
                        "id":format!("spindle-{owner}-{id}"),"title":thread.label(history),
                        "archived":thread.archived,"pinned":thread.pinned,"messages":lines,
                    }),
                    crate::conversation_import::MAX_BYTES as usize,
                )?;
                chats += 1;
            }
            Ok(())
        };
        if let Some((current, state)) = conversations {
            write(current, state)?;
            for dir in self.spaces()? {
                if dir != current && plain(&dir.join("session.json"))? {
                    write(
                        &dir,
                        &Store::read_snapshot(&dir)
                            .context("Read another local workspace for export")?,
                    )?;
                }
            }
        }
        let notes = if include_notes {
            self.each_note(|path, text| {
                let title = path.file_stem().unwrap_or_default().to_string_lossy();
                parts.push(
                    serde_json::json!({"title":title,"data":{"content":text}}),
                    crate::conversation_import::MAX_BYTES as usize,
                )
            })?
        } else {
            0
        };
        ensure!(chats + notes > 0, "No conversations or notes to export");
        Ok((parts.finish(), chats, notes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::Message;

    fn device(dir: &Path) -> Result<Device> {
        let app = dir.join("Spindle");
        let sessions = app.join("state");
        fs::create_dir_all(&sessions)?;
        Ok(Device {
            data: app.clone(),
            app,
            sessions,
        })
    }

    #[test]
    fn export_parts_are_bounded_and_independently_readable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut out = Parts::default();
        for i in 0..100 {
            out.push(serde_json::json!({"id":i.to_string(),"title":"Some title","messages":[{"role":"user","content":"Hello"}]}),500)?;
        }
        let parts = out.finish();
        assert!(parts.len() > 1);
        let path = tmp.path().join("part.json");
        let mut origins = std::collections::BTreeSet::new();
        for part in parts {
            assert!(part.len() <= 500);
            fs::write(&path, part)?;
            for chat in crate::conversation_import::load_batch(&path)?.chats {
                let origin = chat.thread.imported_from.unwrap();
                assert!(origin.starts_with("spindle-export:"));
                origins.insert(origin);
            }
        }
        assert_eq!(origins.len(), 100);
        Ok(())
    }

    #[test]
    fn separate_exports_exclude_unselected_content_and_restore_blank_notes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let d = device(tmp.path())?;
        fs::create_dir_all(d.data.join("notes/subfolder"))?;
        fs::write(d.data.join("notes/subfolder/Idea.md"), "notes-only")?;
        fs::write(d.data.join("notes/Blank.md"), "")?;
        fs::write(d.data.join("notes/other.txt"), "unrelated")?;
        let mut state = State::default();
        state.history.push(Message::new("user", "chat-only"));
        let (parts, c, n) = d.export(Some((tmp.path(), &state)), false)?;
        assert_eq!((c, n), (1, 0));
        assert!(!String::from_utf8_lossy(&parts[0]).contains("notes-only"));
        for (file, (parts, c, n)) in [
            ("only.json", d.export(None, true)?),
            ("only.zip", d.markdown_zip()?),
        ] {
            assert_eq!((c, n), (0, 2));
            let path = tmp.path().join(file);
            fs::write(&path, &parts[0])?;
            let mut batch = crate::conversation_import::load_batch(&path)?;
            assert!(batch.chats.is_empty());
            batch.notes.sort();
            assert_eq!(
                batch.notes,
                vec![
                    ("Blank".into(), String::new()),
                    ("Idea".into(), "notes-only".into())
                ]
            );
        }
        Ok(())
    }

    #[test]
    fn notes_zip_and_android_picker_reject_unsafe_paths() -> Result<()> {
        use crate::conversation_import::{android_file, load_batch};
        use std::io::Write;
        assert_eq!(
            android_file("chat-import-12.md\nField day.md")?,
            ("chat-import-12.md", "Field day".to_owned())
        );
        assert_eq!(
            android_file("chat-import-1.tmp")?,
            ("chat-import-1.tmp", String::new())
        );
        assert!(android_file("chat-import-../bad.md").is_err());
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("bad.zip");
        for name in [
            "notes/../outside.md",
            "notes/hidden.exe",
            "notes/..\\file.md",
            "other.md",
            "notes/oversized.md",
        ] {
            let mut zip = zip::ZipWriter::new(File::create(&path)?);
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            if name.contains("oversized") {
                zip.write_all(&vec![b'x'; 1024 * 1024 + 1])?;
            }
            drop(zip.finish()?);
            assert!(load_batch(&path).is_err(), "{name}");
        }
        Ok(())
    }

    // Optional local compatibility test. The first path is a chat JSON,
    // followed by zero or more exported .md notes. Never reset the caller's
    // workspace, read live credentials or log any of the exported text.
    #[cfg(not(target_os = "android"))]
    #[test]
    #[ignore = "requires local files in SPINDLE_TEST_OPEN_WEBUI"]
    fn local_open_webui_export_reset_restore() -> Result<()> {
        use crate::conversation_import::load_batch;
        let files =
            std::env::var_os("SPINDLE_TEST_OPEN_WEBUI").context("Supply local export paths")?;
        let mut files = std::env::split_paths(&files);
        let file = files.next().context("Supply the chat export first")?;
        let tmp = tempfile::tempdir()?;
        let d = device(tmp.path())?;
        let here = d.sessions.join("123456789abcdef0");
        let (store, mut state) = Store::open_directory(&here)?;
        let batch = load_batch(&file)?;
        let inventory = crate::migration::inspect(&[("open-webui".into(), file)], false)?;
        assert_eq!(inventory.groups.len(), batch.chats.len());
        assert_eq!(batch.skipped, 0);
        let chats = batch.chats.len();
        let mut messages = 0;
        for (c, g) in batch.chats.into_iter().zip(&inventory.groups) {
            let rows = &g.chats[0].messages;
            assert_eq!(c.history.len(), rows.len());
            assert!(
                c.history
                    .iter()
                    .zip(rows)
                    .all(|(m, l)| m.role == l.role && m.content == l.content)
            );
            messages += rows.len();
            state.serial += 1;
            state.chats.insert(state.serial, c);
        }
        let folder = d.data.join("notes");
        fs::create_dir_all(&folder)?;
        let mut sources = Vec::new();
        for path in files {
            let mut b = load_batch(&path)?;
            assert_eq!(b.notes.len(), 1);
            let (title, text) = b.notes.pop().unwrap();
            assert!(crate::conversation_import::save_note(
                &folder.canonicalize()?,
                &title,
                &text
            )?);
            sources.push(text);
        }
        // Check bodies against the downloads, then compare titles against
        // the actual portable names chosen by Spindle's note importer.
        let root = folder.canonicalize()?;
        let mut notes = Vec::new();
        for path in crate::notebook::list(&root)? {
            notes.push((
                path.file_stem().unwrap().to_string_lossy().into_owned(),
                crate::notebook::read(&root, &path)?,
            ));
        }
        sources.sort();
        let mut bodies: Vec<_> = notes.iter().map(|(_, text)| text.clone()).collect();
        bodies.sort();
        assert!(bodies == sources, "Changed Markdown");
        notes.sort();
        store.save(&state)?;
        drop((store, state));
        let (store, state) = Store::open_directory(&here)?;
        let mut backups = Vec::new();
        let expected = notes.len();
        for (name, kind, counts) in [
            (
                "both.json",
                d.export(Some((&here, &state)), true)?,
                (chats, expected),
            ),
            (
                "chats.json",
                d.export(Some((&here, &state)), false)?,
                (chats, 0),
            ),
        ] {
            backups.push((name, kind, counts));
        }
        if expected != 0 {
            backups.push(("notes.json", d.export(None, true)?, (0, expected)));
            backups.push(("notes.zip", d.markdown_zip()?, (0, expected)));
        }
        drop((state, store));
        let mut exported = Vec::new();
        for (name, (parts, c, n), counts) in backups {
            assert_eq!((c, n), counts);
            let mut paths = Vec::new();
            for (i, bytes) in parts.into_iter().enumerate() {
                let path = tmp.path().join(format!("{i}-{name}"));
                d.check_export(&path)?;
                fs::write(&path, bytes)?;
                paths.push(path);
            }
            exported.push((paths, c, n));
        }
        d.reset(1)?;
        assert!(!folder.exists());
        let (store, mut clean) = Store::open_directory(&here)?;
        assert!(clean.chats.is_empty() && clean.history.is_empty());
        for (i, (paths, c, n)) in exported.into_iter().enumerate() {
            let mut restored = Vec::new();
            let mut texts = Vec::new();
            for path in paths {
                let b = load_batch(&path)?;
                assert_eq!(b.skipped, 0);
                restored.extend(b.chats);
                texts.extend(b.notes);
            }
            assert_eq!((restored.len(), texts.len()), (c, n));
            texts.sort();
            assert!(n == 0 || texts == notes, "Changed note text or title");
            for (r, g) in restored.into_iter().zip(&inventory.groups) {
                let original = &g.chats[0];
                assert_eq!(r.history.len(), original.messages.len());
                assert!(
                    r.history
                        .iter()
                        .zip(&original.messages)
                        .all(|(m, l)| m.role == l.role && m.content == l.content),
                    "Changed chat text or role"
                );
                assert!(r.thread.title == original.title, "Changed chat title");
                if i == 0 {
                    clean.serial += 1;
                    clean.chats.insert(clean.serial, r);
                }
            }
            if i == 0 {
                fs::create_dir_all(&folder)?;
                for (title, text) in texts {
                    assert!(crate::conversation_import::save_note(
                        &folder.canonicalize()?,
                        &title,
                        &text
                    )?);
                }
            }
        }
        store.save(&clean)?;
        drop((store, clean));
        let (_store, reopened) = Store::open_directory(&here)?;
        assert_eq!(reopened.chats.len(), chats);
        assert_eq!(crate::notebook::list(&folder)?.len(), expected);
        println!(
            "Verified {chats} chats, {messages} messages, {expected} notes through preview, reopen, export, reset and restore"
        );
        Ok(())
    }

    #[test]
    fn factory_reset_is_local_and_export_can_be_imported() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let d = device(tmp.path())?;
        let other = tmp.path().join("other-device");
        fs::create_dir_all(&other)?;
        let peer = device(&other)?;
        let project = tmp.path().join("project");
        fs::create_dir_all(&project)?;
        fs::write(project.join("work.md"), "keep")?;
        fs::write(d.app.join("spindle.exe"), "keep")?;
        fs::write(d.app.join("unrelated"), "keep")?;
        for dir in [
            "notes",
            "accounts",
            "sync",
            "connectors",
            "credentials",
            "work",
        ] {
            fs::create_dir_all(d.data.join(dir))?;
        }
        fs::write(d.data.join("notes/Trip.md"), "Notebook text")?;
        fs::write(d.data.join("accounts/key.bin"), "private fixture")?;
        fs::write(d.data.join("sync/local"), "local replica")?;
        fs::write(peer.data.join("remote"), "remote copy")?;
        fs::write(d.sessions.join("projects.json"), "[]")?;
        let here = d.sessions.join("0123456789abcdef");
        let second = d.sessions.join("0123456789abcdee");
        let mut snapshot = State::default();
        for (i, folder) in [&here, &second].into_iter().enumerate() {
            let (store, mut s) = Store::open_directory(folder)?;
            s.history
                .push(Message::new("user", format!("User question {i}")));
            s.history.push(Message::new("assistant", "Answer"));
            s.thread.title = format!("Test {i}");
            s.preferences.ollama = "http://private.invalid".into();
            s.thread.pinned = true;
            s.skills.insert("private".into(), "private fixture".into());
            store.save(&s)?;
            if i == 0 {
                snapshot = s;
            }
        }
        assert_eq!(d.count()?, 2);
        let (parts, c, n) = d.export(Some((&here, &snapshot)), true)?;
        assert_eq!(parts.len(), 1);
        let bytes = &parts[0];
        assert_eq!((c, n), (2, 1));
        assert!(!String::from_utf8_lossy(bytes).contains("private"));
        let path = tmp.path().join("portable.json");
        d.check_export(&path)?;
        assert!(d.check_export(&d.data.join("notes/bad.json")).is_err());
        fs::write(&path, &bytes)?;
        let lock = Store::open_directory(&second)?.0;
        assert!(d.reset(2).is_err());
        assert!(here.join("session.json").exists() && d.app.join("accounts/key.bin").exists());
        drop(lock);
        assert!(d.reset(1).is_err());
        d.reset(2)?;
        for f in [
            "accounts",
            "sync",
            "notes",
            "credentials",
            "connectors",
            "work",
            "state/projects.json",
        ] {
            assert!(!d.app.join(f).exists(), "{f}");
        }
        for folder in [&here, &second] {
            assert!(!folder.join("session.json").exists());
            assert!(
                !fs::read_dir(folder)?.any(|e| e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".pages"))
            );
            let (_store, s) = Store::open_directory(folder)?;
            assert!(
                s.history.is_empty()
                    && s.chats.is_empty()
                    && s.skills.is_empty()
                    && s.space.is_none()
            );
            assert_ne!(s.preferences.ollama, "http://private.invalid");
        }
        assert!(
            project.join("work.md").exists()
                && d.app.join("spindle.exe").exists()
                && d.app.join("unrelated").exists()
        );
        assert_eq!(fs::read_to_string(peer.data.join("remote"))?, "remote copy");
        let restored = crate::conversation_import::load_batch(&path)?;
        assert_eq!(restored.chats.len(), 2);
        assert!(
            restored
                .chats
                .iter()
                .all(|c| c.thread.pinned && c.history[1].content == "Answer")
        );
        assert_eq!(
            restored.notes,
            vec![("Trip".to_owned(), "Notebook text".to_owned())]
        );
        Ok(())
    }
}
