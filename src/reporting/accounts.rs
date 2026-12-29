//! Read-only quota probes. The CLIs own authentication. Never send a prompt,
//! start a thread, persist a raw response or surface CLI stderr in the UI.
use super::*;
use crate::engine::cli_helpers::Cli;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub checked: i64,
    pub account: String,
    pub plan: String,
    pub windows: Vec<crate::usage::Window>,
    pub lifetime: Option<u64>,
    pub daily: BTreeMap<String, u64>,
    pub error: Option<String>,
}

impl Snapshot {
    pub fn fresh(&self, now: i64) -> bool {
        self.error.is_none()
            && (0..300).contains(&now.saturating_sub(self.checked))
            && !self.windows.is_empty()
            && self.windows.iter().all(|w| w.reset.is_none_or(|r| r > now))
    }
}

fn decode(
    source: &str,
    identity: &Value,
    quota: &Value,
    stats: &Value,
    now: i64,
) -> Result<Snapshot> {
    let account = &identity["account"];
    let codex = source == "Codex";
    let mut report = Snapshot {
        checked: now,
        ..Default::default()
    };
    if let Some(email) = account["email"].as_str().filter(|s| !s.is_empty()) {
        // Scope by organization/plan where available. Never store email or account tokens.
        let key = json!([
            source,
            email.trim().to_lowercase(),
            account["organization"],
            account["accountId"],
            account["subscriptionType"],
            account["planType"]
        ]);
        report.account =
            crate::sync::core::hex(&crate::sync::core::sha256(key.to_string().as_bytes()));
    }
    report.plan = account[if codex {
        "planType"
    } else {
        "subscriptionType"
    }]
    .as_str()
    .unwrap_or("")
    .chars()
    .take(48)
    .collect();
    let mut push = |name: &str, percent: &Value, reset: Option<i64>| {
        if let Some(used) = percent.as_f64().filter(|p| (0.0..=100.).contains(p)) {
            report.windows.push(crate::usage::Window {
                name: name.into(),
                used,
                reset,
            });
        }
    };
    if codex {
        let limits = quota
            .pointer("/rateLimitsByLimitId/codex")
            .filter(|v| v.is_object())
            .unwrap_or(&quota["rateLimits"]);
        for (key, label) in [("primary", "Primary"), ("secondary", "Secondary")] {
            let w = &limits[key];
            let name = match w["windowDurationMins"].as_u64() {
                Some(300) => "5-hour".into(),
                Some(10080) => "Weekly".into(),
                Some(n) if n > 0 => format!("{n} min"),
                _ => label.into(),
            };
            push(&name, &w["usedPercent"], w["resetsAt"].as_i64());
        }
        let individual = &limits["individualLimit"];
        if let Some(left) = individual["remainingPercent"].as_f64() {
            push(
                "Individual",
                &json!(100. - left),
                individual["resetsAt"].as_i64(),
            );
        }
        report.lifetime = stats["summary"]["lifetimeTokens"].as_u64();
        if let Some(rows) = stats["dailyUsageBuckets"].as_array() {
            for row in rows.iter().rev().take(92) {
                if let (Some(day), Some(n)) = (row["startDate"].as_str(), row["tokens"].as_u64())
                    && chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
                {
                    report.daily.insert(day.to_owned(), n);
                }
            }
        }
    } else {
        ensure!(
            quota["rate_limits_available"] != false,
            "Subscription limits unavailable for this Claude login."
        );
        for (key, label) in [
            ("five_hour", "5-hour"),
            ("seven_day", "Weekly"),
            ("seven_day_opus", "Opus weekly"),
            ("seven_day_sonnet", "Sonnet weekly"),
            ("seven_day_oauth_apps", "OAuth apps weekly"),
            ("seven_day_cowork", "Cowork weekly"),
        ] {
            let w = &quota["rate_limits"][key];
            let reset = w["resets_at"]
                .as_str()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.timestamp());
            push(label, &w["utilization"], reset);
        }
    }
    ensure!(
        !report.windows.is_empty(),
        "No subscription windows returned. Check the CLI login and version."
    );
    Ok(report)
}

