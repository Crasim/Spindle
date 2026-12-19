//! Household plan protection is local to the running workspace. Only provider
//! quota reports can authorize a request. Spindle's token estimates never do.
use super::*;
use reqwest::header::HeaderMap;
use std::sync::{
    Mutex,
    atomic::{AtomicU8, Ordering},
};

static RESERVE: AtomicU8 = AtomicU8::new(0);
static REPORTS: Mutex<BTreeMap<String, Report>> = Mutex::new(BTreeMap::new());
// Serialize protected plan requests, including concurrent helpers. Consume
// each report once so two requests cannot start against the same balance.
static GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const MAX_AGE: i64 = 300;

pub(crate) fn configure(percent: u8) {
    RESERVE.store(percent, Ordering::Release);
}

#[derive(Clone, Copy)]
struct Report {
    checked: i64,
    remaining: f64,
    reset: Option<i64>,
}

impl Report {
    fn read(headers: &HeaderMap, now: i64) -> Option<Self> {
        let mut remaining = 100.0_f64;
        let mut reset = None;
        for name in ["primary", "secondary"] {
            let prefix = format!("x-codex-{name}");
            let key = format!("{prefix}-used-percent");
            if name == "secondary" && !headers.contains_key(&key) {
                continue;
            }
            let used = headers.get(&key)?.to_str().ok()?.parse::<f64>().ok()?;
            if !(0.0..=100.0).contains(&used) {
                return None;
            }
            remaining = remaining.min(100. - used);
            let at = if let Some(raw) = headers.get(format!("{prefix}-reset-at")) {
                Some(raw.to_str().ok()?.parse::<i64>().ok()?)
            } else if let Some(raw) = headers.get(format!("{prefix}-reset-after-seconds")) {
                Some(now.checked_add(raw.to_str().ok()?.parse::<i64>().ok()?)?)
            } else {
                None
            };
            reset = reset.into_iter().chain(at).min();
        }
        Some(Self {
            checked: now,
            remaining,
            reset,
        })
    }

    fn fresh(self, now: i64) -> bool {
        (0..MAX_AGE).contains(&now.saturating_sub(self.checked))
            && self.reset.is_none_or(|r| r > now)
    }
}

fn allow(report: Option<Report>, reserve: u8, now: i64) -> Result<()> {
    if reserve == 0 {
        return Ok(());
    }
    let Some(report) = report.filter(|r| r.fresh(now)) else {
        bail!(
            "No fresh ChatGPT plan usage report. The {reserve}% household reserve is active. Choose a local model or a separately billed API."
        );
    };
    ensure!(
        report.remaining > f64::from(reserve),
        "ChatGPT has {:.2}% remaining. The household reserve is {reserve}%. Choose a local model or a separately billed API.",
        report.remaining
    );
    Ok(())
}

impl Provider {
    pub(crate) fn plan_scope(&self) -> Option<String> {
        let account = self.household_account()?;
        let id = ring::digest::digest(&ring::digest::SHA256, account.as_bytes());
        Some(format!(
            "chatgpt-account-{}",
            crate::sync::core::hex(&id.as_ref()[..12])
        ))
    }

    pub(crate) fn plan_label(&self) -> &str {
        #[cfg(any(windows, target_os = "android"))]
        if let Some(reg) = &self.registration {
            return &reg.label;
        }
        &self.name
    }

    fn household_account(&self) -> Option<&str> {
        #[cfg(any(windows, target_os = "android"))]
        if self.protocol == Protocol::ChatGpt {
            return self.registration.as_ref().map(|r| r.subject.as_str());
        }
        None
    }

    pub(super) fn observe_plan(&self, response: &reqwest::Response) {
        let Some(account) = self.household_account() else {
            return;
        };
        let mut reports = REPORTS.lock().unwrap();
        reports.remove(account);
        if response.status().is_success()
            && let Some(report) = Report::read(response.headers(), crate::automation::now())
        {
            reports.insert(account.to_owned(), report);
        }
    }

    pub(crate) fn plan_status(&self, reserve: u8) -> String {
        let report = self
            .household_account()
            .and_then(|id| REPORTS.lock().unwrap().get(id).copied());
        match allow(report, reserve, crate::automation::now()) {
            Ok(()) => report.map_or_else(String::new, |r| {
                format!("Plan remaining {:.2}% · Reserve {reserve}%", r.remaining)
            }),
            Err(e) => e.to_string(),
        }
    }

    pub(super) async fn plan_gate(&self) -> Option<tokio::sync::MutexGuard<'static, ()>> {
        if self.protocol == Protocol::ChatGpt && RESERVE.load(Ordering::Acquire) > 0 {
            Some(GATE.lock().await)
        } else {
            None
        }
    }

    pub(super) async fn before_generation(&self, client: &Client, key: &str) -> Result<()> {
        check_plan(self.protocol)?;
        if self.protocol != Protocol::ChatGpt {
            return Ok(());
        }
        let account = self
            .household_account()
            .context("Sign in to the ChatGPT account first.")?;
        let mut report = REPORTS.lock().unwrap().remove(account);
        let now = crate::automation::now();
        if RESERVE.load(Ordering::Acquire) > 0 && report.is_none_or(|r| !r.fresh(now)) {
            // Use the existing authorized model catalog for a non-generation
            // check. A missing report is never a reason to send a test prompt.
            report = match self
                .authorize(client.get(format!("{}/models", self.base)), key)
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                Ok(response) if response.status().is_success() => {
                    Report::read(response.headers(), crate::automation::now())
                }
                _ => None,
            };
        }
        check_plan(self.protocol)?;
        let decision = allow(
            report,
            RESERVE.load(Ordering::Acquire),
            crate::automation::now(),
        );
        if decision.is_err()
            && let Some(r) = report
        {
            REPORTS.lock().unwrap().insert(account.to_owned(), r);
        }
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserve_requires_current_plan_evidence_and_checks_both_windows() {
        let mut h = HeaderMap::new();
        h.insert("x-ratelimit-remaining-tokens", "900000".parse().unwrap());
        assert!(allow(Report::read(&h, 100), 20, 100).is_err());
        assert!(allow(None, 0, 100).is_ok());
        h.insert("x-codex-primary-used-percent", "35".parse().unwrap());
        let fresh = Report::read(&h, 100);
        assert!(allow(fresh, 20, 399).is_ok());
        assert!(allow(fresh, 20, 400).is_err());
        assert!(allow(fresh, 20, 99).is_err());
        h.insert("x-codex-secondary-used-percent", "80".parse().unwrap());
        assert!(allow(Report::read(&h, 100), 20, 100).is_err());
        h.insert("x-codex-secondary-used-percent", "79.9".parse().unwrap());
        h.insert(
            "x-codex-secondary-reset-after-seconds",
            "3".parse().unwrap(),
        );
        assert!(allow(Report::read(&h, 100), 20, 102).is_ok());
        assert!(allow(Report::read(&h, 100), 20, 103).is_err());
        for bad in ["NaN", "-5", "102", ""] {
            h.insert("x-codex-primary-used-percent", bad.parse().unwrap());
            assert!(allow(Report::read(&h, 100), 20, 100).is_err());
        }
    }
}
