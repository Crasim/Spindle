//! Trust levels: what each model may do on this device, from chatting only to driving the
//! whole computer.
//!
//! A level sets every capability to Not allowed, Ask first, Ask once per chat, or Allowed.
//! Each model has a level (new models start Untrusted); a project can cap or raise the level of
//! every model working in it, and a chat can trust its model more for that chat only.
//! Untrusted models still see their tools, so what they try is blocked, recorded and shown:
//! a way to test a model before relying on it.
//!
//! A few things always ask at any level, and no model can change trust levels.

use crate::policy::{Risk, Trust};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permit {
    Deny,
    /// Ask first; standing approvals the model's level permits still apply.
    Ask,
    /// Ask once, then allowed for the rest of the chat.
    Chat,
    Allow,
}

impl Permit {
    pub const ALL: [Permit; 4] = [Permit::Deny, Permit::Ask, Permit::Chat, Permit::Allow];

    pub fn label(self) -> &'static str {
        match self {
            Permit::Deny => "Not allowed",
            Permit::Ask => "Ask first",
            Permit::Chat => "Ask once per chat",
            Permit::Allow => "Allowed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Read the project's files, and look up tools.
    ReadProject,
    /// Work in the chat's sandbox copy and run code in the sandbox.
    Sandbox,
    /// Change the project's own files.
    ChangeProject,
    /// Reach servers and the web.
    Network,
    /// Use the connected browser tab.
    Browser,
    ReadOutside,
    ChangeOutside,
    /// Read from connected accounts and notes.
    Accounts,
    /// Install software for Spindle.
    Install,
    /// Load, build or run executable tools.
    Native,
    /// Run PowerShell, Command Prompt or bash commands on this device.
    Shell,
    /// Click and type in apps on this device.
    Desktop,
    /// Send a bounded assignment to another connected model.
    CallModel,
    /// Names and directory structure only. Never file contents.
    DiscoverProject,
    /// Ask the local reader to show a file, without sending it to the model.
    PresentProject,
    /// Read sibling conversations independently of project file access.
    ProjectChats,
}

impl Capability {
    pub const ALL: [Capability; 16] = [
        Capability::ReadProject,
        Capability::Sandbox,
        Capability::ChangeProject,
        Capability::Network,
        Capability::Browser,
        Capability::ReadOutside,
        Capability::ChangeOutside,
        Capability::Accounts,
        Capability::Install,
        Capability::Native,
        Capability::Shell,
        Capability::Desktop,
        Capability::CallModel,
        Capability::DiscoverProject,
        Capability::PresentProject,
        Capability::ProjectChats,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Capability::ReadProject => "Read project files",
            Capability::ProjectChats => "Read other chats in this project",
            Capability::DiscoverProject => "Find project files by name",
            Capability::PresentProject => "Show files in the local viewer",
            Capability::Sandbox => "Work and run code in the sandbox",
            Capability::ChangeProject => "Change project files",
            Capability::Network => "Reach servers and the web",
            Capability::Browser => "Use the connected browser tab",
            Capability::ReadOutside => "Read files outside the project",
            Capability::ChangeOutside => "Change files outside the project",
            Capability::Accounts => "Read connected accounts and notes",
            Capability::Install => "Install software",
            Capability::Native => "Build or run executable tools",
            Capability::Shell => "Shell commands (PowerShell, cmd, bash)",
            Capability::Desktop => "Control the mouse and keyboard",
            Capability::CallModel => "Call other models",
        }
    }

