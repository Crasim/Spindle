use super::*;
use std::collections::BTreeSet;

fn identity_hash(id: &str) -> u32 {
    id.bytes().fold(2166136261_u32, |h, b| (h ^ b as u32).wrapping_mul(16777619))
}

fn name_for(id: &str) -> String {
    const FIRST: &[&str] = &["Amber", "Aspen", "Birch", "Cedar", "Cobalt", "Copper", "Coral", "Fern", "Indigo", "Jade", "Juniper", "Maple", "Moss", "Pine", "Silver", "Willow"];
    const LAST: &[&str] = &["Badger", "Crane", "Dipper", "Finch", "Fox", "Gecko", "Heron", "Jay", "Kestrel", "Lynx", "Marten", "Moth", "Otter", "Owl", "Robin", "Wren"];
    let seed = identity_hash(id) as usize;
    format!("{} {}", FIRST[seed % FIRST.len()], LAST[seed / FIRST.len() % LAST.len()])
}

fn available_name(base: &str, used: &BTreeSet<String>) -> String {
    if !used.contains(base) { return base.into(); }
    (2..).map(|n| format!("{base} {n}")).find(|candidate| !used.contains(candidate)).unwrap()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HelperBadge {
    pub shape: u8,
    pub color: u8,
}

impl HelperBadge {
    pub const SHAPES: usize = 24;
    pub const COLORS: usize = 12;

    pub fn numbered(n: usize) -> Self {
        Self { shape: (n % Self::SHAPES) as u8, color: ((n % Self::COLORS + n / Self::SHAPES % Self::COLORS) % Self::COLORS) as u8 }
    }

    pub fn from_id(id: &str) -> Self {
        Self::numbered(identity_hash(id) as usize)
    }

    pub fn valid(self) -> bool {
        (self.shape as usize) < Self::SHAPES && (self.color as usize) < Self::COLORS
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwarmMember {
    pub id: String,
    pub role: String,
    pub coordinator: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperStatus {
    Running,
    Stopped,
    Failed,
    NeedsLead,
    Completed,
}

impl HelperStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Completed => "Replied",
            Self::NeedsLead => "Needs lead",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
        }
    }
}

/// Public activity from a delegated call. No model reasoning or request headers are stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperRun {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub task: u64,
    #[serde(default)]
    pub history_row: usize,
    pub model: String,
    /// Snapshot of the effective ceiling for this invocation, independent of later settings changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<HelperTrust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<HelperBadge>,
    #[serde(default)]
    pub badge_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm: Option<SwarmMember>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tool_input: bool,
    pub assignment: String,
    pub started: i64,
    pub finished: Option<i64>,
    pub status: HelperStatus,
    pub result: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub work_log: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperTrust {
    pub caller: String,
    pub level: String,
}

impl HelperRun {
    pub fn status_label(&self) -> &'static str {
        if self.needs_lead() { "Needs lead" } else if self.verification.is_some() { "Accepted by lead" } else { self.status.label() }
    }

    pub fn blocked_reply(text: &str) -> bool {
        let text = text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '_' | '#' | '>' | '-' | '`'));
        let Some(marker)=text.get(.."NEEDS_LEAD".len()) else {return false};
        if !marker.eq_ignore_ascii_case("NEEDS_LEAD") {return false;}
        let rest=&text[marker.len()..];
        let rest=rest.trim_start_matches([' ', '\t', '*', '`']);
        rest.is_empty() || rest.starts_with([':', '-', '—', '–', '\r', '\n'])
    }

    pub fn needs_lead(&self) -> bool {
        self.status == HelperStatus::NeedsLead || (self.status == HelperStatus::Completed && Self::blocked_reply(&self.result))
    }

    pub fn order(&self) -> (usize, i64, u64, &str) { (self.history_row, self.started, self.task, &self.id) }
    pub fn conversation_id(&self) -> &str { self.conversation.as_deref().unwrap_or(&self.id) }

    /// Use the same name on every device, including for receipts from older clients.
    /// Assign numeric suffixes in creation order when separate helpers draw the same name.
    pub fn names(runs: &[Self]) -> BTreeMap<&str, String> {
        let mut firsts = BTreeMap::new();
        for run in runs {
            let first = firsts.entry(run.conversation_id()).or_insert(run);
            if (run.started, &run.id) < (first.started, &first.id) { *first = run; }
        }
        let mut ordered: Vec<_> = firsts.into_iter().collect();
        ordered.sort_unstable_by_key(|&(id, first)| (first.started, id));
        let mut used = BTreeSet::new();
        ordered.into_iter().map(|(id, first)| {
            let base = first.name.clone().unwrap_or_else(|| name_for(id));
            let name = available_name(&base, &used);
            used.insert(name.clone());
            (id, name)
        }).collect()
    }

    pub fn glyph(&self) -> HelperBadge {
        self.badge.filter(|b| b.valid()).unwrap_or_else(|| HelperBadge::from_id(&self.id))
    }

    pub fn merge(existing: &mut Vec<Self>, incoming: impl IntoIterator<Item = Self>) {
        let mut positions: BTreeMap<String, usize> = existing
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.clone(), i))
            .collect();
        for mut item in incoming {
            if let Some(&i) = positions.get(&item.id) {
                let current = &mut existing[i];
                let badge = (current.badge_revision, current.badge).max((item.badge_revision, item.badge));
                let rank = |r: &Self| (r.status != HelperStatus::Running, r.finished, r.status);
                if rank(&item) > rank(current) {
                    std::mem::swap(current, &mut item);
                }
                if current.cli_model.is_none() { current.cli_model = item.cli_model; }
                if current.reported_model.is_none() { current.reported_model = item.reported_model; }
                if current.work_log.is_empty() { current.work_log = item.work_log; }
                if current.name.is_none() { current.name = item.name; }
                if current.conversation.is_none() { current.conversation = item.conversation; }
                if item.verification > current.verification { current.verification = item.verification; }
                current.tool_input |= item.tool_input;
                (current.badge_revision, current.badge) = badge;
            } else {
                positions.insert(item.id.clone(), existing.len());
                existing.push(item);
            }
        }
        existing.sort_by(|a, b| (a.started, &a.id).cmp(&(b.started, &b.id)));
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn helper_names_survive_sync_and_distinguish_collisions_and_continuations() -> Result<()> {
        let mut state = State::default();
        let chat = state.chat_id;
        let id = state.start_helper(chat, 1, "same-model", "First task")?;
        let first = &mut state.thread.helper_runs[0];
        first.name = Some("Cedar Finch".into());
        first.started = 100;
        let mut second = first.clone();
        second.id = "other-device".into();
        second.started += 1;
        let mut next = first.clone();
        next.id = "continuation".into();
        next.conversation = Some(id.clone());
        next.started += 2;
        let mut runs = vec![second, next, first.clone()];
        let check = |runs: &[HelperRun]| {
            let names = HelperRun::names(runs);
            assert_eq!(names.len(), 2);
            assert_eq!(names[id.as_str()], "Cedar Finch");
            assert_eq!(names["other-device"], "Cedar Finch 2");
        };
        check(&runs);
        runs.reverse();
        check(&runs);
        let mut older = serde_json::to_value(&*first)?;
        older.as_object_mut().unwrap().remove("name");
        let mut legacy: HelperRun = serde_json::from_value(older)?;
        assert!(HelperRun::names(std::slice::from_ref(&legacy))[id.as_str()].contains(' '));
        legacy.status = HelperStatus::Completed;
        HelperRun::merge(&mut runs, [legacy]);
        check(&runs);
        Ok(())
    }
}

