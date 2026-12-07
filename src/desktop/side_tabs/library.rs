use super::{FILE_ROW_HEIGHT, Pick, RowAction, file_row};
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
        Ok(tree)
    }

    fn rows(&self, filter: &str, collapsed: &HashSet<PathBuf>) -> (Vec<usize>, usize) {
        let query = filter
            .trim()
            .replace(std::path::MAIN_SEPARATOR, "/")
            .to_lowercase();
        let mut included: Vec<_> = self
            .entries
            .iter()
            .map(|e| e.search_path.contains(&query))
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
    collapsed: HashSet<PathBuf>,
    filtered_collapsed: HashSet<PathBuf>,
    visible: Vec<usize>,
    file_count: usize,
    deepest_row: usize,
}

impl Drop for Library {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Library {
    fn refresh(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.cancelled = Arc::default();
        self.scan.invalidate();
        self.loading = true;
        self.error = None;
    }

    fn update_rows(&mut self) {
        let collapsed = if self.filter.trim().is_empty() {
            &self.collapsed
        } else {
            &self.filtered_collapsed
        };
        (self.visible, self.file_count) = self.tree.rows(&self.filter, collapsed);
        self.deepest_row = self
            .visible
            .iter()
            .map(|&i| self.tree.entries[i].depth)
            .max()
            .unwrap_or(0);
    }

    fn toggle(&mut self, row: usize) {
        let path = &self.tree.entries[row].relative;
        let collapsed = if self.filter.trim().is_empty() {
            &mut self.collapsed
        } else {
            &mut self.filtered_collapsed
        };
        if !collapsed.remove(path) {
            collapsed.insert(path.clone());
        }
        self.update_rows();
    }

    pub fn show(&mut self, ui: &mut egui::Ui, root: &Path, label: &str) -> Option<Pick> {
        if self.root != root {
            self.root = root.to_owned();
            self.tree = Tree::default();
            self.collapsed.clear();
            self.filtered_collapsed.clear();
            self.update_rows();
            self.refresh();
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(label).strong())
                .on_hover_text(root.display().to_string());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::small(ui, Icon::Cycle, "Refresh project files") {
                    self.refresh();
                }
            });
        });
        if self.loading
            && let Some(result) = self.scan.poll(ui.ctx(), || {
                let root = root.to_owned();
                let cancel = self.cancelled.clone();
                move || Tree::scan(&root, &cancel)
            })
        {
            self.loading = false;
            match result {
                Ok(tree) => self.tree = tree,
                Err(error) => {
                    self.tree = Tree::default();
                    self.error = Some(format!("Could not read this folder. {error}"));
                }
            }
            self.update_rows();
        }
        let changed = ui
            .add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Filter files")
                    .desired_width(f32::INFINITY),
            )
            .changed();
        if changed {
            self.filtered_collapsed.clear();
            self.update_rows();
        }
        if let Some(message) = &self.error {
            ui.weak(message);
            return None;
        }
        if self.loading {
            ui.weak("Reading folders…");
        } else {
            let count = self.file_count;
            let mut status = format!("{count} file{}", if count == 1 { "" } else { "s" });
            if self.tree.unreadable > 0 {
                status.push_str(&format!(" · {} unreadable", self.tree.unreadable));
            }
            ui.weak(status);
        }
        let mut pick = None;
        let mut toggle = None;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("library-files", root))
            .auto_shrink([false, false]);
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(ui, FILE_ROW_HEIGHT, self.visible.len(), |ui, rows| {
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
                        ui.horizontal(|ui| {
                            if indent > 0. {
                                ui.add_space(indent);
                            }
                            let icon = file_icon::show(ui, &name);
                            if icon.clicked() {
                                pick = Some(Pick::Path(path.clone()));
                            }
                            let relative = entry.relative.to_string_lossy();
                            match file_row(ui, &name, &relative, bytes, Some(&path)) {
                                Some(RowAction::Open) => pick = Some(Pick::Path(path)),
                                Some(RowAction::Reveal(p)) => pick = Some(Pick::Reveal(p)),
                                Some(RowAction::History(p)) => pick = Some(Pick::History(p)),
                                None => {}
                            }
                        });
                    } else {
                        let collapsed = if self.filter.trim().is_empty() {
                            &self.collapsed
                        } else {
                            &self.filtered_collapsed
                        };
                        let expanded = !collapsed.contains(&entry.relative);
                        let response = folder_row(ui, &name, indent, expanded);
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

fn folder_row(ui: &mut egui::Ui, name: &str, indent: f32, expanded: bool) -> egui::Response {
    let (row, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), FILE_ROW_HEIGHT),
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
    widgets::draw(ui, Icon::Folder, folder, widgets::accent());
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
        ui.visuals().text_color(),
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
        let (rows, count) = tree.rows("", &collapsed);
        assert_eq!(count, 2002);
        assert_eq!(rows.len(), 2004);
        assert_eq!(tree.entries[rows[0]].relative, Path::new(".github"));
        assert_eq!(tree.entries[rows[2]].relative, Path::new("empty"));
        let (rows, count) = tree.rows("DIAGRAM.svg", &HashSet::new());
        assert_eq!((rows.len(), count), (11, 1));
        for (depth, row) in rows.iter().enumerate() {
            assert_eq!(tree.entries[*row].depth, depth);
        }
        Ok(())
    }

    fn frame(
        library: &mut Library,
        root: &Path,
        ctx: &egui::Context,
        events: Vec<Event>,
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
                    pick = library.show(ui, root, "Project");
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