    /// Capabilities this device can't offer yet.
    pub fn unavailable(self) -> Option<&'static str> {
        (cfg!(target_os = "android") && matches!(self, Capability::Shell | Capability::Desktop))
            .then_some("Not available on Android yet")
    }

    /// What an action needs.
    pub fn of(risk: Risk, call: &crate::tools::Call) -> Capability {
        use crate::tools::Call;
        match call {
            Call::List { .. } | Call::Find3d { .. } if risk == Risk::Read => return Capability::DiscoverProject,
            Call::Search { query, .. } if risk == Risk::Read && query.starts_with("filename:") => return Capability::DiscoverProject,
            Call::Present3d { .. } | Call::PresentFile { .. } if risk == Risk::Read => return Capability::PresentProject,
            Call::ProjectChats(_) => return Capability::ProjectChats,
            Call::HostShell { .. } => return Capability::Shell,
            Call::DesktopControl(_) => return Capability::Desktop,
            Call::CallModel { .. } => return Capability::CallModel,
            _ => {}
        }
        match risk {
            Risk::Read => Capability::ReadProject,
            Risk::Sandboxed | Risk::Run | Risk::SandboxBuild => Capability::Sandbox,
            Risk::Write | Risk::Destructive => Capability::ChangeProject,
            Risk::Network => Capability::Network,
            Risk::Browser => Capability::Browser,
            Risk::ReadOutside => Capability::ReadOutside,
            Risk::WriteOutside => Capability::ChangeOutside,
            Risk::Connector => Capability::Accounts,
            Risk::Install => Capability::Install,
            Risk::Native => Capability::Native,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub id: String,
    pub name: String,
    /// The built-in level a custom one was made from: its place in the order, and how broad
    /// standing approvals may be.
    #[serde(default)]
    pub based_on: String,
    #[serde(default)]
    pub permits: BTreeMap<Capability, Permit>,
    /// Shell commands allowed without asking, as patterns such as `git status*`. They only
    /// apply to a single command with no chaining, pipes or redirection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shell_allow: Vec<String>,
    /// Shell commands never allowed, as patterns such as `*Remove-Item*-Recurse*`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shell_deny: Vec<String>,
}

pub const UNTRUSTED: &str = "untrusted";
pub const OBSERVER: &str = "observer";
const BUILTIN: [&str; 6] = [UNTRUSTED, OBSERVER, "low", "medium", "high", "full"];
const MEDIUM_RANK: usize = 3;
const HIGH_RANK: usize = 4;

fn built(id: &str, name: &str, permits: [Permit; 12]) -> Level {
    let metadata = if id == OBSERVER { Permit::Allow } else { permits[0] };
    Level {
        id: id.into(),
        name: name.into(),
        based_on: id.into(),
        permits: Capability::ALL.into_iter().zip(permits.into_iter().chain([match id {
            "medium" | "high" | "full" => Permit::Allow,
            _ => Permit::Deny,
        }, metadata, metadata, if matches!(id, "high" | "full") { Permit::Allow } else { Permit::Deny }])).collect(),
        shell_allow: vec![],
        shell_deny: vec![],
    }
}

/// The levels that come with Spindle, from least to most trusted.
pub fn builtins() -> Vec<Level> {
    use Permit::{Allow as A, Ask as K, Chat as C, Deny as D};
    // Order: read, sandbox, change, network, browser, read outside, change outside, accounts,
    // install, native, shell, desktop.
    let mut medium = built("medium", "Medium", [A, A, A, C, C, K, K, K, K, K, K, D]);
    medium.shell_allow = READ_ONLY_COMMANDS.iter().map(|s| (*s).to_owned()).collect();
    let mut high = built("high", "High", [A, A, A, A, A, A, C, C, K, K, C, K]);
    high.shell_allow.clone_from(&medium.shell_allow);
    vec![
        built(UNTRUSTED, "Untrusted", [D; 12]),
        built(OBSERVER, "Observer", [D; 12]),
        built("low", "Low", [A, A, K, K, K, K, D, K, K, K, D, D]),
        medium,
        high,
        built("full", "Full control", [A; 12]),
    ]
}

/// Commands that only look, allowed without asking from Medium up.
const READ_ONLY_COMMANDS: [&str; 14] = [
    "git status*", "git log*", "git diff*", "git branch", "git remote -v",
    "Get-ChildItem*", "Get-Content*", "Get-Location", "dir", "dir *", "ls", "ls *", "pwd", "whoami",
];

impl Level {
    pub fn can_delegate(&self) -> bool { self.rank() >= MEDIUM_RANK }

    pub fn can_read_chats(&self) -> bool { self.rank() >= HIGH_RANK }

    pub fn get(&self, capability: Capability) -> Permit {
        // Retrieval also happens while building the prompt. Require an
        // enabled High+ level. Older custom levels start with this off.
        if capability == Capability::ProjectChats {
            return if self.can_read_chats() && self.permits.get(&capability) == Some(&Permit::Allow) {
                Permit::Allow
            } else { Permit::Deny };
        }
        if self.id == OBSERVER && !matches!(capability, Capability::DiscoverProject | Capability::PresentProject) {
            return Permit::Deny;
        }
        if capability == Capability::CallModel {
            if !self.can_delegate() { return Permit::Deny; }
            return self.permits.get(&capability).copied().unwrap_or(Permit::Allow);
        }
        if capability.unavailable().is_some() {
            return Permit::Deny;
        }
        self.permits.get(&capability).or_else(|| {
            // Old, customized profiles controlled these operations via ReadProject.
            matches!(capability, Capability::DiscoverProject | Capability::PresentProject)
                .then(|| self.permits.get(&Capability::ReadProject)).flatten()
        }).copied().unwrap_or(Permit::Deny)
    }

    pub fn builtin(&self) -> bool {
        BUILTIN.contains(&self.id.as_str())
    }

    /// Where this level sits from Untrusted (0) to Full control (5).
    pub fn rank(&self) -> usize {
        BUILTIN.iter().position(|b| *b == self.based_on).unwrap_or(0)
    }

    /// How broad standing approvals may be, in the older three-step terms.
    pub fn trust(&self) -> Trust {
        match self.rank() {
            MEDIUM_RANK => Trust::Standard,
            n if n < MEDIUM_RANK => Trust::Restricted,
            _ => Trust::Trusted,
        }
    }

    /// What this level allows for an action, with its shell rules applied.
    pub fn permit(&self, capability: Capability, call: &crate::tools::Call) -> Permit {
        let base = self.get(capability);
        if let crate::tools::Call::HostShell { command, .. } = call
            && base != Permit::Deny
        {
            if self.shell_deny.iter().any(|p| matches(p, command)) {
                return Permit::Deny;
            }
            if simple(command) && self.shell_allow.iter().any(|p| matches(p, command)) {
                return Permit::Allow;
            }
        }
        base
    }

    pub fn describe(&self) -> String {
        let allowed: Vec<_> = Capability::ALL
            .into_iter()
            .filter(|c| self.get(*c) == Permit::Allow)
            .map(|c| c.label().to_lowercase())
            .collect();
        match self.rank() {
            0 if self.permits.values().all(|p| *p == Permit::Deny) => {
                "Chat only. Every tool the model tries is blocked and shown, so you can see what it attempts.".into()
            }
            _ if allowed.is_empty() => "Asks before every action.".into(),
            _ => format!("Without asking: {}.", allowed.join(", ")),
        }
    }
}

/// A single command: no chaining, pipes, redirection or substitution, so a pattern for a
/// harmless command can't carry a harmful one with it.
fn simple(command: &str) -> bool {
    let command = command.trim();
    !command.is_empty() && !command.contains(['\n', '\r', ';', '&', '|', '>', '<', '`', '$']) && !command.contains("%(")
}

/// A pattern with `*` wildcards, case-insensitive, against the whole command.
fn matches(pattern: &str, command: &str) -> bool {
    let (pattern, text) = (pattern.trim().to_lowercase(), command.trim().to_lowercase());
    if pattern.is_empty() {
        return false;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = text.as_str();
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(after) = rest.strip_prefix(part) else { return false };
            rest = after;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(at) = rest.find(part) else { return false };
            rest = &rest[at + part.len()..];
        }
    }
    rest.is_empty()
}

