use super::{FileRow, Pick, RowAction};
use crate::desktop::file_scan::Scan;
use crate::widgets::{self, Icon};
use eframe::egui;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod file_icon;

const ROW_HEIGHT: f32 = if cfg!(target_os = "android") { 30. } else { 24. };

#[derive(Copy, Clone)]
enum FolderView {
    All,
    Search,
    Changed,
}

// Skip generated dependencies, VCS internals, and private Spindle work areas.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "__pycache__",
    ".venv",
    ".spindle",
    "_attachments",
];

struct Entry {
    relative: PathBuf,
    search_path: String,
    parent: Option<usize>,
    depth: usize,
    bytes: Option<u64>,
    disk_changed: bool,
    changed: bool,
}

impl Entry {
    fn is_folder(&self) -> bool {
        self.bytes.is_none()
    }

    fn from_disk(
        item: fs::DirEntry,
        dir: &Path,
        parent: Option<usize>,
        depth: usize,
    ) -> io::Result<Option<Self>> {
        let kind = item.file_type()?;
        let name = item.file_name();
        if !kind.is_dir() && !kind.is_file() {
            return Ok(None);
        }
        if kind.is_dir() && name.to_str().is_some_and(|name| SKIP_DIRS.contains(&name)) {
            return Ok(None);
        }
        let metadata = item.metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            if kind.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Ok(None);
            }
        }
        let relative = dir.join(name);
        let search_path = relative
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/")
            .to_lowercase();
        Ok(Some(Self {
            relative,
            search_path,
            parent,
            depth,
            bytes: kind.is_file().then_some(metadata.len()),
            disk_changed: false,
            changed: false,
        }))
    }
}

#[derive(Default)]
struct Tree {
    entries: Vec<Entry>,
    unreadable: usize,
}

fn children(
    root: &Path,
    dir: &Path,
    parent: Option<usize>,
    depth: usize,
    cancel: &AtomicBool,
    unreadable: &mut usize,
) -> io::Result<Vec<Entry>> {
    let mut children = Vec::new();
    for item in fs::read_dir(root.join(dir))? {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match item.and_then(|item| Entry::from_disk(item, dir, parent, depth)) {
            Ok(Some(entry)) => children.push(entry),
            Ok(None) => {}
            Err(_) => *unreadable += 1,
        }
    }
    children.sort_unstable_by(|a, b| {
        b.is_folder()
            .cmp(&a.is_folder())
            .then_with(|| a.search_path.cmp(&b.search_path))
            .then_with(|| a.relative.cmp(&b.relative))
    });
    Ok(children)
}

