//! Portable, display-only Claude navigation for existing project imports.
//! Source keys, local paths, message text and the native file cache stay local.
use super::saved::identifier;
use crate::{
    libraries::Index,
    state::{History, State},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    id: String,
    at: i64,
    trigger: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Route {
    sid: String,
    pub(super) channel: String,
    pub(super) topic: String,
    pub(super) title: String,
    pub(super) at: i64,
    pub(super) updated: i64,
    pub(super) via_parent: bool,
    anchors: Vec<Anchor>,
}

pub(crate) type Routes = BTreeMap<String, Arc<Route>>;

impl Route {
    pub(crate) fn valid_for(&self, origin: &str) -> bool {
        origin.strip_prefix("claude-code:") == Some(&self.sid)
            && origin.len() <= 150
            && [&self.sid, &self.channel, &self.topic]
                .iter()
                .all(|s| identifier(Some(s)).is_some())
            && self.title.len() <= 600
            && !self.title.chars().any(char::is_control)
            && self.at >= 0
            && self.updated >= 0
            && self.anchors.len() <= 256
            && self
                .anchors
                .iter()
                .all(|a| identifier(Some(&a.id)).is_some() && a.at > 0)
    }

    fn matches_channel(&self, history: &History) -> bool {
        let Some(raw) = history
            .iter()
            .take(16)
            .find(|m| m.is_user() && !m.content.trim_start().starts_with("<relay "))
            .map(|m| m.content.trim())
            .filter(|s| s.starts_with("<wake") && s.len() <= 1024 * 1024)
        else {
            return false;
        };
        let Ok(doc) = roxmltree::Document::parse(raw) else {
            return false;
        };
        let root = doc.root_element();
        root.has_tag_name("wake")
            && root.children().any(|n| {
                n.has_tag_name("project")
                    && n.attribute("type") == Some("project")
                    && n.attribute("id") == Some(&self.channel)
            })
    }

    pub(super) fn links(&self) -> impl Iterator<Item = (&str, i64, bool)> {
        self.anchors
            .iter()
            .map(|a| (a.id.as_str(), a.at, a.trigger))
    }
}

pub(crate) fn capture(book: &Index, state: &State) -> Routes {
    let mut routes = Routes::new();
    let Some(p) = book.timeline.as_deref() else {
        return routes;
    };
    if p.channel.is_empty() || !p.valid(&book.entries) {
        return routes;
    }
    let saved = state
        .chats
        .keys()
        .copied()
        .chain([state.chat_id])
        .filter_map(|id| {
            let (t, _) = state.thread_data(id)?;
            if t.archived || t.project.is_none() || !state.historical_import(id) {
                return None;
            }
            t.imported_from.as_deref()?.strip_prefix("claude-code:")
        })
        .collect::<std::collections::BTreeSet<_>>();
    let mut links = BTreeMap::<usize, Vec<(&str, i64, Option<&str>)>>::new();
    for post in &p.main {
        if let Some(targets) = p.call_sites().get(&post.id) {
            for (&idx, key) in targets {
                // An assignment may exist in Claude but lack a saved copy.
                // Keep its confirmed topic link, with no invented session target.
                let owner = key
                    .as_deref()
                    .filter(|k| saved.contains(book.entries[*k].sid.as_str()));
                links
                    .entry(idx)
                    .or_default()
                    .push((&post.id, post.at, owner));
            }
        }
    }
    for (i, t) in p.topics.iter().enumerate().filter(|(_, t)| !t.unlinked) {
        for source in &t.sources {
            let sid = &book.entries[&source.key].sid;
            if !saved.contains(sid.as_str()) {
                continue;
            }
            // A receipt without a session targets the whole topic. Include it
            // with each member so a partial selection can still navigate it.
            let anchors = links
                .get(&i)
                .into_iter()
                .flatten()
                .filter(|(_, _, key)| key.is_none_or(|k| k == source.key))
                .take(257)
                .map(|&(id, at, key)| Anchor {
                    id: id.to_owned(),
                    at,
                    trigger: key.is_some(),
                })
                .collect();
            let route = Route {
                sid: sid.clone(),
                channel: p.channel.clone(),
                topic: t.id.clone(),
                title: t.title.chars().take(150).collect(),
                at: source.at,
                updated: t.updated,
                via_parent: source.via_parent,
                anchors,
            };
            if route.valid_for(&format!("claude-code:{sid}")) {
                routes.insert(sid.clone(), Arc::new(route));
            }
        }
    }
    routes
}

pub(crate) fn apply(state: &mut State, routes: &Routes) -> usize {
    if routes.is_empty() {
        return 0;
    }
    let ids = state
        .chats
        .keys()
        .copied()
        .chain([state.chat_id])
        .collect::<Vec<_>>();
    let mut changed = 0;
    for id in ids {
        let Some((thread, history)) = state.thread_data(id) else {
            continue;
        };
        let Some(sid) = thread
            .imported_from
            .as_deref()
            .and_then(|s| s.strip_prefix("claude-code:"))
        else {
            continue;
        };
        let Some(route) = routes.get(sid) else {
            continue;
        };
        let Some(path) = thread.project.as_ref() else {
            continue;
        };
        if thread.claude_route.as_ref() == Some(route)
            || thread.archived
            || state.item_shares.received.contains(&id)
            || state.item_shares.projects.contains(path)
            || !state.historical_import(id)
            || !route.matches_channel(history)
        {
            continue;
        }
        if let Ok(thread) = state.thread_mut(id) {
            thread.claude_route = Some(route.clone());
            changed += 1;
        }
    }
    changed
}