/// Every level: the built-in ones, then the user's own.
/// A built-in level the user edited is kept in `custom` under the same id, and replaces the
/// default; its name and place in the order stay fixed.
pub fn all(custom: &[Level]) -> Vec<Level> {
    let mut levels: Vec<Level> = builtins()
        .into_iter()
        .map(|default| match custom.iter().find(|l| l.id == default.id) {
            Some(edited) => Level { name: default.name.clone(), based_on: default.id.clone(), ..edited.clone() },
            None => default,
        })
        .collect();
    levels.extend(custom.iter().filter(|l| !l.builtin()).cloned());
    levels
}

/// Whether a built-in level was changed from its default.
pub fn edited(custom: &[Level], id: &str) -> bool {
    BUILTIN.contains(&id) && custom.iter().any(|l| l.id == id)
}

pub fn find(custom: &[Level], id: &str) -> Level {
    all(custom).into_iter().find(|l| l.id == id).unwrap_or_else(|| builtins().remove(0))
}

/// A chat's extra trust in its model, for that chat only.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bump {
    pub model: String,
    pub level: String,
    /// The chat switched models: ask whether the bump carries over.
    #[serde(default)]
    pub question: Option<String>,
}

/// A project's rule for the models working in it. Kept in this device's preferences, not in
/// the project folder, so a model that can change project files can't change its own trust.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectRule {
    /// No model goes above this level in the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_most: Option<String>,
    /// Every model gets at least this level in the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_least: Option<String>,
}

