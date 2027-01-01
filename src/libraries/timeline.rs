//! Display-only local navigation. The per-file cache never enters saved chats,
//! sync manifests, branch creation, or the native command channel.
use super::Session;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
pub(crate) struct Project {
    pub key: String,
    pub title: String,
    pub main: Vec<Post>,
    pub topics: Vec<Topic>,
    pub missing: usize,
    pub repeats: usize,
    pub conflicts: usize,
    pub(super) cache: serde_json::Value,
}

#[derive(Deserialize)]
pub(crate) struct Topic {
    pub id: String,
    pub title: String,
    pub sources: Vec<Source>,
    pub posts: Vec<Post>,
    pub unlinked: bool,
}

#[derive(Deserialize)]
pub(crate) struct Source {
    pub key: String,
    pub at: i64,
    pub task: String,
    pub agents: Vec<Agent>,
    pub triggers: Vec<String>,
    #[serde(default)]
    pub via_parent: bool,
    pub unavailable: bool,
    #[serde(default)]
    pub reports: Vec<Report>,
}

#[derive(Deserialize)]
pub(crate) struct Agent {
    pub task: String,
    pub answer: String,
}

#[derive(Deserialize)]
pub(crate) struct Report {
    pub at: i64,
    pub text: String,
}

#[derive(Deserialize)]
pub(crate) struct Post {
    pub id: String,
    pub at: i64,
    pub role: String,
    pub text: String,
    pub source: String,
    pub gap: bool,
    pub coordinator: Option<usize>,
}

impl Project {
    pub fn sessions(&self) -> usize {
        self.topics.iter().map(|x| x.sources.len()).sum()
    }

    pub(super) fn valid(&self, entries: &BTreeMap<String, Session>) -> bool {
        let mut files = BTreeSet::new();
        let mut messages = BTreeSet::new();
        let belongs = |key: &str| {
            entries.get(key).is_some_and(|s| {
                s.kind == "claude-code" && s.host.is_empty() && s.timeline == self.key
            })
        };
        self.key.starts_with("timeline:")
            && self
                .topics
                .iter()
                .flat_map(|t| &t.sources)
                .all(|s| belongs(&s.key) && files.insert(&s.key))
            && !files.is_empty()
            && self
                .main
                .iter()
                .chain(self.topics.iter().flat_map(|t| &t.posts))
                .all(|m| {
                    belongs(&m.source)
                        && messages.insert(&m.id)
                        && matches!(m.role.as_str(), "You" | "Claude")
                })
    }
}
