use crate::state::State;
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};

/// Session identities survive project and chat renames. Rebuild from the current
/// library so forgetting a project or removing a chat never leaves stale badges.
pub(crate) struct Membership<'a>(HashMap<&'a str, Option<&'a Path>>);
#[derive(Default)]
pub(crate) struct Status<'a> {
    pub destinations: BTreeSet<&'a Path>,
    pub new: usize,
    pub imported: usize,
    pub loose: usize,
}
impl<'a> Membership<'a> {
    pub fn new(state: &'a State) -> Self {
        let mut index = HashMap::new();
        for t in std::iter::once(&state.thread).chain(state.chats.values().map(|c| &c.thread)) {
            if let Some(origin) = t.imported_from.as_deref() {
                let path = t.project.as_deref();
                if path.is_some() {
                    index.insert(origin, path);
                } else {
                    index.entry(origin).or_insert(None);
                }
            }
        }
        Self(index)
    }
    pub fn known(&self, origin: &str) -> bool {
        self.0.contains_key(origin)
    }
    #[cfg(not(target_os = "android"))]
    pub fn assigned(&self, origin: &str) -> bool {
        self.0.get(origin).is_some_and(Option::is_some)
    }
    pub fn status<'b>(&self, origins: impl Iterator<Item = &'b str>) -> Status<'a> {
        let mut s = Status::default();
        for origin in origins {
            match self.0.get(origin) {
                None => s.new += 1,
                Some(path) => {
                    s.imported += 1;
                    if let Some(p) = path {
                        s.destinations.insert(*p);
                    } else {
                        s.loose += 1;
                    }
                }
            }
        }
        s
    }
}
impl Status<'_> {
    pub fn label(&self) -> String {
        if self.imported == 0 {
            format!("{} new", self.new)
        } else if self.new == 0 {
            format!("Already imported · {} chats", self.imported)
        } else {
            format!(
                "Partially imported · {} of {} · {} new",
                self.imported,
                self.imported + self.new,
                self.new
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_import_matches_origins_after_reload_not_display_names() {
        let mut state = State::default();
        state.thread.imported_from = Some("claude-code:1".into());
        state.thread.project = Some("renamed".into());
        let mut other = crate::state::Conversation::default();
        other.thread.imported_from = Some("claude-code:2".into());
        other.thread.project = state.thread.project.clone();
        state.chats.insert(8, other);
        let mut state: State =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        let origins = ["claude-code:1", "claude-code:2"];
        let index = Membership::new(&state);
        let full = index.status(origins.into_iter());
        assert_eq!(full.new, 0);
        assert_eq!(full.destinations, [Path::new("renamed")].into());
        assert!(!index.known("codex:1"));
        state.chats.remove(&8);
        assert_eq!(Membership::new(&state).status(origins.into_iter()).new, 1);
        state.thread.imported_from = None;
        assert_eq!(Membership::new(&state).status(origins.into_iter()).new, 2);
    }
}