/// Actions that ask at every level: messages and account changes go out under the user's
/// name.
pub fn always_asks(call: &crate::tools::Call) -> bool {
    matches!(call, crate::tools::Call::AccountAction(_) | crate::tools::Call::GitHubProject(_) |
        crate::tools::Call::DesktopControl(crate::computer_use::Action::Click{..}|crate::computer_use::Action::Type{..}|crate::computer_use::Action::Background{..}|crate::computer_use::Action::Snapshot{..}))
}

/// The decision for an action: what the level allows, applied to the broker's answer
/// (`base`, which already refuses protected locations and finds standing approvals).
/// Returns the decision and whether the level approved it without asking.
pub fn apply(
    level: &Level,
    why: &str,
    capability: Capability,
    call: &crate::tools::Call,
    risk: Risk,
    base: crate::policy::Decision,
    protected: bool,
    allowed_in_chat: bool,
) -> (crate::policy::Decision, bool) {
    use crate::policy::Decision;
    if protected && let Decision::Deny(_) = base {
        return (base, false);
    }
    match level.permit(capability, call) {
        Permit::Deny => {
            let reason = match capability.unavailable() {
                Some(note) => format!("{}: {note}", capability.label()),
                None if level.rank() == 0 && level.builtin() => format!(
                    "{} is blocked: this model is {} ({why}). The attempt was recorded for review.",
                    capability.label(), level.name
                ),
                None => format!("{} isn't allowed at the {} trust level ({why})", capability.label(), level.name),
            };
            (Decision::Deny(reason), false)
        }
        Permit::Allow if always_asks(call) || (risk == Risk::Destructive && level.rank() < HIGH_RANK) => {
            match base {
                Decision::Allow(Some(g)) => (Decision::Allow(Some(g)), false),
                _ => (Decision::Ask, false),
            }
        }
        Permit::Allow => match base {
            Decision::Allow(grant) => (Decision::Allow(grant), grant.is_none()),
            _ => (Decision::Allow(None), true),
        },
        Permit::Chat if allowed_in_chat && !always_asks(call) => (Decision::Allow(None), true),
        Permit::Chat => match base {
            Decision::Allow(Some(g)) => (Decision::Allow(Some(g)), false),
            _ => (Decision::Ask, false),
        },
        Permit::Ask => match base {
            Decision::Allow(Some(g)) => (Decision::Allow(Some(g)), false),
            _ => (Decision::Ask, false),
        },
    }
}

/// Whether the user already allowed this capability for this model in the chat.
pub fn allowed_in_chat(state: &crate::state::State, chat: u64, model: &str, capability: Capability) -> bool {
    state.thread_data(chat).is_some_and(|(t, _)| t.chat_permits.iter().any(|(m, c)| m == model && *c == capability))
}

