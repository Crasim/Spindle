//! Local choices for where this workspace submits sandboxed work.
use crate::{state::State, tools::Call};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Default,
    Build,
    Python,
    Tool,
    Apk,
}

impl Kind {
    pub const OPERATIONS: [Self; 4] = [Self::Build, Self::Python, Self::Tool, Self::Apk];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default device",
            Self::Build => "Native builds and smoke tests",
            Self::Python => "Python scripts",
            Self::Tool => "Installed tools",
            Self::Apk => "Android APK builds",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Build => "build",
            Self::Python => "python",
            Self::Tool => "tool",
            Self::Apk => "apk",
        }
    }

    pub fn supports(self, os: &str) -> bool {
        match self {
            Self::Default => matches!(os, "windows" | "linux" | "android"),
            Self::Apk => os == "android",
            _ => matches!(os, "windows" | "linux"),
        }
    }

    pub fn for_call(call: &Call) -> Option<Self> {
        match call {
            Call::BuildBinary { .. } | Call::TestBinary { .. } => Some(Self::Build),
            Call::Python { .. } | Call::Test { .. } => Some(Self::Python),
            Call::RunTool { .. } => Some(Self::Tool),
            Call::BuildApk { .. } => Some(Self::Apk),
            Call::RemoteJob { operation, .. } => match operation.as_str() {
                "build" => Some(Self::Build),
                "run" => Some(Self::Python),
                "tool" => Some(Self::Tool),
                "apk" => Some(Self::Apk),
                _ => None,
            },
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Local,
    Device(String),
}

pub const LOCAL_DEVICE: &str = if cfg!(target_os = "android") {
    "This device"
} else {
    "This computer"
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Chat(u64),
    Project(PathBuf),
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum Selection {
    ChatDevice {
        chat: u64,
        device: Target,
    },
    ProjectDevice {
        project: PathBuf,
        device: Option<Target>,
    },
    FollowLast {
        follow: u64,
    },
    Route(Scope, Kind, Option<Target>),
}

impl Selection {
    pub fn apply(self, state: &mut State) -> Result<()> {
        match self {
            Self::Route(scope, kind, target) => set(state, scope, kind, target),
            Self::FollowLast { follow } => {
                state.placement.hosts.remove(&follow);
                state.placement.local.remove(&follow);
                Ok(())
            }
            Self::ProjectDevice { project, device } => {
                if let Some(target) = device {
                    if let Target::Device(id) = &target {
                        let sync = state.space.as_ref().context("Pair a device first")?;
                        ensure!(
                            id != &sync.identity.device.id
                                && sync.project_conversations(Some(&project))
                                && !sync.source_paused(id),
                            "Enable project conversation sync first"
                        );
                    }
                    state.placement.defaults.insert(project, target);
                } else {
                    state.placement.defaults.remove(&project);
                }
                Ok(())
            }
            Self::ChatDevice { chat, device } => {
                ensure!(
                    state.thread_data(chat).is_some(),
                    "Conversation no longer exists"
                );
                match device {
                    Target::Local => {
                        state.placement.hosts.remove(&chat);
                        state.placement.local.insert(chat);
                    }
                    Target::Device(id) => {
                        let sync = state
                            .space
                            .as_ref()
                            .context("Pair a device in Settings › Sync first")?;
                        ensure!(
                            id != sync.identity.device.id
                                && super::thread_live::permitted(state, &id, chat),
                            "Enable conversation sharing with this device in Settings › Sync"
                        );
                        state.placement.local.remove(&chat);
                        state.placement.hosts.insert(chat, id);
                        super::live::want(state, super::adapter::Want::Now);
                    }
                }
                Ok(())
            }
        }
    }
}

type Routes = BTreeMap<Kind, Target>;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Placement {
    #[serde(default)]
    local: std::collections::BTreeSet<u64>,
    #[serde(default)]
    defaults: BTreeMap<PathBuf, Target>,
    #[serde(default)]
    recent: BTreeMap<u64, (i64, String)>,
    #[serde(default)]
    project_recent: BTreeMap<PathBuf, (i64, String)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    hosts: BTreeMap<u64, String>,
    #[serde(default)]
    chats: BTreeMap<u64, Routes>,
    #[serde(default)]
    projects: BTreeMap<PathBuf, Routes>,
}

impl State {
    /// A Dynamic project's composer continues the main chat, including its
    /// explicit local override even when the project normally runs elsewhere.
    pub(crate) fn project_prompt_host(&self, path: &std::path::Path) -> Option<&str> {
        match self.project_lead(path) {
            Some(chat) => self.chat_host(chat),
            None => self.project_host(path),
        }
    }

    pub fn project_host(&self, path: &std::path::Path) -> Option<&str> {
        let p = &self.placement;
        match p.defaults.get(path) {
            Some(Target::Local) => None,
            Some(Target::Device(id)) => Some(id),
            None => p
                .project_recent
                .get(path)
                .and_then(|(_, id)| self.other_host(id)),
        }
    }

    fn other_host<'a>(&self, id: &'a str) -> Option<&'a str> {
        let sync = self.space.as_ref()?;
        (sync.identity.device.id != id && !id.is_empty()).then_some(id)
    }

    pub fn chat_host(&self, id: u64) -> Option<&str> {
        let p = &self.placement;
        if p.local.contains(&id) {
            return None;
        }
        if let Some(host) = p.host(id) {
            return Some(host);
        }
        let project = self.thread_data(id)?.0.project.as_deref();
        if let Some(path) = project
            && p.defaults.contains_key(path)
        {
            return self.project_host(path);
        }
        if let Some((_, host)) = p.recent.get(&id) {
            return self.other_host(host);
        }
        project.and_then(|path| self.project_host(path))
    }
}

