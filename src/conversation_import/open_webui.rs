//! Offline import. Only visible text crosses the boundary, never provider
//! configuration, attachments, tool invocations, paths or system prompts.
use super::{conversation, conversation_text, message};
use crate::{
    notebook,
    state::{Conversation, Turn},
};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

// No extraction to disk. Only the stem becomes a candidate title, and
// save_note applies the same collision and filename rules as a JSON import.
pub(super) fn markdown_zip(mut zip: zip::ZipArchive<std::fs::File>) -> Result<Batch> {
    use std::io::Read;
    ensure!(
        zip.len() <= super::MAX_MARKDOWN_FILES,
        "Too many entries in the note ZIP"
    );
    let mut batch = Batch::default();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let file = zip.by_index(i)?;
        let name = file.name();
        let Some(relative) = name.strip_prefix("notes/") else {
            anyhow::bail!("Choose a Spindle notes ZIP or an export with conversations.json");
        };
        ensure!(
            file.enclosed_name().is_some()
                && !file.is_symlink()
                && !relative.contains(['\\', ':'])
                && !relative.split('/').any(|s| s.starts_with('.')),
            "Unsafe note path in ZIP"
        );
        if file.is_dir() {
            continue;
        }
        let path = Path::new(relative);
        ensure!(
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md")),
            "Expected Markdown notes in the ZIP"
        );
        let title = path.file_stem().unwrap().to_string_lossy().into_owned();
        let mut text = String::new();
        file.take(1024 * 1024 + 1).read_to_string(&mut text)?;
        total += text.len() as u64;
        ensure!(
            text.len() <= 1024 * 1024 && total <= super::MAX_BYTES,
            "Note ZIP exceeds the import limit"
        );
        batch.notes.push((title, text));
    }
    ensure!(!batch.notes.is_empty(), "No notes in this ZIP");
    Ok(batch)
}

#[derive(Default)]
pub(crate) struct Batch {
    pub chats: Vec<Conversation>,
    // Preview metadata only. A foreign folder ID must never become a local path.
    pub folders: std::collections::BTreeMap<usize, (String, Option<String>)>,
    pub notes: Vec<(String, String)>,
    pub skipped: usize,
}

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

// A copied chat can contain answers from multiple models or regenerated
// branches. Walk back from the selected answer rather than sorting siblings.
fn selected(body: &Value) -> Option<Vec<&Value>> {
    let history = &body["history"];
    if let Some(map) = history["messages"].as_object().filter(|m| !m.is_empty()) {
        let mut id = field(history, "currentId").or_else(|| field(history, "current_id"));
        if id.is_none() && body["messages"].as_array().is_none_or(Vec::is_empty) {
            let parents: HashSet<_> = map.values().filter_map(|m| field(m, "parentId")).collect();
            let mut tips = map
                .keys()
                .map(String::as_str)
                .filter(|id| !parents.contains(id));
            id = tips.next();
            if tips.next().is_some() {
                return None;
            }
        }
        if let Some(mut at) = id {
            let mut path = Vec::new();
            let mut seen = HashSet::new();
            loop {
                if !seen.insert(at) {
                    return None;
                }
                let row = map.get(at)?;
                path.push(row);
                match row.get("parentId").or_else(|| row.get("parent_id")) {
                    None | Some(Value::Null) => break,
                    Some(Value::String(p)) if p.is_empty() => break,
                    Some(Value::String(p)) => at = p,
                    _ => return None,
                }
            }
            path.reverse();
            return Some(path);
        }
    }
    Some(body["messages"].as_array()?.iter().collect())
}

