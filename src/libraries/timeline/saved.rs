//! Offline projection of the visible messages already in Spindle. No native
//! library access, tool calls, new sync records or changes to the saved chats.
use super::{Post, Project, Source, Topic};
use crate::{conversation_import::titles::prompt_title, state::History};
use std::collections::{BTreeMap, BTreeSet};

fn at(raw: Option<&str>) -> i64 {
    raw.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map_or(0, |d| d.timestamp_millis())
}

pub(super) fn identifier(raw: Option<&str>) -> Option<&str> {
    raw.filter(|s| {
        !s.is_empty()
            && s.len() <= 180
            && s.chars().all(|c| c.is_alphanumeric() || ".:-_".contains(c))
    })
}

impl Project {
    pub(crate) fn from_saved(
        channel: &str,
        title: String,
        sessions: Vec<(
            u64,
            String,
            History,
            Option<std::sync::Arc<super::routes::Route>>,
        )>,
    ) -> Self {
        let mut p = Project {
            key: format!("saved:{channel}"),
            title,
            ..Default::default()
        };
        let mut posts = BTreeMap::<String, Post>::new();
        let mut topics = BTreeMap::<String, Topic>::new();
        let mut anchors = BTreeMap::<String, Post>::new();
        let mut remaining = 32 * 1024 * 1024usize;
        for (id, label, history, route) in sessions {
            let mut source = Source {
                key: format!("saved/{id}"),
                ..Default::default()
            };
            let mut roots = BTreeSet::new();
            let mut events = Vec::new();
            let mut verified = false;
            let mut conflict = false;
            for msg in history.iter().filter(|m| m.is_user()) {
                let raw = msg.content.trim();
                if raw.len() > 1024 * 1024
                    || !(raw.starts_with("<wake") || raw.starts_with("<relay "))
                {
                    continue;
                }
                let Ok(doc) = roxmltree::Document::parse(raw) else {
                    continue;
                };
                let root = doc.root_element();
                let wake = root.has_tag_name("wake");
                if wake {
                    let Some(project) = root.children().find(|n| {
                        n.has_tag_name("project") && n.attribute("type") == Some("project")
                    }) else {
                        continue;
                    };
                    if project.attribute("id") != Some(channel) {
                        conflict = true;
                        break;
                    }
                    verified = true;
                    for node in project.children().filter(|n| n.has_tag_name("thread")) {
                        if let Some(t) = identifier(node.attribute("ts")) {
                            roots.insert(t.to_owned());
                        }
                    }
                } else if root.has_tag_name("relay")
                    && root.attribute("from") == Some("coordinator")
                {
                    if root.attribute("reason") == Some("spawn") && source.task.is_empty() {
                        if let Some(note) = root
                            .children()
                            .find(|n| n.has_tag_name("note"))
                            .and_then(|n| n.text())
                        {
                            source.task = note.trim().chars().take(1800).collect();
                        }
                    }
                } else {
                    continue;
                }
                if source.at == 0 {
                    source.at = at(root.attribute("current-time"));
                }
                for node in root.descendants() {
                    let (role, stamp) = if wake
                        && node.has_tag_name("message")
                        && node.attribute("from") == Some("human")
                        && node.attribute("trigger") == Some("true")
                    {
                        ("You", at(node.attribute("sent-at")))
                    } else if !wake
                        && node.has_tag_name("cited")
                        && node.attribute("where") == Some("timeline")
                    {
                        let role = match node.attribute("author") {
                            Some("user") => "You",
                            Some("coordinator") => "Claude",
                            _ => continue,
                        };
                        (role, at(node.attribute("at")))
                    } else {
                        continue;
                    };
                    let Some(mid) = identifier(node.attribute("id")) else {
                        continue;
                    };
                    let text = node.text().unwrap_or("").trim();
                    if stamp <= 0 || text.is_empty() || text.len() > 100_000 {
                        continue;
                    }
                    if wake {
                        if source.at == 0 {
                            source.at = stamp;
                        }
                        if !source.triggers.iter().any(|k| k == mid) {
                            source.triggers.push(mid.to_owned());
                        }
                    }
                    if remaining < text.len() + 256 {
                        source.unavailable = true;
                        break;
                    }
                    remaining -= text.len() + 256;
                    events.push(Post {
                        id: mid.into(),
                        role: role.into(),
                        at: stamp,
                        text: text.into(),
                        source: source.key.clone(),
                        ..Default::default()
                    });
                }
                if source.unavailable {
                    break;
                }
            }
            if !verified || conflict {
                p.missing += 1;
                continue;
            }
            p.missing += usize::from(source.unavailable);
            for m in events {
                if let Some(prev) = posts.get(&m.id) {
                    p.repeats += 1;
                    if prev.role != m.role || prev.text != m.text {
                        p.conflicts += 1;
                    }
                } else {
                    posts.insert(m.id.clone(), m);
                }
            }
            // Trigger IDs identify the message, not a unique thread. Only an
            // explicit thread root permits combining independent saved copies.
            let route = route.filter(|r| {
                r.channel == channel
                    && (roots.is_empty() || (roots.len() == 1 && roots.contains(&r.topic)))
            });
            let key = if let Some(r) = &route {
                source.at = r.at;
                source.via_parent = r.via_parent;
                source.triggers.clear();
                for (mid, at, trigger) in r.links() {
                    let anchor = anchors.entry(mid.to_owned()).or_insert_with(|| Post {
                        id: mid.into(),
                        at,
                        anchor_only: true,
                        ..Default::default()
                    });
                    if trigger {
                        source.triggers.push(mid.to_owned());
                    } else if !anchor.calls.contains(&r.topic) {
                        anchor.calls.push(r.topic.clone());
                    }
                }
                r.topic.clone()
            } else if roots.len() == 1 {
                roots.pop_first().unwrap()
            } else {
                source.key.clone()
            };
            let topic = topics.entry(key.clone()).or_insert_with(|| Topic {
                id: key,
                title: if !label.is_empty() {
                    label
                } else if let Some(r) = route.as_ref().filter(|r| !r.title.is_empty()) {
                    r.title.clone()
                } else {
                    prompt_title(&source.task)
                        .or_else(|| {
                            source
                                .triggers
                                .iter()
                                .find_map(|mid| prompt_title(&posts.get(mid)?.text))
                        })
                        .unwrap_or_else(|| format!("Assignment #{id}"))
                },
                ..Default::default()
            });
            topic.updated = topic
                .updated
                .max(route.as_ref().map_or(source.at, |r| r.updated));
            topic.sources.push(source);
        }
        // A receipt can identify a call whose text was not in the imports.
        // Retain the position without inventing a speaker or a message.
        for (id, anchor) in anchors {
            if let Some(m) = posts.get_mut(&id) {
                m.calls = anchor.calls;
                m.at = anchor.at;
            } else {
                posts.insert(id, anchor);
            }
        }
        p.main = posts.into_values().collect();
        p.main.sort_by_key(|m| m.at);
        p.topics = topics.into_values().collect();
        for topic in &mut p.topics {
            topic.sources.sort_by_key(|s| s.at);
        }
        p.topics.sort_by_key(|t| std::cmp::Reverse(t.updated));
        p
    }
}
