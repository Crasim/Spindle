use crate::automation::{Limit, now};
use anyhow::{Context, Result, ensure};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct CloudUsage {
    pub checked: i64,
    pub requests: Option<u64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub purchased: Option<f64>,
    pub included: Option<f64>,
    pub windows: Vec<Window>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Window {
    pub name: String,
    pub used: f64,
    pub reset: Option<i64>,
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}
fn reset(v: &Value) -> Option<i64> {
    if let Some(t) = v.as_i64().or_else(|| v.as_str()?.parse().ok()) {
        return Some(if t >= 1_000_000_000_000 { t.saturating_add(999) / 1000 } else { t });
    }
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|d| d.timestamp())
}

impl CloudUsage {
    pub fn summary(&self) -> String {
        let mut rows = vec!["Ollama Cloud usage".to_owned()];
        if let Some(n) = self.requests {
            rows.push(format!("7 days: {n} requests"));
        }
        for w in &self.windows {
            rows.push(format!(
                "{}: {:.2}% used{}",
                w.name,
                w.used,
                w.reset
                    .map(|r| format!(" · resets {}", crate::automation::local_time(r)))
                    .unwrap_or_default()
            ));
        }
        rows.extend(self.warnings.iter().cloned());
        rows.join("\n")
    }
    pub(crate) fn balance(&mut self, v: &Value) -> Result<()> {
        ensure!(
            v.get("included").is_some() || v.get("purchased").is_some(),
            "No account balance reported"
        );
        let included = &v["included"];
        for (key, name) in [
            ("session", "Session"),
            ("weekly", "Weekly"),
            ("monthly", "Monthly"),
        ] {
            let item = &included[key];
            if let Some(left) =
                number(&item["remaining_percent"]).filter(|n| (0.0..=100.0).contains(n))
            {
                self.windows.push(Window {
                    name: name.into(),
                    used: 100.0 - left,
                    reset: reset(&item["resets_at"]),
                });
            }
        }
        self.purchased = number(&v["purchased"]["balance_usd"]);
        self.included = number(&included["balance_usd"]);
        if let (Some(left), Some(allowance)) = (
            self.included,
            number(&included["allowance_usd"]).filter(|v| *v > 0.0),
        ) {
            self.windows.push(Window {
                name: "Included credit".into(),
                used: (100.0 * (1. - left / allowance)).clamp(0., 100.),
                reset: reset(&included["period"]["until"])
                    .or_else(|| reset(&included["resets_at"])),
            });
        }
        Ok(())
    }
    pub fn limit(&self, threshold: u32, time: i64) -> Option<Limit> {
        self.windows
            .iter()
            .filter(|w| w.used >= f64::from(threshold) && w.reset.is_none_or(|t| t > time))
            .map(|w| Limit {
                check_at: None,
                reason: format!(
                    "Ollama Cloud {} usage {:.2}% (hold at {threshold}%)",
                    w.name, w.used
                ),
                reset: w.reset,
            })
            .max_by_key(|l| l.reset.unwrap_or(i64::MAX))
    }
}

