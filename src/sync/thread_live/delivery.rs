//! Private to this installation. The receipt, unlike a live packet, survives
//! process death with the job queue. Never treat a missing receipt as permission
//! to replay a possibly completed command.
use super::*;
use std::sync::Arc;

pub(crate) const WEEK: u64 = 7 * 24 * 60 * 60 * 1000;
pub(crate) const UNKNOWN: &str =
    "Delivery unconfirmed. Check the original device before resending.";
pub(crate) const TIMEOUT: &str =
    "The running device did not acknowledge your input. Check the thread before resending.";

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Ledger {
    pub received: BTreeMap<String, Decision>,
    pub outgoing: BTreeMap<String, Pending>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Decision {
    pub at: u64,
    pub chat: String,
    pub fingerprint: String,
    pub job: Option<u64>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub host: String,
    pub at: u64,
    #[serde(skip)]
    last_progress: u64,
    pub input: Arc<Input>,
    // Once a complete submission may have crossed the wire, only ask for status.
    pub exposed: bool,
    #[serde(default)]
    relay: bool,
    pub uncertain: bool,
}

pub(crate) fn tracked(input: &Input) -> bool {
    matches!(input.action, Action::Queue(_) | Action::Attach { .. })
}
pub(crate) fn fingerprint(input: &Input) -> String {
    core::hex(&core::sha256(
        &serde_json::to_vec(input).expect("serializable delivery"),
    ))
}
impl Ledger {
    pub fn prune(&mut self, now: u64, jobs: &BTreeSet<u64>) {
        self.received.retain(|_, r| {
            if r.job.is_some_and(|id| jobs.contains(&id))
                && now.saturating_sub(r.at) >= 60 * 60 * 1000
            {
                r.at = now;
            }
            now.saturating_sub(r.at) < WEEK
        });
        self.outgoing.retain(|_, p| now.saturating_sub(p.at) < WEEK);
    }
    pub fn status(&self, chat: &str) -> Option<(&str, &Pending)> {
        self.outgoing
            .iter()
            .filter(|(_, p)| p.input.chat == chat)
            .max_by_key(|(_, p)| (p.uncertain, p.at))
            .map(|(id, p)| (id.as_str(), p))
    }
}
impl Pending {
    pub fn needs_attention(&self) -> bool {
        let timeout=if self.relay {POINT_INPUT_MS} else {INPUT_MS};
        self.uncertain || Hlc::now_ms().saturating_sub(self.at.max(self.last_progress)) >= timeout
    }
    pub fn prompt(&self) -> &str {
        match &self.input.action {
            Action::Queue(text) | Action::Attach { prompt: text, .. } => text,
            _ => "",
        }
    }
}

impl Channel {
    /// Stage new delivery IDs and upload bodies in the encrypted session. The
    /// caller must save before publishing either the prompt or the final chunk.
    pub(crate) fn stage(&self, state: &mut State) -> Result<bool> {
        let Some(s) = state.space.as_mut() else {
            return Ok(false);
        };
        let mut dirty = false;
        for (id, (host, at, header)) in &self.pending {
            if !tracked(header) {
                continue;
            }
            let upload = self.outgoing.get(id);
            let relay=upload.is_none() && has_point(s);
            let final_piece = upload.is_none_or(|t| t.offset + CHUNK >= t.bytes.len());
            if let Some(saved) = s.delivery.outgoing.get_mut(id) {
                if upload.is_some_and(|t| t.offset > 0) {
                    saved.last_progress = *at;
                }
                if final_piece && !saved.exposed {
                    saved.exposed = true;
                    dirty = true;
                }
                continue;
            }
            let mut input = header.clone();
            if let Some(t) = upload {
                input.action = serde_json::from_slice(&t.bytes)?;
            }
            s.delivery.outgoing.insert(
                id.clone(),
                Pending {
                    host: host.clone(),
                    at: *at,
                    last_progress: *at,
                    input: Arc::new(input),
                    exposed: final_piece,
                    relay,
                    uncertain: false,
                },
            );
            dirty = true;
        }
        Ok(dirty)
    }
    pub(crate) fn recover(&mut self, state: &State, members: &[(String, String, bool, bool)]) {
        let Some(s) = state.space.as_ref() else {
            return;
        };
        let now = Hlc::now_ms();
        for (id, p) in &s.delivery.outgoing {
            if self.pending.contains_key(id)
                || now.saturating_sub(p.at) >= WEEK
                || !members
                    .iter()
                    .any(|(d, _, me, removed)| !me && !removed && d == &p.host)
                || !local(state, &p.input.chat).is_some_and(|c| {
                    permitted(state, &p.host, c)
                        && (p.exposed
                            || !p.input.run.starts_with("start/")
                            || state.chat_host(c) == Some(&p.host))
                })
            {
                continue;
            }
            if p.exposed || p.uncertain {
                // A read-only query rides an existing frame. Bound retries after
                // an outage, including when the peer predates status queries.
                self.queries
                    .entry(id.clone())
                    .or_insert_with(|| (p.host.clone(), now));
            } else if let Action::Attach { .. } = &p.input.action
                && self.outgoing.is_empty()
                && self.pending.len() < 16
                && let Ok(bytes) = serde_json::to_vec(&p.input.action)
                && bytes.len() <= MAX_TRANSFER
            {
                let mut header = (*p.input).clone();
                header.action = Action::Queue(String::new());
                self.pending
                    .insert(id.clone(), (p.host.clone(), now, header));
                self.outgoing
                    .insert(id.clone(), Transfer { bytes, offset: 0 });
            }
        }
    }
    pub(crate) fn abandon(&mut self, id: &str) {
        self.pending.remove(id);
        self.outgoing.remove(id);
        self.queries.remove(id);
    }
}
