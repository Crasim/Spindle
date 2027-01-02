//! Display-only local navigation. The per-file cache never enters saved chats,
//! sync manifests, branch creation, or the native command channel.
use super::Session;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod routes;
mod saved;

// Main message ID -> topic index -> optional originating session.
type CallSites = BTreeMap<String, BTreeMap<usize, Option<String>>>;

#[derive(Default, Deserialize)]
pub(crate) struct Project {
    pub key: String,
    #[serde(default)]
    pub channel: String,
    pub title: String,
    pub main: Vec<Post>,
    pub topics: Vec<Topic>,
    pub missing: usize,
    pub repeats: usize,
    pub conflicts: usize,
    #[serde(skip)]
    sites: std::sync::OnceLock<CallSites>,
    pub(super) cache: serde_json::Value,
}

#[derive(Default, Deserialize)]
pub(crate) struct Topic {
    pub id: String,
    #[serde(default)]
    pub updated: i64,
    pub title: String,
    pub sources: Vec<Source>,
    pub posts: Vec<Post>,
    pub unlinked: bool,
}

#[derive(Default, Deserialize)]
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

#[derive(Default, Deserialize)]
pub(crate) struct Post {
    pub id: String,
    #[serde(skip)]
    pub anchor_only: bool,
    pub at: i64,
    pub role: String,
    pub text: String,
    pub source: String,
    pub gap: bool,
    pub coordinator: Option<usize>,
    #[serde(default)]
    pub calls: Vec<String>,
}

impl Project {
    /// Join within this project only. Several assignments may share a trigger,
    /// and each one can be observed in several sessions. Never guess by time.
    pub fn call_sites(&self) -> &CallSites {
        self.sites.get_or_init(|| self.index_calls())
    }

    fn index_calls(&self) -> CallSites {
        let mut sites = CallSites::new();
        let topics: BTreeMap<_, _> = self
            .topics
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.as_str(), i))
            .collect();
        for post in &self.main {
            let links = sites.entry(post.id.clone()).or_insert_with(BTreeMap::new);
            for target in post
                .calls
                .iter()
                .map(String::as_str)
                .chain([post.id.as_str()])
            {
                if let Some(&i) = topics.get(target)
                    && !self.topics[i].unlinked
                {
                    links.insert(i, None);
                }
            }
        }
        for (i, topic) in self.topics.iter().enumerate() {
            for source in &topic.sources {
                for trigger in &source.triggers {
                    if let Some(links) = sites.get_mut(trigger.as_str()) {
                        links
                            .entry(i)
                            .or_default()
                            .get_or_insert_with(|| source.key.clone());
                    }
                }
            }
        }
        sites.retain(|_, links| !links.is_empty());
        sites
    }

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
