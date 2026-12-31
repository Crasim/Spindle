//! Device-only reading state. Never edit Markdown or copy vault paths into preferences.
use super::{Duration, Instant, Library, Path, PathBuf, SystemTime, egui, mpsc, notebook};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

type Stamp = (SystemTime, u64);

#[derive(Default, Serialize, Deserialize)]
struct Mark {
    pinned: bool,
    unread: bool,
    seen: Option<Stamp>,
}

#[derive(Default, Serialize, Deserialize)]
struct Ledger {
    // One baseline per library avoids a write for every existing file in a large vault.
    baseline: BTreeMap<String, SystemTime>,
    marks: BTreeMap<String, Mark>,
}

fn key(library: Library, root: &Path, path: &Path) -> String {
    use ring::digest::{Context, SHA256};
    let mut hash = Context::new(&SHA256);
    hash.update(library.label().as_bytes());
    if library == Library::Obsidian {
        hash.update(root.as_os_str().as_encoded_bytes());
    }
    hash.update(&[0]);
    hash.update(path.as_os_str().as_encoded_bytes());
    crate::sync::core::hex(hash.finish().as_ref())
}

#[derive(Clone)]
pub(in crate::desktop) struct Item {
    pub library: Library,
    pub root: Arc<PathBuf>,
    pub path: PathBuf,
    pub stamp: Stamp,
    pub pinned: bool,
    pub unread: bool,
}

struct Folder {
    id: String,
    notes: Vec<(String, Item)>,
}

#[derive(Default)]
struct Scan {
    folders: Vec<Folder>,
    errors: Vec<String>,
}

impl Scan {
    fn collect() -> Self {
        let mut scan = Self::default();
        for library in [Library::Spindle, Library::Obsidian] {
            if library == Library::Obsidian && notebook::vault().is_none() {
                continue;
            }
            if let Err(error) = library.root().and_then(|root| scan.folder(library, root)) {
                scan.errors
                    .push(format!("{} unavailable. {error}", library.label()));
            }
        }
        scan
    }

