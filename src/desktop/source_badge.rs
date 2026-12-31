use crate::state::ThreadInfo;
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Badge<'a> {
    kind: &'a str,
    mode: &'static str,
}

pub(super) fn source_name(kind: &str) -> &'static str {
    match kind.strip_prefix("branch-").unwrap_or(kind) {
        "Spindle" => "Spindle",
        "spindle-export" => "Spindle export",
        "openai" => "ChatGPT",
        "claude" => "Claude",
        "open-webui" => "Open WebUI",
        "openclaw" => "OpenClaw",
        "Imported" => "Imported",
        other => crate::libraries::label(other),
    }
}

impl<'a> Badge<'a> {
    pub(super) fn for_chat(state: &'a crate::state::State, id: u64) -> Option<Self> {
        let (thread, _) = state.thread_data(id)?;
        Self::copy(thread).or_else(|| {
            // Older releases kept the last branch link only on the source device.
            let (key, _) = state
                .libraries
                .branches
                .iter()
                .find(|(_, (chat, _))| *chat == id)?;
            Some(Self {
                kind: state.libraries.session(key).map_or("", |row| &row.kind),
                mode: "Detached branch",
            })
        })
    }

    pub(super) fn copy(thread: &'a ThreadInfo) -> Option<Self> {
        let origin = thread.imported_from.as_deref()?;
        let kind = origin.split_once(':').map_or("", |(kind, _)| kind);
        Some(match kind.strip_prefix("branch-") {
            Some(kind) => Self {
                kind,
                mode: "Detached branch",
            },
            None => Self {
                kind,
                mode: "Imported copy",
            },
        })
    }
    pub(super) fn connected(row: &'a crate::libraries::Session, send: bool) -> Self {
        Self {
            kind: &row.kind,
            mode: if row.unavailable {
                "Source unavailable"
            } else if !row.host.is_empty() {
                "Synced read-only copy"
            } else if send {
                "Connected send · Experimental"
            } else {
                "Read-only source"
            },
        }
    }
    pub(super) fn description(self) -> String {
        let name = source_name(self.kind);
        format!("{name} · {}", self.mode)
    }
    fn logo(self, ctx: &egui::Context) -> Option<(egui::TextureHandle, bool)> {
        let (name, bytes, tint): (&str, &[u8], bool) = match self.kind {
            "codex" | "openai" => (
                "openai",
                include_bytes!("../../assets/sources/openai.png"),
                true,
            ),
            "claude" | "claude-code" => (
                "claude",
                include_bytes!("../../assets/sources/claude-color.png"),
                false,
            ),
            "opencode" => (
                "opencode",
                include_bytes!("../../assets/sources/opencode.png"),
                false,
            ),
            _ => return None,
        };
        let id = egui::Id::new(("source-logo", name));
        if let Some(tex) = ctx.data_mut(|d| d.get_temp::<egui::TextureHandle>(id)) {
            return Some((tex, tint));
        }
        let mut pixels = image::load_from_memory(bytes)
            .ok()?
            .thumbnail(48, 48)
            .into_rgba8();
        if tint {
            for p in pixels.pixels_mut() {
                p.0[..3].fill(255);
            }
        }
        let size = [pixels.width() as usize, pixels.height() as usize];
        let tex = ctx.load_texture(
            name,
            egui::ColorImage::from_rgba_unmultiplied(size, &pixels),
            egui::TextureOptions::LINEAR,
        );
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        Some((tex, tint))
    }
    fn tag(self) -> Option<&'static str> {
        match self.kind {
            "open-webui" => Some("WebUI"),
            "spindle-export" => Some("Export"),
            "openclaw" => Some("Claw"),
            "hermes" => Some("Hermes"),
            _ => None,
        }
    }
    pub(super) fn width(self) -> f32 {
        if self.tag().is_some() { 46. } else { 16. }
    }
    pub(super) fn show(self, ui: &mut egui::Ui) {
        let size = egui::vec2(self.width(), 16.);
        let description = self.description();
        let r = if let Some(tag) = self.tag() {
            let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, 4., ui.visuals().faint_bg_color);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tag,
                egui::FontId::proportional(11.),
                ui.visuals().text_color(),
            );
            r
        } else if let Some((tex, tint)) = self.logo(ui.ctx()) {
            let image = egui::Image::new((tex.id(), size));
            ui.add(if tint {
                image.tint(ui.visuals().text_color())
            } else {
                image
            })
        } else {
            let initial = description.chars().next().unwrap_or('?').to_string();
            ui.add_sized(
                size,
                egui::Label::new(egui::RichText::new(initial).strong().small()),
            )
        };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Image, true, &description));
        r.on_hover_text(description);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origin_follows_transcript_and_logo_decodes() {
        let ctx = egui::Context::default();
        let mut t = ThreadInfo::default();
        assert!(Badge::copy(&t).is_none());
        t.model = "unrelated".into();
        for origin in ["codex:a", "branch-claude-code:b", "opencode:c"] {
            t.imported_from = Some(origin.into());
            let badge = Badge::copy(&t).unwrap();
            assert!(badge.logo(&ctx).is_some());
            assert_eq!(
                badge.description().contains("Detached"),
                origin.starts_with("branch-")
            );
        }
        t.imported_from = Some("custom:a".into());
        assert_eq!(
            Badge::copy(&t).unwrap().description(),
            "Unknown · Imported copy"
        );
        let mut row = crate::libraries::Session {
            kind: "codex".into(),
            ..Default::default()
        };
        assert!(
            Badge::connected(&row, false)
                .description()
                .contains("Read-only")
        );
        assert!(
            Badge::connected(&row, true)
                .description()
                .contains("Connected send")
        );
        row.host = "remote".into();
        assert!(
            Badge::connected(&row, false)
                .description()
                .contains("Synced")
        );
    }
}
