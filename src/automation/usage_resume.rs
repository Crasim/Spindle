//! Keep retry estimates separate from provider deadlines and workspace budgets.
use super::*;
use serde_json::Value;

pub(super) fn timestamp(epoch: i64, now: i64) -> Option<i64> {
    let seconds = if epoch >= 1_000_000_000_000 {
        epoch.saturating_add(999) / 1000
    } else {
        epoch
    };
    (seconds > now && chrono::DateTime::from_timestamp(seconds, 0).is_some()).then_some(seconds)
}

pub(super) fn absolute_reset(raw: &str, now: i64) -> Option<i64> {
    match raw.parse::<i64>() {
        Ok(epoch) => timestamp(epoch, now),
        Err(_) => DateTime::parse_from_rfc3339(raw)
            .ok()
            .map(|d| d.timestamp())
            .filter(|t| *t > now),
    }
}

fn field(value: &Value, absolute: bool, time: i64) -> Option<i64> {
    let number;
    let raw = if let Some(raw) = value.as_str() {
        raw
    } else {
        number = value.as_number()?.to_string();
        &number
    };
    if absolute {
        absolute_reset(raw, time)
    } else {
        reset_time(raw, time)
    }
}

impl Observation {
    // Only parse bounded error data. Never persist the provider's response body.
    pub(crate) async fn read_limit_error(&mut self, mut response: reqwest::Response) {
        if matches!(response.status().as_u16(), 401 | 402 | 404) {
            return;
        }
        let read = async {
            let mut body = Vec::new();
            while let Some(bytes) = response.chunk().await.ok()? {
                if body.len() + bytes.len() > 64 * 1024 {
                    return None;
                }
                body.extend_from_slice(&bytes);
            }
            serde_json::from_slice::<Value>(&body).ok().or_else(|| {
                let message = std::str::from_utf8(&body).ok()?;
                Some(serde_json::json!({ "message": message }))
            })
        };
        if let Ok(Some(data)) = tokio::time::timeout(std::time::Duration::from_secs(5), read).await
        {
            self.limit_error(&data, now());
        }
    }

    pub(crate) fn limit_error(&mut self, data: &Value, time: i64) -> bool {
        let error = data
            .pointer("/response/error")
            .or_else(|| data.get("error"))
            .unwrap_or(data);
        let known = [&error["code"], &error["type"], &data["code"], &data["type"]]
            .into_iter()
            .filter_map(Value::as_str)
            .any(|code| {
                matches!(
                    code,
                    "rate_limit_exceeded"
                        | "rate_limit_error"
                        | "usage_limit_reached"
                        | "usage_limit_exceeded"
                        | "subscription_sharing_usage_limit_exceeded"
                        | "quota_exceeded"
                        | "rate_limited"
                )
            });
        // Some gateways forward a provider's error message without the error code.
        // Inspect only error records, never assistant text or the prompt.
        let message = error["message"]
            .as_str()
            .or_else(|| error.as_str())
            .unwrap_or_default()
            .to_lowercase()
            .replace('’', "'");
        if !self.rejected
            && !known
            && ![
                "you've hit your usage limit",
                "you have reached your usage limit",
                "you've hit your limit",
                "usage limit reached",
                "usage limit exceeded",
                "rate limit exceeded",
                "rate limit reached",
                "weekly limit reached",
                "you've reached your weekly limit",
                "you've hit your weekly limit",
            ]
            .iter()
            .any(|text| message.contains(text))
        {
            return false;
        }
        self.rejected = true;
        let limit = self.limit.get_or_insert_with(|| Limit {
            reset: None,
            check_at: None,
            reason: "Provider usage limit reached".into(),
        });
        for source in [error, data] {
            for key in ["resets_at", "reset_at", "retry_at"] {
                limit.reset = limit.reset.max(field(&source[key], true, time));
            }
            for key in [
                "resets_in_seconds",
                "reset_after_seconds",
                "retry_after",
                "retry_after_seconds",
            ] {
                limit.reset = limit.reset.max(field(&source[key], false, time));
            }
        }
        true
    }
}

pub(super) fn configure(state: &mut State, value: &str, time: i64) -> Result<String> {
    let auto = &mut state.automation;
    match value {
        "on" => auto.auto_resume = true,
        "off" => auto.auto_resume = false,
        _ => {
            let minutes = value
                .parse::<u16>()
                .ok()
                .filter(|n| RETRY_MINUTES.contains(n))
                .context("Choose 15, 30, 60 or 180 minutes, or one to seven whole days")?;
            auto.retry_minutes = minutes;
        }
    }
    let next = auto.next_check(time);
    for limit in auto.limits.values_mut().filter(|l| l.reset.is_none()) {
        limit.check_at = next;
    }
    // Re-evaluate only provider waits. A stopped chat, user deferral, or permission
    // prompt must never be released by changing a retry preference.
    for index in 0..state.queue.len() {
        let task = &state.queue[index];
        if !usage_wait(task) {
            continue;
        }
        let Ok(model) = crate::engine::request_model(state, task) else {
            continue;
        };
        let block = state
            .automation
            .select(model, &task.chain, &task.disconnected, time);
        let task = &mut state.queue[index];
        match block {
            Err(limit) if limit.reason != DISCONNECTED => {
                set_usage_wait(task, &limit, state.automation.auto_resume);
            }
            _ => {
                task.retry_at = state.automation.auto_resume.then_some(time);
                task.hold_reason = Some(format!("{PROVIDER_HOLD}Check usage before resuming"));
            }
        }
    }
    Ok(match next {
        Some(_) => format!(
            "Auto-resume enabled · check every {} when the reset is unknown",
            interval_label(state.automation.retry_minutes)
        ),
        None => "Usage auto-resume disabled".into(),
    })
}

