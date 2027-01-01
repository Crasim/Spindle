use super::*;
use crate::state::State;

pub(super) fn generic_title(title: &str) -> bool {
    let s = title.trim();
    matches!(
        s.trim_end_matches(['.', '!', '?'])
            .to_ascii_lowercase()
            .as_str(),
        "" | "guardian review"
            | "untitled"
            | "untitled conversation"
            | "new chat"
            | "new conversation"
            | "imported conversation"
            | "continue"
            | "resume"
            | "retry"
            | "try again"
    ) || [
        "<",
        "{",
        "[{",
        "[\"",
        "\x60\x60\x60",
        "# Files mentioned",
        "# AGENTS.md",
        "## My request",
        "eyJ",
    ]
    .iter()
    .any(|p| s.starts_with(p))
        || ["\u{fffd}", "â€", "ðŸ", "Ã©", "Ã¼"]
            .iter()
            .any(|p| s.contains(p))
        || (s.len() >= 24
            && s.bytes().any(|b| b.is_ascii_digit())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-:".contains(&b)))
}

pub(crate) fn prompt_title(prompt: &str) -> Option<String> {
    let mut text = prompt
        .get(..prompt.floor_char_boundary(prompt.len().min(65536)))?
        .trim();
    let decoded;
    if text.starts_with("<wake ") || text.starts_with("<wake>") || text.starts_with("<relay ") {
        let doc = roxmltree::Document::parse(text).ok()?;
        let root = doc.root_element();
        let node = if root.has_tag_name("wake") {
            let mut humans = root
                .descendants()
                .filter(|n| n.has_tag_name("message") && n.attribute("from") == Some("human"));
            humans
                .clone()
                .find(|n| n.attribute("trigger") == Some("true"))
                .or_else(|| humans.next())?
        } else {
            root
        };
        decoded = node
            .descendants()
            .filter(|n| n.is_text())
            .filter_map(|n| n.text())
            .collect::<Vec<_>>()
            .join(" ");
        text = decoded.trim();
    }
    if let Some((_, request)) = text.split_once("## My request") {
        text = request
            .trim_start_matches(" for Codex")
            .trim_start_matches(':')
            .trim();
    }
    if text.starts_with('<')
        || text.starts_with("# AGENTS.md")
        || text.starts_with("# Files mentioned")
    {
        return None;
    }
    text.lines()
        .map(str::trim)
        .find(|line| !generic_title(line))
        .map(|s| conversation_title(None, Some(s)))
}

pub(super) fn title_from_history<'a>(
    history: impl IntoIterator<Item = &'a Message>,
) -> Option<String> {
    history
        .into_iter()
        .filter(|m| m.role == "user")
        .find_map(|m| prompt_title(&m.content))
}

// Explicit names are often appended long after the first prompt. Only inspect a bounded tail when listing sessions.
pub(super) fn claude_tail_title(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(65536);
    file.seek(std::io::SeekFrom::Start(start)).ok()?;
    let mut ai = None;
    for line in BufReader::new(file.take(65536))
        .lines()
        .skip(usize::from(start > 0))
        .flatten()
    {
        if !(line.contains("\"custom-title\"") || line.contains("\"ai-title\"")) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v["type"] == "custom-title" {
            if let Some(title) = v["customTitle"].as_str().filter(|t| !generic_title(t)) {
                ai = Some((true, title.to_owned()));
            }
        } else if v["type"] == "ai-title" && !matches!(ai, Some((true, _))) {
            if let Some(title) = v["aiTitle"].as_str().filter(|t| !generic_title(t)) {
                ai = Some((false, title.to_owned()));
            }
        }
    }
    ai.map(|(_, s)| s)
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
pub(crate) struct Repair {
    pub id: u64,
    pub before: String,
    pub after: String,
}

pub(crate) fn repairs(state: &State) -> Vec<Repair> {
    std::iter::once((state.chat_id, &state.thread, &state.history))
        .chain(
            state
                .chats
                .iter()
                .map(|(&id, c)| (id, &c.thread, &c.history)),
        )
        .filter(|(_, t, _)| t.imported_from.is_some() && !t.title_edited && generic_title(&t.title))
        .filter_map(|(id, t, h)| {
            Some(Repair {
                id,
                before: t.title.clone(),
                after: title_from_history(h)?,
            })
        })
        .collect()
}

pub(crate) fn apply(state: &mut State, selected: Vec<Repair>) -> String {
    let mut candidates = repairs(state)
        .into_iter()
        .map(|r| (r.id, r))
        .collect::<HashMap<_, _>>();
    let mut count = 0;
    for r in selected {
        if candidates.remove(&r.id).as_ref() == Some(&r)
            && let Ok(t) = state.thread_mut(r.id)
        {
            t.title = r.after;
            count += 1;
        }
    }
    format!(
        "Updated {count} imported conversation title{}",
        if count == 1 { "" } else { "s" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles_from_real_request_preserve_original_and_review_changes() {
        let raw = r#"<wake reason="mention"><project><thread><message from="human">Earlier</message><message from="human" trigger="true">Let&#39;s explore 🦉 星</message></thread></project></wake>"#;
        let mut c = conversation(
            Some("chan_012345678901234567890"),
            vec![Message::new("user", raw.to_owned())],
        )
        .unwrap();
        assert_eq!(c.thread.title, "Let's explore 🦉 星");
        assert_eq!(c.history[0].content, raw);
        c.thread.imported_from = Some("claude-code:abc".into());
        c.thread.title = raw.to_owned();
        let mut s = State::default();
        s.chats.insert(88, c);
        let stale = repairs(&s);
        assert_eq!(stale.len(), 1);
        s.chats.get_mut(&88).unwrap().thread.title = "New chat".into();
        apply(&mut s, stale);
        assert_eq!(s.chats[&88].thread.title, "New chat");
        s.chats.get_mut(&88).unwrap().thread.title_edited = true;
        assert!(repairs(&s).is_empty());
        s.chats.get_mut(&88).unwrap().thread.title_edited = false;
        let valid = repairs(&s);
        apply(&mut s, valid);
        assert_eq!(s.chats[&88].thread.title, "Let's explore 🦉 星");
        assert!(repairs(&s).is_empty());
    }
}
