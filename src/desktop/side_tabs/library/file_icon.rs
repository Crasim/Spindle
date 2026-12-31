use crate::widgets::{self, Accent, Icon};
use eframe::egui::{self, Align2, Color32, FontId, Sense, Stroke};
use std::path::Path;

struct FileIcon {
    mark: &'static str,
    kind: &'static str,
    color: Accent,
}

impl FileIcon {
    fn for_name(name: &str) -> Option<Self> {
        use Accent::*;
        let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        let (mark, kind, color) = match extension.as_str() {
            "md" | "markdown" | "mdown" => ("M↓", "Markdown", Blue),
            "htm" | "html" => ("<>", "HTML", Orange),
            "css" | "scss" | "sass" | "less" => ("#", "Stylesheet", Violet),
            "js" | "jsx" | "cjs" | "mjs" => ("JS", "JavaScript", Yellow),
            "ts" | "tsx" | "cts" | "mts" => ("TS", "TypeScript", Blue),
            "py" | "pyw" | "pyi" => ("Py", "Python", Blue),
            "rs" => ("Rs", "Rust", Orange),
            "json" | "jsonc" | "jsonl" => ("{}", "JSON", Yellow),
            "toml" | "yaml" | "yml" | "ini" | "cfg" => ("≡", "Configuration", Indigo),
            "log" | "err" | "out" => ("LOG", "Log", Yellow),
            "glb" | "gltf" | "obj" | "fbx" | "stl" | "3mf" | "ply" | "scn" | "res" => ("3D", "3D asset", Violet),
            "gd" | "gdshader" | "gdshaderinc" => ("GD", "Godot source", Blue),
            "tscn" => ("SCN", "Godot scene", Green),
            "godot" | "import" | "tres" | "ctex" => ("GD", "Godot resource", Indigo),
            "c" | "h" | "cpp" | "hpp" | "cs" | "go" | "java" | "kt" | "swift" => {
                ("</>", "Source code", Blue)
            }
            "sh" | "bash" | "ps1" | "cmd" | "bat" => (">_", "Shell script", Green),
            "svg" | "svgz" => ("SVG", "Vector image", Violet),
            "jpg" | "jpeg" | "jfif" => ("JPG", "JPEG image", Orange),
            "png" => ("PNG", "PNG image", Magenta),
            "webp" => ("WebP", "WebP image", Green),
            "bmp" | "dib" => ("BMP", "Bitmap image", Indigo),
            "gif" => ("GIF", "GIF image", Violet),
            "ico" | "tif" | "tiff" | "avif" | "heic" => ("IMG", "Image", Magenta),
            "docx" | "doc" | "docm" => ("W", "Word document", Blue),
            "xlsx" | "xls" | "xlsm" | "xlsb" => ("X", "Excel workbook", Green),
            "csv" | "tsv" => ("▦", "Delimited table", Green),
            "pptx" | "ppt" => ("P", "Presentation", Orange),
            "pdf" => ("PDF", "PDF document", Red),
            "zip" | "tar" | "gz" | "7z" | "rar" => ("ARC", "Archive", Yellow),
            _ => return None,
        };
        Some(Self { mark, kind, color })
    }
}

pub(super) fn show(ui: &mut egui::Ui, name: &str, path: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(24., 22.), Sense::click());
    let icon = FileIcon::for_name(name);
    if let Some(icon) = &icon {
        // The folded corner and format mark remain recognizable without color.
        let rgb = icon.color.color();
        let ink = if ui.visuals().dark_mode {
            rgb
        } else {
            Color32::from_rgb(rgb.r() / 2, rgb.g() / 2, rgb.b() / 2)
        };
        let p = |x, y| rect.min + egui::vec2(x, y);
        ui.painter().add(egui::Shape::closed_line(
            vec![p(3., 1.), p(16., 1.), p(21., 6.), p(21., 21.), p(3., 21.)],
            Stroke::new(1.2_f32, ink),
        ));
        ui.painter().add(egui::Shape::line(
            vec![p(16., 1.), p(16., 6.), p(21., 6.)],
            Stroke::new(1_f32, ink),
        ));
        let size = match icon.mark.chars().count() {
            4.. => 7.5,
            3 => 9.,
            _ => 11.,
        };
        ui.painter().text(
            p(12., 13.5),
            Align2::CENTER_CENTER,
            icon.mark,
            FontId::monospace(size),
            ink,
        );
    } else {
        widgets::draw(
            ui,
            Icon::Document,
            rect.shrink(1.),
            ui.visuals().text_color(),
        );
    }
    let label = format!("Open {name}");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
    });
    response
        .on_hover_ui(|ui| {
            ui.add(egui::Label::new(path).wrap());
            ui.weak(icon.map_or("File", |i| i.kind));
        })
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_marks_cover_common_files_and_mixed_case_extensions() {
        let extensions = [
            "md", "html", "css", "js", "py", "svg", "JPG", "png", "WebP", "BMP", "docx", "xlsx",
        ];
        let marks: std::collections::HashSet<_> = extensions
            .iter()
            .map(|ext| {
                FileIcon::for_name(&format!("design.v2.{ext}"))
                    .unwrap()
                    .mark
            })
            .collect();
        assert_eq!(marks.len(), extensions.len());
        assert_eq!(FileIcon::for_name("image.jpeg").unwrap().mark, "JPG");
        assert!(FileIcon::for_name("LICENSE").is_none());
        assert!(FileIcon::for_name("unknown.blob").is_none());
    }
}
