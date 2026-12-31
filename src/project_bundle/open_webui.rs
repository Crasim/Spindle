//! Text-only interoperability. Never serialize a ThreadInfo, a project path or a tool result.
use crate::{
    conversation_import::MAX_BYTES,
    state::Conversation,
    sync::core::{hex, sha256},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub(crate) fn encode(project: &str, chats: &[Conversation]) -> Result<(Vec<u8>, usize)> {
    let group = format!("spindle-{}", hex(&sha256(project.as_bytes())));
    let mut out = vec![b'['];
    let mut count = 0;
    for (index, c) in chats.iter().enumerate() {
        let t = &c.thread;
        let mut models = Vec::new();
        let mut messages = serde_json::Map::new();
        let mut previous = None::<String>;
        let mut first_user = None;
        let mut first = None;
        let mut last = None;
        let mut text_len = 0;
        for (i, msg) in c.history.iter().enumerate() {
            msg.check_page()?;
            if !matches!(msg.role.as_str(), "user" | "assistant") || t.tool_results.contains(&i) {
                continue;
            }
            if msg.content.trim().is_empty() {
                continue;
            }
            text_len += msg.content.len();
            ensure!(
                text_len <= MAX_BYTES as usize,
                "Project exceeds the 64 MiB Open WebUI transfer limit"
            );
            let id = format!("m{i}");
            if let Some(parent) = previous.as_ref() {
                messages.get_mut(parent).unwrap()["childrenIds"] = json!([id]);
            }
            let mut node = json!({"id":id,"parentId":previous,"childrenIds":[],"role":msg.role,"content":msg.content,"done":true});
            let when = if msg.role == "user" {
                first_user.get_or_insert_with(|| {
                    msg.content
                        .trim()
                        .lines()
                        .next()
                        .unwrap()
                        .chars()
                        .take(96)
                        .collect::<String>()
                });
                t.turns.get(&(i + 1)).and_then(|turn| turn.request_at)
            } else {
                let turn = t.turns.get(&i);
                if let Some(model) = turn
                    .map(|turn| turn.model.as_str())
                    .filter(|m| !m.is_empty())
                {
                    node["model"] = json!(model);
                    if !models.contains(&model) {
                        models.push(model);
                    }
                }
                turn.and_then(|turn| turn.reply_at)
            };
            if let Some(when) = when {
                node["timestamp"] = json!(when);
                first.get_or_insert(when);
                last = Some(when);
            }
            messages.insert(id.clone(), node);
            previous = Some(id);
        }
        let Some(first_user) = first_user else {
            continue;
        };
        // The first message in an untitled chat can be a hidden system prompt.
        let title = if t.title.trim().is_empty() {
            &first_user
        } else {
            &t.title
        };
        let history = json!({"currentId":previous,"messages":Value::Object(messages)});
        let id = if let Some(original) = t
            .imported_from
            .as_deref()
            .and_then(|s| s.strip_prefix("open-webui:"))
        {
            original.to_owned()
        } else {
            let digest = sha256(&serde_json::to_vec(&(&group, index, title, &history))?);
            format!("spindle-{}", hex(&digest))
        };
        // Never put new chats into an existing (potentially shared) remote folder automatically.
        let row = json!({"id":id, "title":title, "pinned":t.pinned, "archived":t.archived,
            "created_at":first,"updated_at":last, "folder_id":null,
            "meta":{"spindle_project":{"name":project,"id":group}},
            "chat":{"title":title,"models":models,"history":history}});
        if count > 0 {
            out.push(b',');
        }
        serde_json::to_writer(&mut out, &row)?;
        ensure!(
            out.len() < MAX_BYTES as usize,
            "Project exceeds the 64 MiB Open WebUI transfer limit"
        );
        count += 1;
    }
    ensure!(
        count > 0,
        "This project has no chats with user messages to export"
    );
    out.push(b']');
    Ok((out, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ollama::Message, state::Turn};
    #[test]
    fn open_webui_project_round_trip_keeps_the_tree_without_private_configuration() -> Result<()> {
        let mut c = Conversation::default();
        c.thread.title = "折り紙 🧵".into();
        c.thread.pinned = true;
        c.thread.project = Some("private-path".into());
        c.thread.turns.insert(
            3,
            Turn {
                model: "local".into(),
                reply_at: Some(144),
                ..Default::default()
            },
        );
        c.history = vec![
            Message::new("system", "private-system"),
            Message::new("user", "résumé 👩‍💻"),
            Message::new("tool", "private-output"),
            Message::new("assistant", "🧭 𝔸"),
            Message::new("user", "次"),
        ]
        .into();
        let mut d = c.clone();
        d.thread.title.clear();
        d.thread.archived = true;
        let (data, n) = encode("作業 🧶", &[c, d, Conversation::default()])?;
        assert_eq!(n, 2);
        assert!(!std::str::from_utf8(&data)?.contains("private-"));
        let value: Value = serde_json::from_slice(&data)?;
        assert!(value[0]["folder_id"].is_null());
        let h = &value[0]["chat"]["history"];
        assert_eq!(h["currentId"], "m4");
        assert_eq!(value[1]["chat"]["title"], "résumé 👩‍💻");
        assert_eq!(h["messages"]["m1"]["childrenIds"], json!(["m3"]));
        assert_eq!(h["messages"]["m3"]["parentId"], "m1");
        assert_eq!(h["messages"]["m3"]["timestamp"], 144);
        assert_eq!(h["messages"]["m4"]["childrenIds"], json!([]));
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("transfer.json");
        std::fs::write(&path, &data)?;
        let book = crate::migration::inspect(&[("open-webui".into(), path)], false)?;
        assert_eq!(book.groups.len(), 1);
        let group = &book.groups[0];
        assert_eq!(group.name, "作業 🧶");
        assert_eq!(group.chats.len(), 2);
        assert_eq!(group.chats[0].messages[0].content, "résumé 👩‍💻");
        assert_eq!(group.chats[0].messages[1].content, "🧭 𝔸");
        assert!(group.chats[1].archived);
        Ok(())
    }
}
