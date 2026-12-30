//! Local to this workspace, outside shared preferences and the user's project.
use super::{Desktop, egui};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub(crate) struct WindowMode {
    path: PathBuf,
    initial: bool,
    maximized: bool,
}

impl WindowMode {
    pub(crate) fn load(dir: &Path) -> Self {
        let path = dir.join("window-mode");
        let initial = std::fs::read(&path).is_ok_and(|value| value == b"maximized");
        Self {
            path,
            initial,
            maximized: initial,
        }
    }

    pub(crate) fn viewport(&self, builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
        // On Windows winit reapplies an explicit inner size after maximizing.
        // Let the window manager choose the work area of the current display.
        if self.maximized {
            builder.with_maximized(true)
        } else {
            builder.with_inner_size([1180., 800.])
        }
    }

    pub(super) fn observe(&mut self, info: &egui::ViewportInfo) {
        if info.minimized != Some(true)
            && info.fullscreen != Some(true)
            && let Some(maximized) = info.maximized
        {
            self.maximized = maximized;
        }
    }

    // Save once on native exit, including an updater restart. Transient frames
    // while the workspace is shutting down must not change the last visible mode.
    pub(super) fn save(&self) -> std::io::Result<()> {
        if self.initial != self.maximized {
            let mut file = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
            file.write_all(if self.maximized {
                b"maximized"
            } else {
                b"normal"
            })?;
            file.persist(&self.path)?;
        }
        Ok(())
    }
}

impl Desktop {
    pub(crate) fn attach_window_mode(&mut self, mode: WindowMode) {
        self.window_mode = Some(mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_maximize_and_restore_across_exits_only_in_this_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let mut window = WindowMode::load(dir.path());
        assert!(!window.maximized);
        window.observe(&egui::ViewportInfo {
            maximized: Some(true),
            ..Default::default()
        });
        window.observe(&egui::ViewportInfo {
            minimized: Some(true),
            maximized: Some(false),
            ..Default::default()
        });
        window.observe(&egui::ViewportInfo {
            fullscreen: Some(true),
            maximized: Some(false),
            ..Default::default()
        });
        window.observe(&egui::ViewportInfo::default());
        window.save().unwrap();
        assert!(!WindowMode::load(other.path()).maximized);
        let mut restored = WindowMode::load(dir.path());
        let start = restored.viewport(egui::ViewportBuilder::default());
        assert_eq!(start.maximized, Some(true));
        assert!(start.inner_size.is_none());
        restored.observe(&egui::ViewportInfo {
            maximized: Some(false),
            ..Default::default()
        });
        restored.save().unwrap();
        let start = WindowMode::load(dir.path()).viewport(egui::ViewportBuilder::default());
        assert_ne!(start.maximized, Some(true));
        assert_eq!(start.inner_size, Some(egui::vec2(1180., 800.)));
    }
}