#[cfg(test)]
thread_local! {
    /// Older tests were written for models trusted by size; they keep that default.
    pub static LEGACY_DEFAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// The model's own level.
pub fn model_level(state: &crate::state::State, model: &str) -> String {
    if let Some(level) = state.tuning.get(model).and_then(|t| t.trust_level.clone()) {
        return level;
    }
    #[cfg(test)]
    if LEGACY_DEFAULT.get() {
        return migrated(crate::policy::trust(state, model), state.preferences.approvals.mode).into();
    }
    UNTRUSTED.into()
}

/// The level that applies: the model's own, raised for this chat if the user did, then within
/// the project's rule.
pub fn effective(state: &crate::state::State, model: &str, chat: u64, project: Option<&std::path::Path>) -> (Level, String) {
    let custom = &state.preferences.trust_levels;
    let mut level = find(custom, &model_level(state, model));
    let mut why = "this model's level".to_owned();
    if let Some((thread, _)) = state.thread_data(chat)
        && let Some(bump) = &thread.trust_bump
        && bump.model == model
        && bump.question.is_none()
    {
        level = find(custom, &bump.level);
        why = "trusted more for this chat".into();
    }
    if let Some(rule) = project.and_then(|p| state.preferences.project_trust.get(p)) {
        if let Some(min) = rule.at_least.as_deref().map(|id| find(custom, id))
            && level.rank() < min.rank()
            && !matches!(level.id.as_str(), UNTRUSTED | OBSERVER)
            && !matches!(model_level(state,model).as_str(), UNTRUSTED | OBSERVER)
        {
            level = min;
            why = "raised by this project".into();
        }
        // Project minimums cannot enroll unknown models or override chat isolation.
        if let Some(max) = rule.at_most.as_deref().map(|id| find(custom, id))
            && level.rank() > max.rank()
        {
            level = max;
            why = "capped by this project".into();
        }
    }
    (level, why)
}

/// A tool-enabled helper is constrained by both its own permissions and its caller's.
pub(crate) fn for_actor(state: &crate::state::State, model: &str, chat: u64, project: Option<&std::path::Path>, parent: Option<&str>) -> (Level, String) {
    let (worker, why) = effective(state, model, chat, project);
    let Some(parent) = parent else { return (worker, why) };
    let (caller, _) = effective(state, parent, chat, project);
    let mut level = if caller.rank() <= worker.rank() { caller.clone() } else { worker.clone() };
    for c in Capability::ALL {
        level.permits.insert(c, caller.get(c).min(worker.get(c)));
    }
    level.shell_allow.retain(|p| caller.shell_allow.contains(p) && worker.shell_allow.contains(p));
    level.shell_deny = caller.shell_deny;
    level.shell_deny.extend(worker.shell_deny);
    (level, format!("delegated by {parent}"))
}

pub(crate) fn parent_at(state: &crate::state::State, chat: u64, row: Option<usize>) -> Option<&str> {
    state.thread_data(chat)?.0.turns.get(&row?)?.parent_model.as_deref()
}

/// The lowest built-in level that would allow this without asking, for "trust more for this chat".
pub fn next_allowing(custom: &[Level], capability: Capability, call: &crate::tools::Call, current: &Level) -> Option<Level> {
    all(custom)
        .into_iter()
        .filter(|l| l.builtin() && l.rank() > current.rank())
        .find(|l| l.permit(capability, call) == Permit::Allow)
}

/// The level an existing model gets when trust levels arrive: its old trust, with the old
/// approval mode deciding how much runs without asking.
pub fn migrated(trust: Trust, mode: crate::policy::ApprovalMode) -> &'static str {
    use crate::policy::ApprovalMode::*;
    match (trust, mode) {
        (Trust::Restricted, _) => "low",
        (Trust::Standard, Ask | Custom) => "low",
        (Trust::Standard, Assist | Reckless) => "medium",
        (Trust::Trusted, Ask | Custom) => "medium",
        (Trust::Trusted, Assist | Reckless) => "high",
    }
}

