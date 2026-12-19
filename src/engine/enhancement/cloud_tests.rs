//! Exercise dispatch without a provider, account, listening socket or API key.
use super::eligible;
use crate::{
    automation::Observation,
    engine::{Engine, SessionMode, TEST_MODEL, View, tests::fixture},
    ollama::{Message, Ollama},
    state::{Store, Thinking, Tuning},
};
use anyhow::{Context, Result, ensure};
use std::{path::Path, sync::mpsc, time::Duration};

const MODEL: &str = "@ollama-cloud/inkling-2-small:cloud";
const PROMPT: &str = "Give me two independent checks for a bicycle and a clock.";

fn inkling(root: &Path) -> Result<Engine> {
    let mut engine = fixture(root);
    engine.models = vec![MODEL.into()];
    engine.state.model = MODEL.into();
    let tuning = Tuning {
        context: Some(16_384),
        think_value: Some("high".into()),
        ..Default::default()
    };
    engine.command(
        &format!("/model-tuning {}", serde_json::json!([MODEL, tuning])),
        false,
    )?;
    Ok(engine)
}

#[test]
fn cloud_enhancements_are_independent_of_thinking_and_survive_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = inkling(dir.path())?;
    e.command(PROMPT, false)?;
    assert!(!eligible(&e.state, &e.state.queue[0]));
    // Advanced settings can enable enhancements and save tuning together.
    let high = serde_json::json!([MODEL, e.state.tuning[MODEL], true]);
    e.command(&format!("/model-tuning {high}"), false)?;
    let invalid = serde_json::json!([MODEL, {"context": 1}, false]);
    assert!(
        e.command(&format!("/model-tuning {invalid}"), false)
            .is_err()
    );
    assert!(eligible(&e.state, &e.state.queue[0]));
    assert_eq!(e.state.tuning[MODEL].think_value.as_deref(), Some("high"));

    // Changing only Thinking in the composer must preserve that choice.
    let off = Tuning {
        thinking: Thinking::Off,
        ..Default::default()
    };
    e.command(
        &format!("/model-tuning {}", serde_json::json!([MODEL, off])),
        false,
    )?;
    assert!(eligible(&e.state, &e.state.queue[0]));
    Store::open_directory(dir.path())?.0.save(&e.state)?;
    let (_store, reopened) = Store::open_directory(dir.path())?;
    assert!(reopened.preferences.enhancement_workflows);
    assert_eq!(reopened.tuning[MODEL].thinking, Thinking::Off);
    e.command("/enhancement-workflows false", false)?;
    assert!(!eligible(&e.state, &e.state.queue[0]));
    assert_eq!(e.state.tuning[MODEL].thinking, Thinking::Off);
    Ok(())
}

fn scripted_reply(model: &str, messages: &[Message], obs: &mut Observation) -> Result<String> {
    ensure!(
        model == MODEL && obs.tuning.think_value.as_deref() == Some("high"),
        "the model and its selected thinking level must survive every call"
    );
    let user = &messages.last().context("missing prompt")?.content;
    if obs.preparing_brief {
        ensure!(user.contains(PROMPT), "missing original request");
        ensure!(
            messages[0]
                .content
                .contains("Split 2-3 independent deliverables"),
            "cloud model should receive the compact parallel planner"
        );
        return Ok(r#"{"brief":"Give both checks.","workers":["Examine the bicycle","Examine the clock"]}"#.into());
    }
    Ok(match user.as_str() {
        "Examine the bicycle" => "Check the tire pressure.",
        "Examine the clock" => "Check the battery.",
        _ if user.ends_with(PROMPT)
            && user.contains("Check the tire pressure.")
            && user.contains("Check the battery.") =>
        {
            "Combined both findings."
        }
        _ if user.contains(PROMPT) && !user.contains("Optional task brief") => "Single call.",
        _ => anyhow::bail!("unexpected helper or incomplete task brief"),
    }
    .into())
}

fn limited_reply(model: &str, messages: &[Message], obs: &mut Observation) -> Result<String> {
    if messages
        .last()
        .is_some_and(|m| m.content.contains("reached its output limit"))
    {
        let original = &messages[messages.len() - 2].content;
        ensure!(
            original.ends_with(PROMPT)
                && original.contains("Check the tire pressure.")
                && original.contains("Check the battery."),
            "lost the brief on retry"
        );
        return Ok("Combined both findings.".into());
    }
    let answer = scripted_reply(model, messages, obs)?;
    if answer == "Combined both findings." {
        obs.output_limited = true;
        return Ok(String::new());
    }
    Ok(answer)
}

#[tokio::test(flavor = "current_thread")]
async fn cloud_enhancements_dispatch_helpers_only_when_enabled_and_within_budget() -> Result<()> {
    struct Restore(bool, String);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_MODEL.set(None);
            crate::ollama::configure(self.0, &self.1);
        }
    }
    let _restore = Restore(crate::ollama::enabled(), crate::ollama::endpoint());
    for (enabled, limit, calls) in [(true, 0, 4), (false, 0, 1), (true, 1, 1), (true, 5, 5)] {
        // The last case exhausts the first answering segment, then continues
        // with both findings and no additional planning or helper calls.
        TEST_MODEL.set(Some(if limit == 5 {
            limited_reply
        } else {
            scripted_reply
        }));
        let dir = tempfile::tempdir()?;
        let mut e = inkling(dir.path())?;
        // No discovery. Reject HTTP for the background usage and window probes
        // before they can connect. The provider boundary above answers inference.
        e.state.preferences.ollama_on = false;
        e.state.preferences.ollama = "http://127.0.0.1:1".into();
        e.api = Ollama::with_client(
            reqwest::Client::builder()
                .no_proxy()
                .https_only(true)
                .build()?,
        );
        e.state.preferences.run_limits.calls = limit;
        e.command(&format!("/enhancement-workflows {enabled}"), false)?;
        e.command(PROMPT, false)?;
        let run = e.state.queue[0].run_id();
        let (tx, input) = tokio::sync::mpsc::unbounded_channel();
        let (output, views) = mpsc::channel();
        let wait = async {
            loop {
                if let Some(v) = views
                    .try_iter()
                    .find(|v: &View| !v.busy && v.state.queue.is_empty())
                {
                    let _ = tx.send("/exit".into());
                    break v.state;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let (result, state) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(e.run(input, output, SessionMode::Headless), wait)
        })
        .await?;
        result?;
        assert_eq!(state.run_usage[&run].calls, calls);
        assert_eq!(state.history.len(), 2);
        assert_eq!(state.history[0].content, PROMPT);
        assert_eq!(
            state.history[1].content,
            if calls >= 4 {
                "Combined both findings."
            } else {
                "Single call."
            }
        );
        let turn = &state.thread.turns[&1];
        assert_eq!(turn.enhancement_brief.is_some(), calls >= 4);
        let receipt = turn
            .prompt_resources
            .iter()
            .find_map(|r| r.strip_prefix("Enhancements · "));
        assert_eq!(
            receipt,
            match (enabled, limit) {
                (false, _) => None,
                (_, 1) => Some("In-prompt guidance only · model call limit"),
                _ => Some("Task brief used · 2 helper findings"),
            }
        );
    }
    Ok(())
}