impl Placement {
    pub(crate) fn remember(
        &mut self,
        id: u64,
        path: Option<&std::path::Path>,
        when: i64,
        host: &str,
    ) {
        if host.is_empty() || when <= 0 {
            return;
        }
        if self.recent.get(&id).is_none_or(|(at, _)| *at <= when) {
            self.recent.insert(id, (when, host.into()));
        }
        if let Some(path) = path
            && self
                .project_recent
                .get(path)
                .is_none_or(|(at, _)| *at <= when)
        {
            self.project_recent
                .insert(path.to_owned(), (when, host.into()));
        }
    }
    pub fn pinned(&self, chat: u64) -> bool {
        self.local.contains(&chat) || self.hosts.contains_key(&chat)
    }
    pub fn project_default(&self, project: &std::path::Path) -> Option<&Target> {
        self.defaults.get(project)
    }
    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
            && self.chats.is_empty()
            && self.projects.is_empty()
            && self.local.is_empty()
            && self.recent.is_empty()
            && self.project_recent.is_empty()
            && self.defaults.is_empty()
    }

    pub fn host(&self, chat: u64) -> Option<&str> {
        self.hosts.get(&chat).map(String::as_str)
    }

    pub fn configured(&self, scope: &Scope, kind: Kind) -> Option<&Target> {
        match scope {
            Scope::Chat(id) => self.chats.get(id),
            Scope::Project(path) => self.projects.get(path),
        }?
        .get(&kind)
    }

    pub fn effective(&self, state: &State, scope: &Scope, kind: Kind) -> Option<&Target> {
        self.configured(scope, kind)
            .or_else(|| self.configured(scope, Kind::Default))
            .or_else(|| {
                let Scope::Chat(id) = scope else { return None };
                let project = state.thread_data(*id)?.0.project.as_ref()?;
                let routes = self.projects.get(project)?;
                routes.get(&kind).or_else(|| routes.get(&Kind::Default))
            })
    }

    pub fn forget_chat(&mut self, id: u64) {
        self.local.remove(&id);
        self.recent.remove(&id);
        self.hosts.remove(&id);
        self.chats.remove(&id);
    }
}

pub fn set(state: &mut State, mut scope: Scope, kind: Kind, target: Option<Target>) -> Result<()> {
    match &mut scope {
        Scope::Chat(id) => ensure!(
            state.thread_data(*id).is_some(),
            "Conversation no longer exists"
        ),
        Scope::Project(path) => {
            *path = crate::projects::existing(path)?
                .context("Project no longer exists")?
                .path;
        }
    }
    if let Some(Target::Device(id)) = &target {
        let sync = state
            .space
            .as_ref()
            .context("Pair the target in Settings › Sync first")?;
        let os = sync
            .remote
            .platforms
            .get(id)
            .filter(|_| id != &sync.identity.device.id)
            .context("The paired device has not reported its platform yet")?;
        ensure!(
            kind.supports(os),
            "This device's platform does not support {}",
            kind.label().to_lowercase()
        );
    }
    match scope {
        Scope::Chat(id) => change(&mut state.placement.chats, id, kind, target),
        Scope::Project(path) => change(&mut state.placement.projects, path, kind, target),
    }
    Ok(())
}

fn change<K: Ord>(by_scope: &mut BTreeMap<K, Routes>, key: K, kind: Kind, target: Option<Target>) {
    if let Some(target) = target {
        by_scope.entry(key).or_default().insert(kind, target);
    } else if let Some(routes) = by_scope.get_mut(&key) {
        routes.remove(&kind);
        if routes.is_empty() {
            by_scope.remove(&key);
        }
    }
}