async fn read(cli: Cli) -> Result<Snapshot> {
    let path = cli
        .find()
        .context("CLI unavailable. Install it and sign in on this device.")?;
    let tmp = tempfile::tempdir().context("Cannot prepare an isolated usage check.")?;
    let mut cmd = Command::new(path);
    let codex = cli == Cli::Codex;
    let messages = if codex {
        cmd.arg("app-server");
        vec![
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"spindle","title":"Spindle","version":env!("CARGO_PKG_VERSION")}}}),
            json!({"method":"initialized","params":{}}),
            json!({"id":2,"method":"account/read","params":{"refreshToken":false}}),
            json!({"id":3,"method":"account/rateLimits/read","params":null}),
            json!({"id":4,"method":"account/usage/read"}),
        ]
    } else {
        cmd.args([
            "-p",
            "--safe-mode",
            "--no-session-persistence",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--strict-mcp-config",
            "--tools",
            "",
        ]);
        vec![
            json!({"type":"control_request","request_id":"1","request":{"subtype":"initialize"}}),
            json!({"type":"control_request","request_id":"2","request":{"subtype":"get_usage"}}),
        ]
    };
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .current_dir(tmp.path())
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Cannot start the usage reader.")?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap());
    let mut replies = Vec::new();
    for msg in messages {
        let optional = msg["id"] == 4;
        let request = async {
            input
                .write_all(format!("{msg}\n").as_bytes())
                .await
                .context("Usage reader closed.")?;
            if msg["method"] == "initialized" {
                return Ok(None);
            }
            for _ in 0..64 {
                use tokio::io::AsyncReadExt;
                let mut line = Vec::new();
                let bytes = (&mut lines)
                    .take(1_048_576)
                    .read_until(b'\n', &mut line)
                    .await
                    .context("Cannot read account limits.")?;
                ensure!(
                    bytes > 0 && bytes < 1_048_576,
                    "Usage reader closed. Check CLI login and version."
                );
                let Ok(mut event) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                if codex && event["id"] == msg["id"] {
                    ensure!(
                        event.get("error").is_none(),
                        "Codex account check failed. Check connectivity and sign-in."
                    );
                    return Ok(Some(event["result"].take()));
                }
                if !codex
                    && event["type"] == "control_response"
                    && event["response"]["request_id"] == msg["request_id"]
                {
                    ensure!(
                        event["response"]["subtype"] == "success",
                        "Claude usage unavailable. Check connectivity and sign-in."
                    );
                    return Ok(Some(event["response"]["response"].take()));
                }
            }
            anyhow::bail!("Account check returned no matching response.")
        };
        if optional {
            if let Ok(Ok(Some(value))) =
                tokio::time::timeout(std::time::Duration::from_secs(4), request).await
            {
                replies.push(value);
            }
        } else if let Some(value) = request.await? {
            replies.push(value);
        }
    }
    drop(input);
    let _ = child.kill().await;
    let i = usize::from(codex);
    decode(
        if codex { "Codex" } else { "Claude" },
        &replies[i],
        &replies[i + 1],
        replies.get(i + 2).unwrap_or(&Value::Null),
        crate::automation::now(),
    )
}

pub async fn check(name: &str) -> Result<Snapshot> {
    let cli = match name {
        "Codex" => Cli::Codex,
        "Claude" => Cli::Claude,
        _ => anyhow::bail!("Unknown source"),
    };
    tokio::time::timeout(std::time::Duration::from_secs(24), read(cli))
        .await
        .context("Account check timed out.")?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_are_account_reports_and_zero_is_real() -> Result<()> {
        let id = json!({"account":{"email":"local@example.invalid"}});
        let c = decode(
            "Claude",
            &id,
            &json!({"rate_limits":{"five_hour":{"utilization":0},"seven_day":{"utilization":92,"resets_at":"2030-01-01T00:00:00Z"}}}),
            &Value::Null,
            10,
        )?;
        assert_eq!(c.windows.len(), 2);
        assert_eq!(c.windows[0].used, 0.);
        assert!(c.fresh(50) && !c.fresh(310));
        assert!(!serde_json::to_string(&c)?.contains("example.invalid"));
        let x = decode(
            "Codex",
            &id,
            &json!({"rateLimits":{"primary":{"windowDurationMins":10080,"usedPercent":25}}}),
            &json!({"summary":{"lifetimeTokens":1000}}),
            10,
        )?;
        assert_eq!(x.windows[0].name, "Weekly");
        assert_eq!(x.windows[0].used, 25.);
        assert_eq!(x.lifetime, Some(1000));
        assert!(decode("Claude", &id, &Value::Null, &Value::Null, 10).is_err());
        Ok(())
    }
    #[tokio::test]
    #[ignore = "Read-only live test against both installed CLI accounts"]
    async fn live_usage_accounts() -> Result<()> {
        let (x, y) = tokio::join!(check("Codex"), check("Claude"));
        for (name, s) in [("Codex", x), ("Claude", y)] {
            let s = s?;
            for w in s.windows {
                println!("{name} {} {}% used, reset {:?}", w.name, w.used, w.reset);
            }
            println!("{name} account activity days {}", s.daily.len());
        }
        Ok(())
    }
}