impl Tree {
    fn scan(root: &Path, cancel: &AtomicBool) -> io::Result<Self> {
        let mut tree = Self::default();
        let mut stack = children(root, Path::new(""), None, 0, cancel, &mut tree.unreadable)?;
        stack.reverse();
        while let Some(entry) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if entry.is_folder() {
                match children(
                    root,
                    &entry.relative,
                    Some(tree.entries.len()),
                    entry.depth + 1,
                    cancel,
                    &mut tree.unreadable,
                ) {
                    Ok(items) => stack.extend(items.into_iter().rev()),
                    Err(_) => tree.unreadable += 1,
                }
            }
            tree.entries.push(entry);
        }
        let history = crate::file_history::RevisionIndex::read();
        let canonical_root = root.canonicalize()?;
        let companions: HashSet<_> = tree.entries.iter().filter(|e| !e.is_folder())
            .filter_map(|e| crate::file_history::patch_target(&e.relative)).collect();
        for entry in &mut tree.entries {
            entry.disk_changed = !entry.is_folder() && (crate::file_history::is_patch(&entry.relative)
                || companions.contains(&entry.relative) || history.contains(&canonical_root.join(&entry.relative)));
        }
        Ok(tree)
    }

    fn mark_changes(&mut self, recorded: &HashSet<PathBuf>) {
        for entry in &mut self.entries {
            entry.changed = entry.disk_changed || (!entry.is_folder() && recorded.contains(&entry.relative));
        }
        for index in (0..self.entries.len()).rev() {
            if self.entries[index].changed && let Some(parent) = self.entries[index].parent {
                self.entries[parent].changed = true;
            }
        }
    }

    fn rows(&self, filter: &str, changed_only: bool, collapsed: &HashSet<PathBuf>) -> (Vec<usize>, usize) {
        let query = filter
            .trim()
            .replace(std::path::MAIN_SEPARATOR, "/")
            .to_lowercase();
        let mut included: Vec<_> = self
            .entries
            .iter()
            .map(|e| (!changed_only || e.changed) && e.search_path.contains(&query))
            .collect();
        if !query.is_empty() {
            // A result always keeps its complete chain of parent folders.
            for (i, entry) in self.entries.iter().enumerate().rev() {
                if included[i]
                    && let Some(parent) = entry.parent
                {
                    included[parent] = true;
                }
            }
        }
        let mut rows = Vec::new();
        let mut file_count = 0;
        let mut folded_at = None;
        for (i, entry) in self.entries.iter().enumerate() {
            if !included[i] {
                continue;
            }
            file_count += usize::from(!entry.is_folder());
            if folded_at.is_some_and(|depth| entry.depth > depth) {
                continue;
            }
            folded_at =
                (entry.is_folder() && collapsed.contains(&entry.relative)).then_some(entry.depth);
            rows.push(i);
        }
        (rows, file_count)
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Library {
    root: PathBuf,
    tree: Tree,
    scan: Scan<io::Result<Tree>>,
    cancelled: Arc<AtomicBool>,
    loading: bool,
    error: Option<String>,
    filter: String,
    changed_only: bool,
    collapsed: [HashSet<PathBuf>; 3],
    visible: Vec<usize>,
    file_count: usize,
    deepest_row: usize,
    recorded: HashSet<PathBuf>,
    records_dirty: bool,
    pub(in crate::desktop) revision: u64,
    pub(in crate::desktop) scan_revision: u64,
    pub(in crate::desktop) model_count: usize,
    disk_epoch: u64,
}

impl Drop for Library {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Library {
    #[cfg(test)]
    pub(in crate::desktop) fn fixture(root:&Path)->io::Result<Self>{
        let mut lib=Self::default();
        lib.root=root.to_owned();
        lib.tree=Tree::scan(root,&lib.cancelled)?;
        lib.update_rows();
        Ok(lib)
    }
    fn refresh(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.cancelled = Arc::default();
        self.scan.invalidate();
        self.loading = true;
        self.error = None;
    }

    fn folder_view(&self) -> FolderView {
        if self.changed_only {
            FolderView::Changed
        } else if self.filter.trim().is_empty() {
            FolderView::All
        } else {
            FolderView::Search
        }
    }

    fn update_rows(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        let query=self.filter.trim().replace(std::path::MAIN_SEPARATOR, "/").to_lowercase();
        self.model_count = self.tree.entries.iter().filter(|entry|
            !entry.is_folder() && (!self.changed_only || entry.changed)
            && entry.search_path.contains(&query) && crate::model_preview::is_model(&entry.relative)).count();
        let collapsed = &self.collapsed[self.folder_view() as usize];
        (self.visible, self.file_count) = self.tree.rows(&self.filter, self.changed_only, collapsed);
        self.deepest_row = self
            .visible
            .iter()
            .map(|&i| self.tree.entries[i].depth)
            .max()
            .unwrap_or(0);
    }

    fn toggle(&mut self, row: usize) {
        let view = self.folder_view();
        let path = &self.tree.entries[row].relative;
        let collapsed = &mut self.collapsed[view as usize];
        if !collapsed.remove(path) {
            collapsed.insert(path.clone());
        }
        self.update_rows();
    }

    pub(in crate::desktop) fn invalidate_records(&mut self) { self.records_dirty = true; }

    /// Follow the exact visible order, including search, change and collapse filters.
    pub(in crate::desktop) fn siblings(&self, path: &Path) -> Vec<PathBuf> {
        let Some(dir) = path.strip_prefix(&self.root).ok().and_then(Path::parent) else { return Vec::new() };
        self.visible.iter().map(|&i| &self.tree.entries[i])
            .filter(|e| !e.is_folder() && e.relative.parent() == Some(dir))
            .map(|e| self.root.join(&e.relative)).collect()
    }

    /// Traverse collapsed folders too, while retaining search and changed-only filters.
    pub(in crate::desktop) fn review_paths(&self, path: &Path, recursive: bool) -> Vec<PathBuf> {
        if !recursive {
            let siblings=self.siblings(path);
            if siblings.iter().any(|p|p==path){return siblings;}
        }
        let folder=path.strip_prefix(&self.root).ok().and_then(Path::parent);
        let query = self.filter.trim().replace(std::path::MAIN_SEPARATOR, "/").to_lowercase();
        self.tree.entries.iter()
            .filter(|entry| !entry.is_folder() && (recursive || entry.relative.parent()==folder)
                && (!self.changed_only || entry.changed) && entry.search_path.contains(&query))
            .map(|e| self.root.join(&e.relative)).collect()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, root: &Path, label: &str, selected: Option<&Path>,
        reveal: bool, recorded: impl FnOnce() -> HashSet<PathBuf>) -> Option<Pick> {
        if self.root != root {
            self.root = root.to_owned();
            self.recorded.clear();
            self.records_dirty = true;
            self.disk_epoch = crate::file_history::generation();
            self.tree = Tree::default();
            self.collapsed.iter_mut().for_each(HashSet::clear);
            self.update_rows();
            self.refresh();
        }
        let epoch = crate::file_history::generation();
        if self.disk_epoch != epoch && !self.loading {
            self.disk_epoch = epoch;
            self.refresh();
        }
        if self.records_dirty {
            let paths = recorded();
            if paths != self.recorded {
                self.tree.mark_changes(&paths);
                self.recorded = paths;
                if self.changed_only {
                    self.update_rows();
                }
            }
            self.records_dirty = false;
        }
        if self.loading
            && let Some(result) = self.scan.poll(ui.ctx(), || {
                let root = root.to_owned();
                let cancel = self.cancelled.clone();
                move || Tree::scan(&root, &cancel)
            })
        {
            self.loading = false;
            match result {
                Ok(mut tree) => {
                    tree.mark_changes(&self.recorded);
                    self.tree = tree;
                    self.scan_revision = self.scan_revision.wrapping_add(1);
                }
                Err(error) => {
                    self.tree = Tree::default();
                    self.error = Some(format!("Could not read this folder. {error}"));
                }
            }
            self.update_rows();
        }
        let row_height = ROW_HEIGHT.max(ui.text_style_height(&egui::TextStyle::Body).ceil());
        ui.spacing_mut().item_spacing = egui::vec2(4., 2.);
        ui.spacing_mut().interact_size.y = row_height;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let refresh_size = egui::vec2(row_height + 2., row_height);
                if widgets::small_control_sized(ui, Icon::Cycle, "Refresh project files", false, refresh_size).clicked() {
                    self.refresh();
                }
                if self.loading {
                    ui.spinner().on_hover_text("Reading folders…");
                } else {
                    let count = self.file_count;
                    let mut status = format!("{count} file{}", if count == 1 { "" } else { "s" });
                    if self.tree.unreadable > 0 {
                        status.push_str(&format!(" · {} unreadable", self.tree.unreadable));
                    }
                    ui.weak(status);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(label).strong()).truncate())
                        .on_hover_text(root.display().to_string());
                });
            });
        });
        let (query_changed, mode_changed) = ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mode = ui.checkbox(&mut self.changed_only, "Changed only")
                    .on_hover_text("Show files with recorded changes and their parent folders").changed();
                let query = ui.add(egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Filter files").desired_width(f32::INFINITY)
                    .horizontal_align(egui::Align::Min)).changed();
                (query, mode)
            }).inner
        }).inner;
        if query_changed || mode_changed {
            self.collapsed[FolderView::Changed as usize].clear();
            if query_changed {
                self.collapsed[FolderView::Search as usize].clear();
            }
            self.update_rows();
        }
        if let Some(message) = &self.error {
            ui.weak(message);
            return None;
        }
        if self.changed_only && self.file_count == 0 && !self.loading {
            ui.weak(if self.filter.trim().is_empty() { "No changed files" } else { "No matching changed files" });
        }
        let mut pick = None;
        let mut toggle = None;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("library-files", root, self.changed_only))
            .auto_shrink([false, false]);
        if query_changed || (mode_changed && self.changed_only) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        if reveal && let Some(path) = selected.and_then(|p| p.strip_prefix(root).ok())
            && let Some(i) = self.visible.iter().position(|&j| self.tree.entries[j].relative == path)
        {
            let top = i as f32 * (row_height + ui.spacing().item_spacing.y);
            scroll = scroll.vertical_scroll_offset((top - ui.available_height() * 0.45).max(0.));
        }
        scroll.show_rows(ui, row_height, self.visible.len(), |ui, rows| {
            for &index in &self.visible[rows] {
                let entry = &self.tree.entries[index];
                ui.push_id(&entry.relative, |ui| {
                    // Reserve space for the filename and trailing actions even at phone widths.
                    let depth_step = ((ui.available_width() - 165.).max(0.)
                        / self.deepest_row.max(1) as f32)
                        .min(12.);
                    let indent = depth_step * entry.depth as f32;
                    let path = root.join(&entry.relative);
                    let name = entry
                        .relative
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy();
                    if let Some(bytes) = entry.bytes {
                        let relative = entry.relative.to_string_lossy();
                        let file = FileRow { name: &name, path_label: &relative, size: bytes, disk: Some(&path), changed: entry.changed };
                        match file.show(ui, row_height, selected == Some(path.as_path()), |ui| {
                            if indent > 0. {
                                ui.add_space(indent);
                            }
                            file_icon::show(ui, &name, &relative).clicked()
                        }) {
                            Some(RowAction::Open) => pick = Some(Pick::Path(path)),
                            Some(RowAction::Reveal(p)) => pick = Some(Pick::Reveal(p)),
                            Some(RowAction::History(p)) => pick = Some(Pick::History(p)),
                            None => {}
                        }
                    } else {
                        let collapsed = &self.collapsed[self.folder_view() as usize];
                        let expanded = !collapsed.contains(&entry.relative);
                        let response = folder_row(ui, &name, indent, expanded, entry.changed);
                        if response
                            .on_hover_text(entry.relative.display().to_string())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            toggle = Some(index);
                        }
                    }
                });
            }
        });
        if let Some(index) = toggle {
            self.toggle(index);
        }
        pick
    }
}