fn stamp(v: &Value) -> Option<i64> {
    let n = v.as_i64().or_else(|| v.as_str()?.parse().ok())?;
    let n = if n > 100_000_000_000 { n / 1000 } else { n };
    (1..=32_503_680_000).contains(&n).then_some(n)
}
fn digest(bytes: &[u8]) -> String {
    crate::sync::core::hex(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref())
}
fn read_chat(row: &Value) -> Option<Conversation> {
    let body = row.get("chat").unwrap_or(row);
    let mut lines = Vec::new();
    let mut turns = Vec::new();
    let mut request = None;
    let mut last_model = String::new();
    for item in selected(body)? {
        let Some(line) = message(
            item["role"].as_str().unwrap_or(""),
            conversation_text(&item["content"]),
        ) else {
            continue;
        };
        let when = stamp(&item["timestamp"]);
        if line.role == "user" {
            request = when;
        } else {
            let model = field(item, "model")
                .or_else(|| field(item, "modelName"))
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(150)
                .collect::<String>();
            if !model.is_empty() {
                last_model.clone_from(&model);
            }
            if when.is_some() || request.is_some() || !model.is_empty() {
                turns.push((
                    lines.len(),
                    Turn {
                        model,
                        request_at: request,
                        reply_at: when,
                        ..Default::default()
                    },
                ));
            }
        }
        lines.push(line);
    }
    let mut chat = conversation(field(row, "title").or_else(|| field(body, "title")), lines)?;
    let t = &mut chat.thread;
    for (i, turn) in turns {
        t.turns.insert(i, turn);
    }
    t.archived = row["archived"] == true || body["archived"] == true;
    t.pinned = row["pinned"] == true || body["pinned"] == true;
    let id = field(row, "id")
        .or_else(|| field(body, "id"))
        .filter(|id| *id != "local");
    let key = match id {
        Some(id)
            if id.len() <= 110
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) =>
        {
            id.to_owned()
        }
        Some(id) => format!("id-{}", digest(id.as_bytes())),
        None => format!(
            "content-{}",
            digest(&serde_json::to_vec(&(t.title.as_str(), &chat.history)).ok()?)
        ),
    };
    t.imported_from = Some(format!("open-webui:{key}"));
    if !last_model.is_empty() {
        t.imported_usage = Some(crate::project_usage::Imported {
            model: last_model,
            ..Default::default()
        });
    }
    Some(chat)
}

fn md(content: &Value) -> Option<&str> {
    [content.get("md"), content.get("markdown"), Some(content)]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|s| !s.trim().is_empty())
}
fn read_note(row: &Value) -> Option<(String, String)> {
    let data = row.get("data").unwrap_or(row);
    let title = field(row, "title").or_else(|| field(data, "title"))?;
    let text = if let Some(pages) = data["pages"].as_array().filter(|p| !p.is_empty()) {
        let mut out = Vec::new();
        for page in pages {
            if let Some(body) = md(&page["content"]) {
                let name = field(page, "title").or_else(|| field(page, "name"));
                out.push(match name {
                    Some(n) if pages.len() > 1 || n != title => format!("## {n}\n\n{body}"),
                    _ => body.to_owned(),
                });
            }
        }
        out.join("\n\n")
    } else {
        md(&data["content"])
            .or_else(|| field(data, "markdown"))?
            .to_owned()
    };
    (!text.trim().is_empty() && text.len() <= 1024 * 1024).then(|| (title.to_owned(), text))
}

impl Batch {
    pub fn from_json(value: &Value) -> Self {
        let mut out = Self::default();
        if value.get("chats").is_some() || value.get("notes").is_some() || value["items"].is_array()
        {
            for k in ["chats", "notes", "items"] {
                for row in value[k].as_array().into_iter().flatten() {
                    // Blank Markdown files can be intentional in a Spindle notebook.
                    if value["format"] == "spindle-data-v1"
                        && let (Some(title), Some(text)) =
                            (field(row, "title"), row["data"]["content"].as_str())
                        && text.len() <= 1024 * 1024
                    {
                        out.notes.push((title.to_owned(), text.to_owned()));
                        continue;
                    }
                    out.push(row, k == "notes");
                }
            }
        } else if let Some(rows) = value.as_array() {
            for row in rows {
                out.push(row, false);
            }
        } else {
            out.push(value, false);
        }
        if value["format"] == "spindle-data-v1" {
            for c in &mut out.chats {
                if let Some(origin) = &mut c.thread.imported_from {
                    *origin = origin.replacen("open-webui:", "spindle-export:", 1);
                }
            }
        }
        out
    }
    fn push(&mut self, row: &Value, note: bool) {
        if let Some(c) = read_chat(row) {
            let project = &row["meta"]["spindle_project"];
            let folder = field(row, "folder_id")
                .or_else(|| field(&row["chat"], "folder_id"))
                .or_else(|| field(&row["folder"], "id"))
                .or_else(|| field(project, "id"));
            if let Some(id) = folder.filter(|s| s.len() <= 512 && !s.chars().any(char::is_control))
            {
                let title = field(row, "folder_name")
                    .or_else(|| field(&row["folder"], "name"))
                    .or_else(|| field(project, "name"))
                    .map(|s| s.chars().filter(|ch| !ch.is_control()).take(100).collect());
                self.folders
                    .insert(self.chats.len(), (id.to_owned(), title));
            }
            self.chats.push(c);
        } else if (note
            || row.get("data").is_some()
            || (row.get("content").is_some()
                && row.get("role").is_none()
                && row.get("type").is_none())
            || row["pages"].is_array())
            && let Some(n) = read_note(row)
        {
            self.notes.push(n);
        } else {
            self.skipped += 1;
        }
    }
}

