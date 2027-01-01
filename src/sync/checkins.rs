//! Local transport policy. Only the preference (never readiness, paths, permissions,
//! or the owner's setup code) can travel inside an authenticated pairing payload.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    pub gap: u64,
    pub window: u64,
    pub batch: u64,
    pub fallback: u64,
}
impl Default for Preferences {
    fn default() -> Self {
        Self::LOW
    }
}
impl Preferences {
    pub const LOW: Self = Self {
        gap: 1800,
        window: 3600,
        batch: 300,
        fallback: 0,
    };
    pub const BALANCED: Self = Self {
        gap: 300,
        window: 900,
        batch: 60,
        fallback: 0,
    };
    pub const FAST: Self = Self {
        gap: 30,
        window: 120,
        batch: 15,
        fallback: 0,
    };
    pub fn valid(self) -> bool {
        (30..=86400).contains(&self.gap)
            && (self.gap..=604800).contains(&self.window)
            && (1..=self.gap).contains(&self.batch)
            && (self.fallback == 0 || (self.gap..=604800).contains(&self.fallback))
    }
    pub fn label(self) -> &'static str {
        match (Self {
            fallback: 0,
            ..self
        }) {
            Self::LOW => "Low",
            Self::BALANCED => "Balanced",
            Self::FAST => "Fast",
            _ => "Custom",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Store,
    Relay,
    #[default]
    Both,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub prefs: Preferences,
    pub chosen: bool,
    pub suggested: Option<Preferences>,
    pub mode: Mode,
    /// The site may further restrict this device's local selection.
    pub group_relay_only: bool,
    pub point_contact: u64,
    pub last: u64,
    pending: u64,
    latest: u64,
    pub revision: u64,
    pub owner: String,
    #[serde(skip)]
    pub ready_until: u64,
}
impl Schedule {
    pub fn history_allowed(&self) -> bool {
        self.mode != Mode::Relay && !self.group_relay_only
    }
    pub fn suggest(&mut self, prefs: Preferences) {
        if !self.chosen && prefs.valid() && prefs != self.prefs {
            self.suggested = Some(prefs);
        }
    }
    pub fn signal(&mut self, at: u64, now: u64) {
        if at > now || at < self.last || at <= self.latest || now - at > self.prefs.window {
            return;
        }
        if self.pending == 0 || at.saturating_sub(self.latest) > self.prefs.window {
            self.pending = at;
        }
        self.latest = at;
    }
    pub fn due(&self, now: u64) -> bool {
        let elapsed = now.saturating_sub(self.last);
        let p = self.prefs;
        (self.ready_until > now && elapsed >= 60)
            || (p.fallback > 0 && elapsed >= p.fallback.max(p.gap))
            || (self.pending != 0
                && now.saturating_sub(self.latest) <= p.window
                && elapsed >= p.gap
                && now.saturating_sub(self.pending) >= p.batch)
    }
    pub fn checked(&mut self, now: u64) {
        self.last = now;
        self.pending = 0;
        self.latest = 0;
    }
    pub fn configure(&mut self, cmd: &str, now: u64) -> Result<String> {
        match cmd {
            "ready" => self.ready_until = now + 900,
            "stop" => self.ready_until = 0,
            "store" => self.mode = Mode::Store,
            "relay" => self.mode = Mode::Relay,
            "both" => self.mode = Mode::Both,
            _ => {
                let prefs = match cmd {
                    "low" => Preferences::LOW,
                    "balanced" => Preferences::BALANCED,
                    "fast" => Preferences::FAST,
                    "suggested" => self.suggested.context("No host suggestion")?,
                    _ => serde_json::from_str(cmd)?,
                };
                ensure!(
                    prefs.valid(),
                    "Use a gap of 30 seconds to one day, batching within the gap and a window and optional fallback at least as long as the gap."
                );
                self.prefs = prefs;
                self.chosen = true;
                self.suggested = None;
            }
        }
        Ok("Sync point settings saved on this device".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_and_group_history_choices_must_both_allow_storage() {
        for mode in [Mode::Store,Mode::Both,Mode::Relay] {
            let mut schedule=Schedule {mode,..Default::default()};
            assert_eq!(schedule.history_allowed(),mode!=Mode::Relay);
            schedule.group_relay_only=true;
            assert!(!schedule.history_allowed());
            schedule.configure("ready",100).unwrap();
            let restored:Schedule=serde_json::from_slice(&serde_json::to_vec(&schedule).unwrap()).unwrap();
            assert!(!restored.history_allowed());
            assert_eq!(restored.ready_until,0);
        }
    }
    #[test]
    fn idle_burst_expiry_and_consent() {
        for prefs in [Preferences::LOW, Preferences::BALANCED, Preferences::FAST] {
            let mut s = Schedule {
                prefs,
                ..Default::default()
            };
            assert!(!(1..=86400).any(|t| s.due(t)));
            s.signal(1, 86401);
            s.signal(90000, 86401);
            assert!(!s.due(86500));
            for t in 86401..86411 {
                s.signal(t, t);
            }
            let now = 86401 + prefs.batch;
            assert!(s.due(now));
            s.checked(now);
            s.signal(86410, now);
            assert!(!s.due(now + prefs.gap));
            s.configure("ready", now).unwrap();
            assert!(s.due(now + 60));
            assert!(!s.due(now + 900));
            s.configure("low", now).unwrap();
            s.suggest(Preferences::FAST);
            let loaded: Schedule =
                serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap();
            assert_eq!(loaded.prefs, Preferences::LOW);
            assert_eq!(loaded.ready_until, 0);
            assert!(loaded.suggested.is_none());
        }
    }
}