    fn folder(&mut self, library: Library, root: PathBuf) -> anyhow::Result<()> {
        let paths = if library == Library::Spindle && !root.try_exists()? {
            Vec::new()
        } else {
            notebook::list(&root)?
        };
        let root = Arc::new(root);
        let mut notes = Vec::with_capacity(paths.len());
        for path in paths {
            // list() has already checked canonical paths. No note bodies are opened here.
            let Ok(meta) = std::fs::metadata(root.join(&path)) else {
                continue;
            };
            let Ok(modified) = meta.modified() else {
                continue;
            };
            notes.push((
                key(library, &root, &path),
                Item {
                    library,
                    root: root.clone(),
                    path,
                    stamp: (modified, meta.len()),
                    pinned: false,
                    unread: false,
                },
            ));
        }
        self.folders.push(Folder {
            id: key(library, &root, Path::new("")),
            notes,
        });
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Activity {
    pub revision: u64,
    file: PathBuf,
    ledger: Ledger,
    pub items: Vec<Item>,
    pub warning: String,
    pub error: String,
    pending: Option<mpsc::Receiver<Scan>>,
    next: Option<Instant>,
}

impl Activity {
    fn load(file: PathBuf) -> Self {
        let mut tracker = Self {
            file,
            ..Default::default()
        };
        match std::fs::read(&tracker.file) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(ledger) => tracker.ledger = ledger,
                Err(e) => tracker.error = format!("Can't read note pins. {e}"),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracker.error = format!("Can't read note pins. {e}"),
        }
        tracker
    }

    fn save(&mut self) {
        if self.file.as_os_str().is_empty() || !self.error.is_empty() {
            return;
        }
        let write = || -> anyhow::Result<()> {
            std::fs::create_dir_all(self.file.parent().unwrap())?;
            crate::tools::write_generated(&self.file, &serde_json::to_vec(&self.ledger)?, true)
        };
        if let Err(e) = write() {
            self.error = format!("Can't save note pins and read status. {e}");
        }
    }

    pub(in crate::desktop) fn update(&mut self, ctx: &egui::Context) {
        if self.file.as_os_str().is_empty() {
            // Test fixtures must opt in with a temporary ledger, never a user's vault.
            if cfg!(test) {
                return;
            }
            *self = Self::load(crate::runtime::data_dir().join("note-activity.json"));
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(scan) => self.accept(scan),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => self.warning = "Couldn't refresh note activity.".into(),
            }
            self.pending = None;
            self.next = Some(Instant::now() + Duration::from_secs(15));
        }
        if let Some(next) = self.next
            && next > Instant::now()
        {
            ctx.request_repaint_after(next.saturating_duration_since(Instant::now()));
            return;
        }
        let (send, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = send.send(Scan::collect());
            ctx.request_repaint();
        });
    }

    pub(in crate::desktop) fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn invalidate(&mut self) {
        self.revision += 1;
        self.next = None;
        self.pending = None;
    }

    fn accept(&mut self, scan: Scan) {
        self.warning = scan.errors.join("\n");
        let n = self.ledger.baseline.len();
        self.items.clear();
        for folder in scan.folders {
            let baseline = *self
                .ledger
                .baseline
                .entry(folder.id)
                .or_insert_with(SystemTime::now);
            // Merge the latest marks here so an in-flight scan can't undo a user action.
            for (id, mut item) in folder.notes {
                let mark = self.ledger.marks.get(&id);
                item.pinned = mark.is_some_and(|m| m.pinned);
                item.unread = mark.is_some_and(|m| m.unread)
                    || match mark.and_then(|m| m.seen) {
                        Some(seen) => item.stamp != seen,
                        None => item.stamp.0 > baseline,
                    };
                self.items.push(item);
            }
        }
        if n != self.ledger.baseline.len() {
            self.save();
        }
        self.revision += 1;
    }

    pub(super) fn pinned(&self, library: Library, root: &Path, path: &Path) -> bool {
        self.ledger
            .marks
            .get(&key(library, root, path))
            .is_some_and(|m| m.pinned)
    }

    pub(super) fn card(&self, library: Library, root: &Path, path: &Path) -> Option<&Item> {
        // The scanner appends the two sorted libraries in enum order.
        let index = self
            .items
            .binary_search_by(|i| (i.library as u8, i.path.as_path()).cmp(&(library as u8, path)))
            .ok()?;
        self.items.get(index).filter(|i| i.root.as_path() == root)
    }

    pub(super) fn mark_many(
        &mut self,
        library: Library,
        root: &Path,
        paths: &BTreeMap<PathBuf, Option<Stamp>>,
        pin: bool,
        value: bool,
    ) {
        for (path, stamp) in paths {
            let mark = self
                .ledger
                .marks
                .entry(key(library, root, path))
                .or_default();
            if pin {
                mark.pinned = value;
            } else {
                mark.unread = value;
                mark.seen = *stamp;
            }
        }
        for item in &mut self.items {
            if item.library == library
                && item.root.as_path() == root
                && paths.contains_key(&item.path)
            {
                if pin {
                    item.pinned = value;
                } else {
                    item.unread = value || paths[&item.path] != Some(item.stamp);
                }
            }
        }
        self.revision += 1;
        self.save();
    }

    pub(in crate::desktop) fn pin(
        &mut self,
        library: Library,
        root: &Path,
        path: &Path,
        pinned: bool,
    ) {
        self.revision += 1;
        self.ledger
            .marks
            .entry(key(library, root, path))
            .or_default()
            .pinned = pinned;
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|i| i.library == library && i.root.as_path() == root && i.path == path)
        {
            item.pinned = pinned;
        }
        self.save();
    }

    pub(in crate::desktop) fn set_unread(
        &mut self,
        library: Library,
        root: &Path,
        path: &Path,
        stamp: Stamp,
        unread: bool,
    ) {
        let id = key(library, root, path);
        let mark = self.ledger.marks.entry(id).or_default();
        if mark.unread == unread && mark.seen == Some(stamp) {
            return;
        }
        mark.unread = unread;
        self.revision += 1;
        mark.seen = Some(stamp);
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|i| i.library == library && i.root.as_path() == root && i.path == path)
        {
            // An editor may still contain a draft based on an older version.
            item.unread = unread || item.stamp != stamp;
        }
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Note, Notebook};
    use super::*;

    fn scan(root: &Path, library: Library) -> Scan {
        let mut scan = Scan::default();
        scan.folder(library, root.to_owned()).unwrap();
        scan
    }

    #[test]
    fn batch_marks_apply_to_selected_notes_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let library = Library::Spindle;
        let file = root.join("ledger.json");
        for name in ["a.md", "b.md", "untouched.md"] {
            std::fs::write(root.join(name), name).unwrap();
        }
        let mut tracker = Activity::load(file.clone());
        tracker.accept(scan(&root, library));
        let paths = tracker
            .items
            .iter()
            .take(2)
            .map(|i| (i.path.clone(), Some(i.stamp)))
            .collect();
        for value in [true, false] {
            tracker.mark_many(library, &root, &paths, true, value);
            tracker.mark_many(library, &root, &paths, false, value);
            tracker = Activity::load(file.clone());
            tracker.accept(scan(&root, library));
            for item in &tracker.items {
                assert_eq!(item.pinned, value && paths.contains_key(&item.path));
                assert_eq!(item.unread, item.pinned);
            }
        }
    }

    #[test]
    fn external_updates_pins_and_read_marks_survive_reopening_without_editing_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("ledger.json");
        let path = Path::new("Private work.md");
        let library = Library::Obsidian;
        std::fs::write(root.join(path), "first draft").unwrap();
        let mut tracker = Activity::load(file.clone());
        tracker.accept(scan(&root, library));
        assert!(!tracker.items[0].unread);
        tracker.pin(library, &root, path, true);
        let first = tracker.items[0].stamp;
        tracker.set_unread(library, &root, path, first, false);
        std::fs::write(root.join(path), "next draft with edits").unwrap();
        let mut tracker = Activity::load(file.clone());
        tracker.accept(scan(&root, library));
        let item = tracker.card(library, &root, path).unwrap();
        assert!(item.unread && item.pinned);
        assert!(!tracker.pinned(Library::Spindle, &root, path));
        assert!(!tracker.pinned(library, &root.join("other"), path));
        let edited = item.stamp;
        tracker.set_unread(library, &root, path, first, false);
        assert!(
            tracker.items[0].unread,
            "old draft must not dismiss unseen changes"
        );
        tracker.set_unread(library, &root, path, edited, false);
        assert!(!tracker.items[0].unread);
        tracker.set_unread(library, &root, path, edited, true);
        tracker.pin(library, &root, path, false);
        let mut reopened = Activity::load(file.clone());
        reopened.accept(scan(&root, library));
        assert!(reopened.items[0].unread && !reopened.items[0].pinned);
        assert_eq!(
            std::fs::read_to_string(root.join(path)).unwrap(),
            "next draft with edits"
        );
        let saved = std::fs::read_to_string(file).unwrap();
        assert!(!saved.contains("Private work") && !saved.contains("draft"));
    }

    #[test]
    fn background_note_refresh_waits_for_a_focused_editor() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = PathBuf::from("ideas.md");
        std::fs::write(root.join(&path), "version one").unwrap();
        let mut activity = Activity::load(root.join("ledger.json"));
        activity.accept(scan(&root, Library::Spindle));
        activity.next = Some(Instant::now() + Duration::from_secs(60));
        let old = Note::open(&root, path.clone()).unwrap();
        activity.set_unread(Library::Spindle, &root, &path, old.stamp.unwrap(), false);
        std::fs::write(root.join(&path), "version two with more text").unwrap();
        activity.accept(scan(&root, Library::Spindle));
        assert!(activity.items[0].unread);
        let mut book = Notebook {
            root: Some(root),
            note: Some(old),
            activity,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut ime = super::super::ComposerIme::default();
        for focused in [false, true] {
            let _ = ctx.run(
                egui::RawInput {
                    focused,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        book.show(ui, &mut ime, &Default::default(), &Default::default());
                    });
                },
            );
            assert_eq!(
                book.note.as_ref().unwrap().text,
                "version two with more text"
            );
            assert_eq!(book.activity.items[0].unread, !focused);
        }
    }

    #[test]
    fn selecting_a_note_keeps_an_unsaved_draft() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Other.md"), "other").unwrap();
        let (_, item) = scan(dir.path(), Library::Spindle).folders[0]
            .notes
            .pop()
            .unwrap();
        let mut draft = Note::draft();
        draft.text = "keep me".into();
        let mut book = Notebook {
            note: Some(draft),
            ..Default::default()
        };
        book.open_item(&egui::Context::default(), &item);
        assert_eq!(book.note.unwrap().text, "keep me");
        assert!(book.status.contains("save"));
    }
}