async fn get(client: &reqwest::Client, path: &str) -> Result<Value> {
    Ok(crate::ollama::request(client, reqwest::Method::GET, path)?
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

pub async fn pull(client: &reqwest::Client, mut previous: CloudUsage) -> CloudUsage {
    let (usage, balance) = tokio::join!(
        get(client, "usage?range=7d&scope=self"),
        get(client, "balance")
    );
    previous.warnings.clear();
    let mut changed = false;
    match usage.and_then(|v| v.get("totals").cloned().context("Missing usage totals")) {
        Ok(v) => {
            previous.requests = v["request_count"].as_u64();
            previous.input = v["input_tokens"].as_u64();
            previous.output = v["output_tokens"].as_u64();
            changed = true;
        }
        Err(_) => previous
            .warnings
            .push("Seven-day totals unavailable from local Ollama".into()),
    }
    let mut fresh = CloudUsage::default();
    match balance.and_then(|v| fresh.balance(&v)) {
        Ok(()) => {
            previous.windows = fresh.windows;
            previous.included = fresh.included;
            previous.purchased = fresh.purchased;
            changed = true;
        }
        Err(_) => previous.warnings.push(
            "Balance unavailable from local Ollama; any displayed balance is the last received"
                .into(),
        ),
    }
    if changed {
        previous.checked = now();
    }
    previous
}

pub fn header_stats(headers: &reqwest::header::HeaderMap) -> Vec<String> {
    let mut result = Vec::new();
    for unit in ["requests", "tokens", "input-tokens", "output-tokens"] {
        for prefix in ["x-ratelimit", "anthropic-ratelimit"] {
            let name = |field: &str| {
                if prefix == "x-ratelimit" {
                    format!("{prefix}-{field}-{unit}")
                } else {
                    format!("{prefix}-{unit}-{field}")
                }
            };
            let value = |field: &str| headers.get(name(field))?.to_str().ok()?.parse::<u64>().ok();
            if let (Some(remaining), Some(cap)) = (value("remaining"), value("limit")) {
                result.push(format!("{remaining} / {cap} {unit} remaining"));
            }
        }
    }
    result
}

/// A friendly name for a quota window given in minutes.
fn window_name(minutes: Option<i64>, fallback: &str) -> String {
    match minutes {
        Some(300) => "5-hour".into(),
        Some(10_080) => "Weekly".into(),
        Some(m) if m > 0 && m % 1440 == 0 => format!("{}-day", m / 1440),
        Some(m) if m > 0 && m % 60 == 0 => format!("{}-hour", m / 60),
        Some(m) if m > 0 => format!("{m}-minute"),
        _ => fallback.into(),
    }
}

/// Usage windows a provider reports in its response headers: ChatGPT plan windows
/// (`x-codex-*`), OpenAI API limits (`x-ratelimit-*`) and Claude API limits
/// (`anthropic-ratelimit-*`). `used` is a percentage.
pub fn header_windows(headers: &reqwest::header::HeaderMap, now: i64) -> Vec<Window> {
    let val = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
    let mut out = vec![];
    for (window, fallback) in [("primary", "Plan (short)"), ("secondary", "Plan (long)")] {
        let Some(used) = val(&format!("x-codex-{window}-used-percent"))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|n| n.is_finite())
        else {
            continue;
        };
        let minutes = val(&format!("x-codex-{window}-window-minutes")).and_then(|v| v.parse().ok());
        let reset = val(&format!("x-codex-{window}-reset-at"))
            .and_then(|v| v.parse::<i64>().ok().or_else(|| crate::automation::reset_time(v, now)))
            .or_else(|| {
                val(&format!("x-codex-{window}-reset-after-seconds"))
                    .and_then(|v| v.parse::<i64>().ok())
                    .and_then(|n| now.checked_add(n))
            });
        out.push(Window { name: window_name(minutes, fallback), used: used.clamp(0., 100.), reset });
    }
    for (prefix, units) in [
        ("x-ratelimit", &["requests", "tokens"][..]),
        ("anthropic-ratelimit", &["requests", "tokens", "input-tokens", "output-tokens"][..]),
    ] {
        for unit in units {
            let name = |field: &str| {
                if prefix == "x-ratelimit" {
                    format!("{prefix}-{field}-{unit}")
                } else {
                    format!("{prefix}-{unit}-{field}")
                }
            };
            let number = |field: &str| val(&name(field)).and_then(|v| v.parse::<f64>().ok());
            if let (Some(cap), Some(left)) = (number("limit").filter(|c| *c > 0.), number("remaining")) {
                let mut label = unit.replace('-', " ");
                label[..1].make_ascii_uppercase();
                out.push(Window {
                    name: label,
                    used: (100. * (cap - left) / cap).clamp(0., 100.),
                    reset: val(&name("reset")).and_then(|v| crate::automation::reset_time(v, now)),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_and_api_limits_are_read_from_response_headers() {
        let mut h = reqwest::header::HeaderMap::new();
        for (k, v) in [
            ("x-codex-primary-used-percent", "42.5"),
            ("x-codex-primary-window-minutes", "300"),
            ("x-codex-primary-reset-after-seconds", "600"),
            ("x-codex-secondary-used-percent", "10"),
            ("x-codex-secondary-window-minutes", "10080"),
            ("anthropic-ratelimit-tokens-limit", "1000"),
            ("anthropic-ratelimit-tokens-remaining", "250"),
            ("anthropic-ratelimit-tokens-reset", "2030-01-01T00:00:00Z"),
            ("x-ratelimit-limit-requests", "500"),
            ("x-ratelimit-remaining-requests", "499"),
            ("x-ratelimit-reset-requests", "6m0s"),
        ] {
            h.insert(k, v.parse().unwrap());
        }
        let w = header_windows(&h, 1_000);
        let find = |n: &str| w.iter().find(|w| w.name == n).unwrap();
        assert_eq!((find("5-hour").used, find("5-hour").reset), (42.5, Some(1_600)));
        assert_eq!(find("Weekly").used, 10.);
        assert_eq!(find("Tokens").used, 75.);
        assert_eq!(find("Tokens").reset, Some(1_893_456_000));
        assert_eq!(find("Requests").reset, Some(1_360));
    }
    #[test]
    fn reported_windows_hold_cloud_until_the_latest_reset() {
        let mut stats = CloudUsage::default();
        stats.balance(&serde_json::json!({"included":{"session":{"remaining_percent":9.0,"resets_at":"2030-01-01T00:00:00Z"},"weekly":{"remaining_percent":2.0,"resets_at":"2030-01-04T00:00:00Z"}},"purchased":{"balance_usd":"1.25"}})).unwrap();
        assert_eq!(stats.purchased, Some(1.25));
        assert!(stats.limit(99, 0).is_none());
        assert!(stats.limit(90, 0).unwrap().reason.contains("Weekly"));
        assert!(stats.limit(90, 2_000_000_000).is_none());
    }
}
