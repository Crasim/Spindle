use super::*;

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
            Self::Completed => "Completed",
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
    pub task: u64,
    #[serde(default)]
    pub history_row: usize,
    pub model: String,
    pub assignment: String,
    pub started: i64,
    pub finished: Option<i64>,
    pub status: HelperStatus,
    pub result: String,
}

impl HelperRun {
    pub fn merge(existing: &mut Vec<Self>, incoming: impl IntoIterator<Item = Self>) {
        let mut positions: BTreeMap<String, usize> = existing
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.clone(), i))
            .collect();
        for item in incoming {
            if let Some(&i) = positions.get(&item.id) {
                let rank = |r: &Self| (r.status != HelperStatus::Running, r.finished, r.status);
                if rank(&item) > rank(&existing[i]) {
                    existing[i] = item;
                }
            } else {
                positions.insert(item.id.clone(), existing.len());
                existing.push(item);
            }
        }
        existing.sort_by(|a, b| (a.started, &a.id).cmp(&(b.started, &b.id)));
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
        let id = crate::sync::core::hex(&crate::vault::random::<16>()?);
        let history_row = self
            .thread_data(chat)
            .context("Conversation no longer exists")?
            .1
            .len();
        self.thread_mut(chat)?.helper_runs.push(HelperRun {
            id: id.clone(),
            task,
            history_row,
            model: model.into(),
            assignment: assignment.into(),
            started: crate::automation::now(),
            finished: None,
            status: HelperStatus::Running,
            result: String::new(),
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