/// Give models already in use a level matching how they worked before trust levels, once.
/// Models never used before start Untrusted.
pub fn migrate(state: &mut crate::state::State) {
    if state.preferences.trust_migrated {
        return;
    }
    let mut models: Vec<String> = state.tuning.keys().cloned().collect();
    models.push(state.model.clone());
    models.push(state.thread.model.clone());
    models.extend(state.chats.values().map(|c| c.thread.model.clone()));
    models.retain(|m| !m.is_empty());
    models.sort();
    models.dedup();
    let mode = state.preferences.approvals.mode;
    for model in models {
        let old = crate::policy::trust(state, &model);
        let tuning = state.tuning.entry(model).or_default();
        if tuning.trust_level.is_none() {
            tuning.trust_level = Some(migrated(old, mode).into());
        }
    }
    // Trust levels replace the device-wide approval mode.
    state.preferences.approvals = Default::default();
    state.preferences.trust_migrated = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Call;

    fn shell(command: &str) -> Call {
        Call::HostShell { shell: crate::host_shell::Shell::PowerShell, command: command.into() }
    }

    #[test]
    fn the_levels_climb_from_chat_only_to_full_control() {
        let levels = builtins();
        assert!(levels[0].permits.values().all(|p| *p == Permit::Deny));
        assert!(levels.last().unwrap().permits.values().all(|p| *p == Permit::Allow));
        for pair in levels.windows(2) {
            assert!(pair[0].rank() < pair[1].rank());
            for c in Capability::ALL {
                assert!(pair[0].permits[&c] <= pair[1].permits[&c], "{} drops from {} to {}", c.label(), pair[0].name, pair[1].name);
            }
        }
        assert_eq!(levels[2].get(Capability::Sandbox), Permit::Allow, "Low works freely in the sandbox");
        assert_eq!(levels[2].get(Capability::ChangeProject), Permit::Ask);
    }

    #[test]
    fn observer_discovery_and_presentation_are_independent_of_content() {
        let mut observer = find(&[], OBSERVER);
        for cap in Capability::ALL {
            assert_eq!(observer.get(cap), if matches!(cap,Capability::DiscoverProject | Capability::PresentProject) { Permit::Allow } else { Permit::Deny });
        }
        assert_eq!(observer.trust(), Trust::Restricted);
        assert_eq!(find(&[], "low").get(Capability::CallModel), Permit::Deny);
        assert_eq!(find(&[], "medium").trust(), Trust::Standard);
        let q = |s: &str| Call::Search { path: None, query: s.into() };
        assert_eq!(Capability::of(Risk::Read, &q("filename:box")), Capability::DiscoverProject);
        assert_eq!(Capability::of(Risk::Read, &q("box")), Capability::ReadProject);
        assert_eq!(Capability::of(Risk::ReadOutside, &q("filename:box")), Capability::ReadOutside);
        observer.permits.insert(Capability::Shell,Permit::Allow);
        assert_eq!(observer.get(Capability::Shell),Permit::Deny);
        let mut old = find(&[], "low");
        old.permits.remove(&Capability::DiscoverProject);
        old.permits.remove(&Capability::PresentProject);
        old.permits.insert(Capability::ReadProject, Permit::Chat);
        assert_eq!(old.get(Capability::DiscoverProject),Permit::Chat);
        assert_eq!(old.get(Capability::PresentProject),Permit::Chat);
        old.permits.insert(Capability::DiscoverProject, Permit::Allow);
        assert_eq!(old.get(Capability::ReadProject),Permit::Chat);
    }

    #[test]
    fn levels_turn_the_brokers_answer_into_a_decision() {
        use crate::policy::Decision;
        let cmd = shell("Get-Process");
        let (untrusted, low, high, full) = (find(&[], UNTRUSTED), find(&[], "low"), find(&[], "high"), find(&[], "full"));
        let read = Call::Setup {};
        assert!(matches!(apply(&untrusted, "x", Capability::ReadProject, &read, Risk::Read, Decision::Allow(None), false, false).0, Decision::Deny(r) if r.contains("recorded")));
        assert_eq!(apply(&low, "x", Capability::ReadProject, &read, Risk::Read, Decision::Allow(None), false, false), (Decision::Allow(None), true));
        assert!(matches!(apply(&low, "x", Capability::Shell, &cmd, Risk::Native, Decision::Ask, false, false).0, Decision::Deny(_)), "Low can't use the shell");
        assert_eq!(apply(&high, "x", Capability::Shell, &cmd, Risk::Native, Decision::Ask, false, false).0, Decision::Ask, "High asks once per chat");
        assert_eq!(apply(&high, "x", Capability::Shell, &cmd, Risk::Native, Decision::Allow(Some(7)), false, false).0, Decision::Allow(Some(7)));
        assert_eq!(apply(&high, "x", Capability::Shell, &cmd, Risk::Native, Decision::Ask, false, true), (Decision::Allow(None), true), "allowed once for the chat");
        if !cfg!(target_os = "android") {
            assert_eq!(apply(&full, "x", Capability::Shell, &cmd, Risk::Native, Decision::Ask, false, false), (Decision::Allow(None), true));
        }
        let protected = Decision::Deny("protected".into());
        assert_eq!(apply(&full, "x", Capability::ChangeProject, &read, Risk::Write, protected.clone(), true, false).0, protected);
        assert_eq!(apply(&find(&[], "medium"), "x", Capability::ChangeProject, &read, Risk::Destructive, Decision::Ask, false, false).0, Decision::Ask);
    }

    #[test]
    fn built_in_levels_can_be_edited_and_reset() {
        let mut medium = find(&[], "medium");
        medium.name = "Renamed".into();
        medium.permits.insert(Capability::Shell, Permit::Allow);
        let custom = vec![medium];
        let edited_medium = find(&custom, "medium");
        assert_eq!(edited_medium.name, "Medium", "built-in names stay");
        assert_eq!(edited_medium.get(Capability::Shell), if cfg!(target_os = "android") { Permit::Deny } else { Permit::Allow });
        assert_eq!(all(&custom).len(), BUILTIN.len());
        assert!(edited(&custom, "medium") && !edited(&custom, "high"));
        assert_eq!(find(&[], "medium").get(Capability::Shell), if cfg!(target_os = "android") { Permit::Deny } else { Permit::Ask });
    }

    #[test]
    fn shell_rules_only_pass_single_commands() {
        let medium = find(&[], "medium");
        assert_eq!(medium.permit(Capability::Shell, &shell("git status")), Permit::Allow);
        assert_eq!(medium.permit(Capability::Shell, &shell("Get-ChildItem C:\\Users")), Permit::Allow);
        assert_eq!(medium.permit(Capability::Shell, &shell("git status; Remove-Item -Recurse C:\\")), Permit::Ask);
        assert_eq!(medium.permit(Capability::Shell, &shell("ls | xargs rm")), Permit::Ask);
        assert_eq!(medium.permit(Capability::Shell, &shell("git push")), Permit::Ask);
        let mut custom = medium.clone();
        custom.shell_deny = vec!["*remove-item*-recurse*".into()];
        custom.permits.insert(Capability::Shell, Permit::Allow);
        assert_eq!(custom.permit(Capability::Shell, &shell("Remove-Item C:\\x -Recurse -Force")), Permit::Deny);
        assert!(matches("git log*", "GIT LOG --oneline"));
        assert!(!matches("git log*", "git status"));
        assert!(matches("*foo*bar", "x foo y bar"));
    }

    #[test]
    fn a_chat_and_a_project_change_the_level_that_applies() {
        LEGACY_DEFAULT.set(false);
        let mut state = crate::state::State::default();
        let model = "ollama/small:3b";
        assert_eq!(effective(&state, model, state.chat_id, None).0.id, UNTRUSTED, "new models start Untrusted");
        state.tuning.entry(model.into()).or_default().trust_level = Some("low".into());
        state.thread.trust_bump = Some(Bump { model: model.into(), level: "high".into(), question: None });
        assert_eq!(effective(&state, model, state.chat_id, None).0.id, "high");
        assert_eq!(effective(&state, "other/model", state.chat_id, None).0.id, UNTRUSTED, "the bump is for its model only");
        let project = std::path::PathBuf::from("/work/big-files");
        state.preferences.project_trust.insert(project.clone(), ProjectRule { at_most: Some("medium".into()), at_least: None });
        let (level, why) = effective(&state, model, state.chat_id, Some(&project));
        assert_eq!((level.id.as_str(), why.as_str()), ("medium", "capped by this project"));
        state.preferences.project_trust.insert(project.clone(), ProjectRule { at_most: None, at_least: Some("full".into()) });
        assert_eq!(effective(&state, "other/model", state.chat_id, Some(&project)).0.id, UNTRUSTED);
        state.tuning.entry("observer-model".into()).or_default().trust_level = Some(OBSERVER.into());
        assert_eq!(effective(&state,"observer-model",state.chat_id,Some(&project)).0.id, OBSERVER);
        assert_eq!(effective(&state, model, state.chat_id, Some(&project)).0.id, "full");
        for id in [OBSERVER, UNTRUSTED] {
            state.thread.trust_bump.as_mut().unwrap().level = id.into();
            assert_eq!(effective(&state,model,state.chat_id,Some(&project)).0.id,id);
        }
        state.thread.trust_bump.as_mut().unwrap().level = "high".into();
        state.preferences.project_trust.get_mut(&project).unwrap().at_most = Some("medium".into());
        assert_eq!(effective(&state, model, state.chat_id, Some(&project)).0.id, "medium");
        assert_eq!(next_allowing(&[], Capability::Shell, &shell("npm install"), &find(&[], "low")).unwrap().id, "full");
        assert_eq!(migrated(Trust::Standard, crate::policy::ApprovalMode::Ask), "low");
        let mut old = crate::state::State::default();
        old.preferences.trust_migrated = false;
        old.preferences.approvals.mode = crate::policy::ApprovalMode::Assist;
        old.model = "anthropic/claude-opus-4".into();
        migrate(&mut old);
        assert!(old.preferences.trust_migrated);
        assert!(model_level(&old, "anthropic/claude-opus-4") != UNTRUSTED, "a model in use keeps working");
        assert_eq!(model_level(&old, "ollama/never-used:1b"), UNTRUSTED);
    }
}