// Keep every new note in Spindle's library, even when an Obsidian vault
// happens to be open in the editor. Never overwrite a local edit.
pub(crate) fn save_note(root: &Path, title: &str, text: &str) -> Result<bool> {
    let name = title
        .trim()
        .trim_end_matches(".md")
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:<>\"|?*".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>();
    let mut name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    name.truncate(name.floor_char_boundary(112));
    let mut name = name.trim_matches([' ', '.']).to_owned();
    let device = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if name.is_empty()
        || ["NUL", "CON", "AUX", "PRN"].contains(&device.as_str())
        || (device.starts_with("COM") || device.starts_with("LPT")) && device.len() == 4
    {
        name = format!("Imported {name}").trim().to_owned();
    }
    for attempt in 0..=1 {
        let label = if attempt == 0 {
            name.clone()
        } else {
            format!("{name} ({})", &digest(text.as_bytes())[..12])
        };
        let filename = format!("{label}.md");
        let relative = Path::new(&filename);
        if root.join(relative).symlink_metadata().is_ok() {
            if notebook::read(root, relative).is_ok_and(|s| s == text) {
                return Ok(false);
            }
            continue;
        }
        notebook::create(root, &filename, text)?;
        return Ok(true);
    }
    anyhow::bail!("A different note already uses this name")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn long_pasted_title_is_stable_across_restores() {
        let prefix = "界".repeat(95);
        let source = json!({"title":format!("{prefix}   \n{}", "more ".repeat(25000)),
            "messages":[{"role":"user","content":"Question"}]});
        let title = read_chat(&source).unwrap().thread.title;
        assert_eq!(title, prefix);
        let restored = read_chat(&json!({"title":title,"messages":source["messages"]})).unwrap();
        assert_eq!(restored.thread.title, title);
    }

    #[test]
    fn import_active_path_metadata_and_mixed_notes() -> Result<()> {
        let v = json!({"chats":[{"id":"a","title":"Tide","archived":true,"pinned":true,"chat":{
            "messages":[{"role":"user","content":"stale"}],
            "history":{"currentId":"b","messages":{
                "a":{"parentId":null,"role":"user","content":"Ask","timestamp":1700000000},
                "z":{"parentId":"a","role":"assistant","content":"stale alt"},
                "t":{"parentId":"a","role":"tool","content":"not a message"},
                "b":{"parentId":"t","role":"assistant","model":"test/model","timestamp":1700000123000i64,
                    "content":[{"type":"text","text":"First"},{"type":"image_url","url":"file:///no"},{"type":"text","text":"Second"}]}
            }}
        }},{"id":"malformed","chat":{"history":{"currentId":"loop","messages":{"loop":{"parentId":"loop","role":"user","content":"loop"}}}}}],
        "notes":[{"title":"Plan","data":{"content":{"md":"Hello"}}},{"title":"Pages","data":{"pages":[
            {"title":"One","content":{"md":"A"}},{"title":"Two","content":{"md":"B"}}]}}]});
        let batch = Batch::from_json(&v);
        assert_eq!(
            (batch.chats.len(), batch.skipped, batch.notes.len()),
            (1, 1, 2)
        );
        let c = &batch.chats[0];
        assert_eq!(c.history.len(), 2);
        assert_eq!(c.history[1].content, "First\nSecond");
        assert!(c.thread.archived && c.thread.pinned);
        assert_eq!(c.thread.imported_from.as_deref(), Some("open-webui:a"));
        let t = c.thread.turns.get(&1).unwrap();
        assert_eq!(t.model, "test/model");
        assert_eq!(t.request_at, Some(1700000000));
        assert_eq!(t.reply_at, Some(1700000123));
        assert_eq!(batch.notes[1].1, "## One\n\nA\n\n## Two\n\nB");
        Ok(())
    }

    #[test]
    fn imported_notes_never_overwrite_or_escape() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("notes");
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        fs::write(root.join("Title.md"), "locally edited")?;
        assert!(save_note(&root, "Title", "other")?);
        assert!(!save_note(&root, "Title", "other")?);
        assert!(save_note(&root, "../../Hello", "safe")?);
        assert_eq!(fs::read_to_string(root.join("Title.md"))?, "locally edited");
        assert_eq!(notebook::list(&root)?.len(), 3);
        assert!(!tmp.path().join("Hello.md").exists());
        Ok(())
    }
}