pub fn target_label(state: &State, target: Option<&Target>) -> String {
    match target {
        Some(Target::Device(id)) => state.space.as_ref().map_or_else(
            || {
                format!(
                    "Unavailable device · {}",
                    id.chars().take(8).collect::<String>()
                )
            },
            |sync| sync.remote.host_label(id),
        ),
        _ => LOCAL_DEVICE.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_on_picks_last_success_until_overridden() -> Result<()> {
        let mut state = State::default();
        let ident = crate::sync::space::Space::create("a", None)?.id;
        let here = ident.device.id.clone();
        state.space = Some(crate::sync::adapter::SyncState::new(ident));
        let path = PathBuf::from("project");
        state.thread.project = Some(path.clone());
        let chat = state.chat_id;
        state.placement.remember(9, Some(&path), 5, "remote");
        assert_eq!(state.chat_host(chat), Some("remote"));
        state.placement.remember(chat, Some(&path), 6, &here);
        state.placement.remember(chat, Some(&path), 4, "stale");
        state.placement.remember(9, Some(&path), 7, "elsewhere");
        assert_eq!(state.chat_host(chat), None);
        assert_eq!(state.project_host(&path), Some("elsewhere"));
        state
            .placement
            .defaults
            .insert(path, Target::Device("chosen".into()));
        assert_eq!(state.chat_host(chat), Some("chosen"));
        state.placement.local.insert(chat);
        assert_eq!(state.chat_host(chat), None);
        let path = state.thread.project.clone().unwrap();
        assert_eq!(state.project_prompt_host(&path), Some("chosen"));
        state.thread.project_lead = true;
        state.thread.started = true;
        assert_eq!(state.project_prompt_host(&path), None);
        state.switch_chat(None)?;
        assert_eq!(state.project_prompt_host(&path), None);
        Ok(())
    }

    #[test]
    fn conversation_override_beats_project_routes_and_can_be_removed() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = crate::projects::create(temp.path(), "Project")?;
        let space = crate::sync::space::Space::create("Source", None)?;
        let mut sync = crate::sync::adapter::SyncState::new(space.id);
        sync.remote
            .platforms
            .insert("desktop".into(), "windows".into());
        sync.remote
            .platforms
            .insert("phone".into(), "android".into());
        let mut state = State {
            space: Some(sync),
            ..Default::default()
        };
        state.thread.project = Some(project.path.clone());
        let project_scope = Scope::Project(project.path);
        let chat = Scope::Chat(state.chat_id);
        let desktop = Target::Device("desktop".into());
        let phone = Target::Device("phone".into());
        set(
            &mut state,
            project_scope.clone(),
            Kind::Default,
            Some(desktop.clone()),
        )?;
        set(
            &mut state,
            project_scope.clone(),
            Kind::Apk,
            Some(phone.clone()),
        )?;
        assert!(set(&mut state, project_scope, Kind::Build, Some(phone.clone())).is_err());
        assert_eq!(
            state.placement.effective(&state, &chat, Kind::Python),
            Some(&desktop)
        );
        assert_eq!(
            state.placement.effective(&state, &chat, Kind::Apk),
            Some(&phone)
        );
        set(&mut state, chat.clone(), Kind::Default, Some(Target::Local))?;
        assert_eq!(
            state.placement.effective(&state, &chat, Kind::Apk),
            Some(&Target::Local)
        );
        set(&mut state, chat.clone(), Kind::Apk, Some(phone.clone()))?;
        let saved = serde_json::from_str::<State>(&serde_json::to_string(&state)?)?;
        assert_eq!(
            saved.placement.effective(&saved, &chat, Kind::Apk),
            Some(&phone)
        );
        set(&mut state, chat.clone(), Kind::Default, None)?;
        assert_eq!(
            state.placement.effective(&state, &chat, Kind::Python),
            Some(&desktop)
        );
        // The conversation host and optional per-operation routes are independent.
        let pick = |device| Selection::ChatDevice {
            chat: saved.chat_id,
            device,
        };
        pick(desktop.clone()).apply(&mut state)?;
        assert_eq!(state.placement.host(saved.chat_id), Some("desktop"));
        assert_eq!(
            state.placement.effective(&state, &chat, Kind::Apk),
            Some(&phone)
        );
        pick(Target::Local).apply(&mut state)?;
        assert!(state.placement.host(saved.chat_id).is_none());
        set(&mut state, chat.clone(), Kind::Default, None)?;
        assert_eq!(
            state.placement.effective(&state, &chat, Kind::Apk),
            Some(&phone)
        );
        Ok(())
    }
}