fn folder_row(ui: &mut egui::Ui, name: &str, indent: f32, expanded: bool, changed: bool) -> egui::Response {
    let (row, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, ui.is_enabled(), name)
    });
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(row, 4, ui.style().interact(&response).weak_bg_fill);
    }
    let center = row.left_center() + egui::vec2(indent + 6., 0.);
    let arrow = egui::Rect::from_center_size(center, egui::vec2(10., 10.));
    egui::collapsing_header::paint_default_icon(
        ui,
        if expanded { 1. } else { 0. },
        &response.clone().with_new_rect(arrow),
    );
    let folder = egui::Rect::from_center_size(center + egui::vec2(17., 0.), egui::vec2(18., 18.));
    widgets::draw(ui, Icon::Folder, folder, if changed { widgets::diff_added() } else { widgets::muted() });
    let x = folder.right() + ui.spacing().item_spacing.x;
    let text = egui::WidgetText::from(name).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (row.right() - x).max(0.),
        egui::TextStyle::Body,
    );
    ui.painter().galley(
        egui::pos2(x, center.y - text.size().y * 0.5),
        text,
        if changed { widgets::diff_added() } else { ui.visuals().text_color() },
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2};

    #[test]
    fn scan_keeps_deep_paths_empty_folders_and_all_files() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let deep = root.join("a/b/c/d/e/f/g/h/i/j");
        fs::create_dir_all(&deep)?;
        fs::write(deep.join("Diagram.SVG"), "")?;
        fs::create_dir(root.join("empty"))?;
        fs::create_dir(root.join(".github"))?;
        fs::create_dir(root.join("target"))?;
        fs::write(root.join("target/ignored.txt"), "")?;
        for i in 0..2001 {
            fs::File::create(root.join(format!("file{i}.txt")))?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root, deep.join("cycle"))?;
        let tree = Tree::scan(root, &AtomicBool::new(false))?;
        let collapsed = HashSet::from([PathBuf::from("a")]);
        let (rows, count) = tree.rows("", false, &collapsed);
        assert_eq!(count, 2002);
        assert_eq!(rows.len(), 2004);
        assert_eq!(tree.entries[rows[0]].relative, Path::new(".github"));
        assert_eq!(tree.entries[rows[2]].relative, Path::new("empty"));
        let (rows, count) = tree.rows("DIAGRAM.svg", false, &HashSet::new());
        assert_eq!((rows.len(), count), (11, 1));
        for (depth, row) in rows.iter().enumerate() {
            assert_eq!(tree.entries[*row].depth, depth);
        }
        Ok(())
    }

    #[test]
    fn revision_and_patch_marks_reach_only_the_matching_files_and_parents() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        for dir in ["src", "tests"] {
            fs::create_dir(root.join(dir))?;
            fs::write(root.join(dir).join("main.rs"), "original")?;
        }
        crate::file_history::write(&root.join("src/main.rs"), b"revised", true)?;
        fs::write(root.join("manual.md"), "")?;
        fs::write(root.join("manual.md-0000000000000001-1234567890abcdef.diff"), "+edit")?;
        fs::write(root.join("added.js"), "")?;
        let mut tree = Tree::scan(root, &AtomicBool::new(false))?;
        tree.mark_changes(&HashSet::from([PathBuf::from("added.js")]));
        let marked: HashSet<_> = tree.entries.into_iter().filter(|e| e.changed).map(|e| e.relative).collect();
        assert_eq!(marked, ["src", "src/main.rs", "manual.md", "manual.md-0000000000000001-1234567890abcdef.diff", "added.js"]
            .into_iter().map(PathBuf::from).collect());
        Ok(())
    }

    fn frame(
        library: &mut Library,
        root: &Path,
        ctx: &egui::Context,
        events: Vec<Event>,
    ) -> (Vec<(String, Pos2)>, Option<Pick>) {
        frame_with_records(library, root, ctx, events, HashSet::new)
    }

    fn frame_with_records(
        library: &mut Library,
        root: &Path,
        ctx: &egui::Context,
        events: Vec<Event>,
        recorded: impl Fn() -> HashSet<PathBuf>,
    ) -> (Vec<(String, Pos2)>, Option<Pick>) {
        let mut pick = None;
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(310., 470.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    pick = library.show(ui, root, "Project", None, false, &recorded);
                });
            },
        );
        let labels = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5))
                }
                _ => None,
            })
            .collect();
        (labels, pick)
    }

    fn click(library: &mut Library, root: &Path, ctx: &egui::Context, pos: Pos2) -> Option<Pick> {
        let mut pick = None;
        for pressed in [true, false] {
            let events = vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            pick = frame(library, root, ctx, events).1;
        }
        pick
    }

    #[test]
    fn changed_only_opens_matching_paths_and_restores_the_tree() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        for path in ["src/nested/main.rs", "src/clean.rs", "tests/main.rs", "untouched.md"] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, "sample")?;
        }
        let mut library = Library::default();
        library.root = root.into();
        library.tree = Tree::scan(root, &AtomicBool::new(false))?;
        library.disk_epoch = crate::file_history::generation();
        library.records_dirty = true;
        library.update_rows();
        let ctx = egui::Context::default();
        crate::desktop::apply_style(&ctx, false, 15);
        let pos = |labels: &[(String, Pos2)], name: &str| {
            labels.iter().find(|(label, _)| label == name).map(|(_, pos)| *pos)
        };
        let initial = frame_with_records(&mut library, root, &ctx, vec![], || {
            HashSet::from([PathBuf::from("src/nested/main.rs")])
        }).0;
        let row_gap = pos(&initial, "nested").unwrap().y - pos(&initial, "src").unwrap().y;
        assert!((row_gap - (ROW_HEIGHT + 2.)).abs() < 1., "row pitch {row_gap}");
        click(&mut library, root, &ctx, pos(&initial, "src").unwrap());
        click(&mut library, root, &ctx, pos(&initial, "Changed only").unwrap());
        let labels = frame(&mut library, root, &ctx, vec![]).0;
        for label in ["src", "nested", "main.rs", "1 file"] { assert!(pos(&labels, label).is_some(), "{label}"); }
        for label in ["clean.rs", "tests", "untouched.md"] { assert!(pos(&labels, label).is_none(), "{label}"); }
        assert_eq!(library.visible.len(), 3);
        click(&mut library, root, &ctx, pos(&labels, "nested").unwrap());
        assert_eq!(library.visible.len(), 2);
        click(&mut library, root, &ctx, pos(&labels, "Changed only").unwrap());
        let labels = frame(&mut library, root, &ctx, vec![]).0;
        assert!(pos(&labels, "nested").is_none() && pos(&labels, "tests").is_some());

        click(&mut library, root, &ctx, pos(&labels, "Changed only").unwrap());
        assert_eq!(library.visible.len(), 3);
        library.filter = "tests/".into();
        library.update_rows();
        assert!(library.visible.is_empty());
        library.invalidate_records();
        let labels = frame_with_records(&mut library, root, &ctx, vec![], || {
            HashSet::from([PathBuf::from("src/nested/main.rs"), PathBuf::from("tests/main.rs")])
        }).0;
        assert!(pos(&labels, "tests").is_some() && pos(&labels, "src").is_none());
        assert_eq!((library.visible.len(), library.file_count), (2, 1));
        library.invalidate_records();
        let labels = frame(&mut library, root, &ctx, vec![]).0;
        assert!(pos(&labels, "No matching changed files").is_some());
        Ok(())
    }

    #[test]
    fn nested_rows_open_the_exact_file_and_filter_preserves_folder_state() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        for dir in ["assets/archive", "docs"] {
            fs::create_dir_all(root.join(dir))?;
            fs::write(root.join(dir).join("readme.md"), "abc")?;
        }
        let ctx = egui::Context::default();
        let mut library = Library::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let labels = loop {
            let labels = frame(&mut library, root, &ctx, vec![]).0;
            if !library.loading {
                break labels;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let positions = |labels: &[(String, Pos2)], name: &str| -> Vec<Pos2> {
            labels
                .iter()
                .filter(|(s, _)| s == name)
                .map(|(_, p)| *p)
                .collect()
        };
        let files = positions(&labels, "readme.md");
        assert_eq!(files.len(), 2);
        assert!(files[0].x > files[1].x);
        let icons = positions(&labels, "M↓");
        assert_eq!(icons.len(), 2);
        for ((pos, icon), dir) in files.into_iter().zip(icons).zip(["assets/archive", "docs"]) {
            let path = root.join(dir).join("readme.md");
            assert!(
                matches!(click(&mut library, root, &ctx, icon), Some(Pick::Path(p)) if p == path)
            );
            assert!(
                matches!(click(&mut library, root, &ctx, pos), Some(Pick::Path(p)) if p == path)
            );
            assert!(
                matches!(click(&mut library, root, &ctx, egui::pos2(246., pos.y)), Some(Pick::History(p)) if p == path)
            );
            assert!(
                matches!(click(&mut library, root, &ctx, egui::pos2(285., pos.y)), Some(Pick::Reveal(p)) if p == path)
            );
        }
        click(&mut library, root, &ctx, positions(&labels, "assets")[0]);
        let labels = frame(&mut library, root, &ctx, vec![]).0;
        assert_eq!(positions(&labels, "readme.md").len(), 1);
        library.filter = "ARCHIVE/readme".into();
        library.update_rows();
        let labels = frame(&mut library, root, &ctx, vec![]).0;
        for name in ["assets", "archive", "readme.md"] {
            assert_eq!(positions(&labels, name).len(), 1);
        }
        assert!(positions(&labels, "docs").is_empty());
        library.filter.clear();
        library.update_rows();
        assert!(positions(&frame(&mut library, root, &ctx, vec![]).0, "archive").is_empty());
        Ok(())
    }
}