impl crate::engine::Engine {
    pub(super) fn usage_action(&mut self, action: &str, id: &str) -> Result<String> {
        let id = id.parse::<u64>()?;
        let chat = self.state.chat_id;
        let task = self
            .state
            .queue
            .iter()
            .find(|q| q.origin.unwrap_or(chat) == chat)
            .filter(|q| q.id == id && usage_wait(q))
            .context("This chat is no longer waiting for that usage limit")?;
        if action == "cancel" {
            return self.cancel_reply(chat, id);
        }
        let provider = route(crate::engine::request_model(&self.state, task)?).0;
        // A manual check can bring forward an estimated retry only. Real reset
        // times, workspace budgets and the provider's household gate still apply.
        if self
            .state
            .automation
            .limits
            .get(provider)
            .is_some_and(|l| l.reset.is_none())
        {
            self.state.automation.limits.remove(provider);
        }
        let task = self.state.queue.iter_mut().find(|q| q.id == id).unwrap();
        task.hold_reason = None;
        task.retry_at = None;
        Ok(format!("Checking usage for task #{id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const T: i64 = 1_800_000_000;

    #[test]
    fn codex_claude_and_gateway_errors_without_metadata_get_a_real_retry_timer() {
        for data in [
            json!({"type":"response.failed","response":{"error":{"code":"usage_limit_reached"}}}),
            json!({"type":"error","error":{"type":"rate_limit_error"}}),
            json!({"error":{"code":"subscription_sharing_usage_limit_exceeded","resets_at":null}}),
            json!({"error":{"message":"You’ve hit your usage limit. Please try again later."}}),
            json!({"error":"Rate limit exceeded"}),
            json!({"error":{"code":"rate_limit_exceeded","reset_at":"unavailable"}}),
        ] {
            let mut obs = Observation::default();
            assert!(obs.limit_error(&data, T));
            assert!(obs.rejected);
            let mut auto = Automation::default();
            auto.record_limit("test", obs.limit.unwrap(), T);
            let block = auto.select("@test/one", &[], &[], T).unwrap_err();
            assert_eq!(block.reset, None);
            assert_eq!(block.check_at, Some(T + 1800));
            assert!(auto.select("@test/one", &[], &[], T + 1800).is_ok());
            auto.record_limit("test", block, T + 1800);
            assert_eq!(auto.limits["test"].check_at, Some(T + 3600));
        }
        for data in [
            json!({"error":{"type":"authentication_error","message":"Invalid key"}}),
            json!({"error":{"code":"invalid_request_error"}}),
            json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}}),
        ] {
            let mut obs = Observation::default();
            assert!(!obs.limit_error(&data, T));
            assert!(!obs.rejected && obs.limit.is_none());
        }
    }

    #[test]
    fn exact_reset_beats_estimates_and_earlier_retry_after() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("retry-after", "17".parse().unwrap());
        let mut obs = Observation {
            rejected: true,
            limit: provider_limit(&headers, 429, 100, T),
            ..Default::default()
        };
        assert!(obs.limit_error(&json!({"error":{"resets_at":(T+WEEK)*1000}}), T));
        assert_eq!(obs.limit.unwrap().reset, Some(T + WEEK));
        headers.insert(
            "anthropic-ratelimit-unified-reset",
            (T + WEEK).to_string().parse().unwrap(),
        );
        assert_eq!(
            provider_limit(&headers, 429, 100, T).unwrap().reset,
            Some(T + WEEK)
        );
        assert_eq!(reset_time("7d", T), Some(T + WEEK));
        assert_eq!(reset_time("1w", T), Some(T + WEEK));
        assert_eq!(reset_time("0", T), None);
        assert_eq!(reset_time(&(T - 10).to_string(), T), None);
        let mut auto = Automation::default();
        auto.record_limit("test", provider_limit(&headers, 429, 100, T).unwrap(), T);
        auto.record_limit(
            "test",
            provider_limit(&Default::default(), 429, 100, T).unwrap(),
            T + 1,
        );
        assert_eq!(auto.limits["test"].reset, Some(T + WEEK));
        assert_eq!(
            auto.select("@test/one", &["local".into()], &[], T + 1)
                .unwrap(),
            "local"
        );
    }

    #[test]
    fn provider_retry_never_shortens_an_exhausted_workspace_budget() {
        let mut auto = Automation::default();
        auto.rules.push(Rule {
            scope: "test".into(),
            cap: 10,
            used: 9,
            period: WEEK,
            percent: 90,
            reset: T + WEEK,
            pause: true,
        });
        auto.record_limit(
            "test",
            provider_limit(&Default::default(), 429, 100, T).unwrap(),
            T,
        );
        let chain = vec!["local".into()];
        assert_eq!(
            auto.select("@test/one", &chain, &[], T)
                .unwrap_err()
                .deadline(),
            Some(T + WEEK)
        );
        assert_eq!(
            auto.select("@test/one", &chain, &[], T + 1800)
                .unwrap_err()
                .deadline(),
            Some(T + WEEK)
        );
        assert_eq!(
            auto.select("@test/one", &chain, &[], T + WEEK).unwrap(),
            "@test/one"
        );
    }
}
