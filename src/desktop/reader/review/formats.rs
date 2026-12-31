use super::{Content, MAX_TEXT, Path, Syntax, egui, extension, model, short_text};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

fn log_text(buf: &[u8], truncated: bool) -> Result<String, String> {
    if let Ok(text) = crate::documents::decode_prefix(buf, truncated) {
        return Ok(text);
    }
    if buf.starts_with(&[0xff, 0xfe]) || buf.starts_with(&[0xfe, 0xff]) {
        return Err("Incomplete UTF-16 log.".into());
    }
    Ok(buf.iter().copied().map(crate::documents::cp1252).collect())
}

pub(super) fn load(path: &Path, disk: &Path, len: u64, json: bool) -> Result<Content, String> {
    let ext = extension(path);
    let mut file = File::open(disk).map_err(|e| e.to_string())?;
    if crate::model_preview::supported(&ext) {
        return model::load(file, len, disk, &ext)
            .map(Content::Model)
            .map_err(|e| format!("{} preview unavailable. {e}", ext.to_uppercase()));
    }
    let mut buf = Vec::new();
    (&mut file)
        .take((MAX_TEXT + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if Syntax::for_file(path) == Syntax::Log {
        if !buf.starts_with(&[0xff, 0xfe])
            && !buf.starts_with(&[0xfe, 0xff])
            && (buf.contains(&0)
                || buf
                    .iter()
                    .filter(|&&b| b < 9 || (14..=26).contains(&b))
                    .count()
                    > buf.len() / 32)
        {
            return Ok(Content::Binary(format!(
                "Binary log · {len} bytes\nThis file contains non-text records."
            )));
        }
        if buf.len() <= MAX_TEXT {
            return log_text(&buf, false).map(Content::Text);
        }
        let mut tail = vec![0; MAX_TEXT];
        file.seek(SeekFrom::End(-(MAX_TEXT as i64)))
            .and_then(|_| file.read_exact(&mut tail))
            .map_err(|e| e.to_string())?;
        let start = log_text(&buf[..MAX_TEXT], true)?;
        let end = if buf.starts_with(&[0xff, 0xfe]) || buf.starts_with(&[0xfe, 0xff]) {
            let mut bytes = buf[..2].to_vec();
            let a = [tail[0], tail[1]];
            let word = if bytes[0] == 0xff {
                u16::from_le_bytes(a)
            } else {
                u16::from_be_bytes(a)
            };
            let skip = if (0xdc00..=0xdfff).contains(&word) {
                2
            } else {
                0
            };
            bytes.extend_from_slice(&tail[skip..]);
            crate::documents::decode(&bytes).map_err(|e| e.to_string())?
        } else {
            let offset = tail
                .iter()
                .take(3)
                .take_while(|b| **b & 0xc0 == 0x80)
                .count();
            log_text(&tail[offset..], false)?
        };
        return Ok(Content::Log(start, end));
    }
    if let Ok(text) = short_text(&buf, json) {
        return Ok(text);
    }
    let description = match buf.get(..4) {
        Some(b"RSCC") => "Godot compressed resource",
        Some(b"RSRC") => "Godot binary resource",
        Some(b"GST2") => "Godot texture",
        Some(b"8BPS") => "Photoshop document",
        Some(b"RIFF") => "RIFF media",
        Some(b"PK\x03\x04") => "ZIP container",
        _ if buf.get(4..8) == Some(b"ftyp") => "MP4 media",
        _ => "Binary file",
    };
    let mut info = format!("{description}\n{} · {len} bytes", ext.to_uppercase());
    if buf.starts_with(b"GST2") && buf.len() >= 16 {
        let width = u32::from_le_bytes(buf[8..12].try_into().unwrap());
        let height = u32::from_le_bytes(buf[12..16].try_into().unwrap());
        info.push_str(&format!("\n{width} × {height}"));
    }
    info.push_str("\n\nHeader · hexadecimal\n");
    for row in buf[..buf.len().min(128)].chunks(8) {
        for byte in row {
            info.push_str(&format!("{byte:02X} "));
        }
        info.push('\n');
    }
    Ok(Content::Binary(info))
}

pub(super) fn text_preview(ui: &mut egui::Ui, path: &Path, text: &str, tail: bool) {
    let syntax = Syntax::for_file(path);
    if syntax == Syntax::Log && text.len() >= MAX_TEXT - 8 {
        ui.weak(if tail { "Last 64 KiB" } else { "First 64 KiB" });
    }
    let dark = ui.visuals().dark_mode;
    let lines = text.lines().collect::<Vec<_>>();
    let height = ui.text_style_height(&egui::TextStyle::Monospace).max(15.);
    egui::ScrollArea::both()
        .id_salt(("review-text", path, tail))
        .stick_to_bottom(tail)
        .auto_shrink([false, false])
        .show_rows(ui, height, lines.len(), |ui, rows| {
            for i in rows {
                ui.horizontal(|ui| {
                    if syntax != Syntax::Plain && syntax != Syntax::Log {
                        ui.label(
                            egui::RichText::new(format!("{:>4}", i + 1))
                                .monospace()
                                .weak()
                                .size(11.),
                        );
                    }
                    ui.add(
                        egui::Label::new(syntax.layout(lines[i], dark))
                            .selectable(true)
                            .extend(),
                    );
                });
            }
        });
}