impl State {
    pub(crate) fn start_helper(
        &mut self,
        chat: u64,
        task: u64,
        model: &str,
        assignment: &str,
    ) -> Result<String> {
        let source = self.queue.iter().find(|q| q.id == task && q.origin.unwrap_or(self.chat_id) == chat);
        let member = source.and_then(|q| match &q.mode {
            Mode::Swarm(workers) => workers.iter().find(|w| w.answer.is_none()).map(|w| {
                let id = w.swarm_id.clone().unwrap_or_else(|| format!("legacy-{chat}-{task}"));
                (SwarmMember { id, role: w.role.clone(), coordinator: q.model.clone(), files: w.files.clone() }, w.badge)
            }),
            _ => None,
        });
        let caller = source.map(|q| if member.is_some() { &q.model } else { q.parent_model.as_ref().or(q.actual.as_ref()).unwrap_or(&q.model) })
            .unwrap_or(&self.model).clone();
        let (level, _) = crate::engine::model_calls::run_level(self, chat, &caller, model, None, source.and_then(|t| t.parent_model.as_deref()))?;
        let id = self.start_helper_from(chat, task, &caller, model, assignment, level)?;
        if let Some((swarm, badge)) = member
            && let Some(run) = self.thread_mut(chat)?.helper_runs.last_mut() {
            run.swarm = Some(swarm);
            run.badge = badge;
        }
        Ok(id)
    }

    pub(crate) fn start_helper_from(&mut self, chat: u64, task: u64, caller: &str, model: &str, assignment: &str, level: String) -> Result<String> {
        let id = crate::sync::core::hex(&crate::vault::random::<16>()?);
        // Returned drafts pass through the parent's broker before they can change the project.
        let trust = Some(HelperTrust { caller: caller.into(), level });
        let history_row = self
            .thread_data(chat)
            .context("Conversation no longer exists")?
            .1
            .len();
        let runs = &mut self.thread_mut(chat)?.helper_runs;
        let used = HelperRun::names(runs).into_values().collect();
        let name = available_name(&name_for(&id), &used);
        runs.push(HelperRun {
            id: id.clone(),
            name: Some(name),
            badge: None,
            badge_revision: 0,
            swarm: None,
            task,
            history_row,
            conversation: None,
            tool_input: false,
            model: model.into(),
            trust,
            assignment: assignment.into(),
            started: crate::automation::now(),
            finished: None,
            status: HelperStatus::Running,
            result: String::new(),
            work_log: Vec::new(),
            cli_model: None,
            reported_model: None,
            verification: None,
        });
        self.local_helper_runs.insert(id.clone(), chat);
        crate::sync::live::want(self, crate::sync::adapter::Want::Send);
        Ok(id)
    }

    pub(crate) fn finish_helper(
        &mut self,
        id: &str,
        status: HelperStatus,
        result: String,
        when: i64,
    ) {
        self.helper_previews.remove(id);
        let Some(chat) = self.local_helper_runs.remove(id) else {
            return;
        };
        if let Ok(thread) = self.thread_mut(chat)
            && let Some(run) = thread.helper_runs.iter_mut().rev().find(|r| r.id == id)
        {
            run.status = status;
            run.result = result;
            run.finished = Some(when.max(run.started));
            self.note_thread_update(chat);
            crate::sync::live::want(self, crate::sync::adapter::Want::Send);
        }
    }

    pub(crate) fn recover_helpers(&mut self) {
        let ids: Vec<_> = self.local_helper_runs.keys().cloned().collect();
        for id in ids {
            self.finish_helper(
                &id,
                HelperStatus::Stopped,
                "Spindle closed before the helper returned.".into(),
                crate::automation::now(),
            );
        }
    }
}
