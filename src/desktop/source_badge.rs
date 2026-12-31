use crate::state::ThreadInfo;
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Badge<'a> {
    kind: &'a str,
    mode: &'static str,
}

pub(super) fn source_name(kind: &str) -> &str {
    match kind.strip_prefix("branch-").unwrap_or(kind) {
        "Spindle" => "Spindle",
        "spindle-export" => "Spindle export",
        "transfer" => "Spindle transfer",
        "openai" => "ChatGPT",
        "claude" => "Claude",
        "open-webui" => "Open WebUI",
        "openclaw" => "OpenClaw",
        "Imported" => "Imported",
        other => match crate::libraries::label(other) {
            "Unknown"
                if !other.is_empty()
                    && other.len() <= 64
                    && other
                        .chars()
                        .all(|c| c.is_alphanumeric() || "-_ .".contains(c)) =>
            {
                other
            }
            label => label,
        },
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
        let kind = origin.split_once(':').map_or("Imported", |(kind, _)| kind);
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
            "open-webui" => (
                "openwebui",
                include_bytes!("../../assets/sources/openwebui.png"),
                true,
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
    fn monogram(self) -> (char, egui::Color32) {
        use egui::Color32;
        let initial = source_name(self.kind)
            .chars()
            .find(|c| c.is_alphanumeric())
            .and_then(|c| c.to_uppercase().next())
            .unwrap_or('?');
        // Only the source selects the color. Sessions, branches and sync state
        // for the same provider should always look alike.
        let color = match self.kind {
            "hermes" => Color32::from_rgb(116, 66, 171),
            "openclaw" => Color32::from_rgb(178, 58, 45),
            "spindle-export" | "transfer" => Color32::from_rgb(12, 110, 86),
            "Imported" | "" => Color32::from_rgb(77, 91, 109),
            other => {
                const COLORS: [Color32; 6] = [
                    Color32::from_rgb(42, 88, 165),
                    Color32::from_rgb(151, 57, 112),
                    Color32::from_rgb(137, 81, 19),
                    Color32::from_rgb(22, 100, 128),
                    Color32::from_rgb(84, 74, 161),
                    Color32::from_rgb(65, 102, 37),
                ];
                COLORS[(egui::Id::new(other).value() % COLORS.len() as u64) as usize]
            }
        };
        (initial, color)
    }
    pub(super) fn width(self) -> f32 {
        16.
    }
    pub(super) fn show(self, ui: &mut egui::Ui) {
        let size = egui::Vec2::splat(self.width());
        let description = self.description();
        let r = if let Some((tex, tint)) = self.logo(ui.ctx()) {
            let image = egui::Image::new((tex.id(), size));
            ui.add(if tint {
                image.tint(ui.visuals().text_color())
            } else {
                image
            })
        } else {
            let (initial, color) = self.monogram();
            let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect_filled(rect, 4., color);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                initial,
                egui::FontId::proportional(12.),
                egui::Color32::WHITE,
            );
            r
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
        for origin in [
            "codex:a",
            "branch-claude-code:b",
            "opencode:c",
            "open-webui:d",
        ] {
            t.imported_from = Some(origin.into());
            let badge = Badge::copy(&t).unwrap();
            assert_eq!(badge.width(), 16.);
            let (texture, tint) = badge.logo(&ctx).unwrap();
            if origin == "open-webui:d" {
                assert!(tint);
                assert_eq!(texture.name(), "openwebui");
                assert_eq!(badge.description(), "Open WebUI · Imported copy");
            }
            assert_eq!(
                badge.description().contains("Detached"),
                origin.starts_with("branch-")
            );
        }
        t.imported_from = Some("custom:a".into());
        assert_eq!(
            Badge::copy(&t).unwrap().description(),
            "custom · Imported copy"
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

    #[test]
    fn fallback_is_one_letter_in_the_same_space_for_all_source_modes() {
        let ctx = egui::Context::default();
        let mut thread = ThreadInfo::default();
        let mut colors = Vec::new();
        for (kind, initial) in [
            ("hermes", 'H'),
            ("openclaw", 'O'),
            ("spindle-export", 'S'),
            ("custom", 'C'),
        ] {
            thread.imported_from = Some(format!("{kind}:one"));
            let copy = Badge::copy(&thread).unwrap();
            assert_eq!(copy.width(), 16.);
            assert!(copy.logo(&ctx).is_none());
            let (letter, color) = copy.monogram();
            assert_eq!(initial, letter);
            assert!(!colors.contains(&color));
            colors.push(color);
            let session = crate::libraries::Session {
                kind: kind.into(),
                ..Default::default()
            };
            assert_eq!(
                Badge::connected(&session, false).monogram(),
                (letter, color)
            );
            thread.imported_from = Some(format!("branch-{kind}:two"));
            assert_eq!(Badge::copy(&thread).unwrap().monogram(), (letter, color));
        }
    }
}
