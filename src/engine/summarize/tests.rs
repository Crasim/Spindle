use super::*;
use crate::engine::tests::fixture;
use std::time::Duration;

fn sample(path: &Path) -> Result<Engine> {
    let mut e = fixture(path);
    e.state
        .history
        .push(Message::new("user", "Original constraint").with_images(vec!["image".into()]));
    e.state
        .history
        .push(Message::new("assistant", "🦎光".repeat(2400)));
    e.state
        .history
        .push(Message::new("user", "Final correction"));
    e.state.thread.summary = Some(Summary {
        covered: 2,
        text: "stale summary".into(),
    });
    e.state.automation.chain = vec!["two".into()];
    e.command("/summary", false)?;
    Ok(e)
}

fn part(state: &mut State) -> Result<Part> {
    prepare(state, &state.queue[0], "one", 4096, Some(2050))
}

#[test]
fn reads_every_character_once_and_uses_new_summary_on_next_prompt() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = sample(dir.path())?;
    let s = &mut e.state;
    let mut total = 0;
    let mut calls = 0;
    assert!(s.queue[0].chain.is_empty());
    while !s.queue.is_empty() {
        let p = part(s)?;
        assert!(generation::message_tokens(&p.messages) <= 2050);
        assert_eq!(p.messages.len(), 2);
        assert!(p.messages[0].offered_tools().is_empty());
        assert!(p.messages.iter().all(|m| m.images.is_empty()));
        let msg = &p.messages[1].content;
        assert!(!msg.contains("stale summary"));
        assert_eq!(msg.contains("Original constraint"), calls == 0);
        assert_eq!(msg.contains("Fresh memory"), calls > 0);
        assert_eq!(msg.contains("Final correction"), p.next.row == 3);
        total += msg.matches('🦎').count() + msg.matches('光').count();
        assert_eq!(s.thread.summary.as_ref().unwrap().text, "stale summary");
        dispatched(&mut s.queue[0], p);
        receive(s, "one", &Observation::default(), Ok("Fresh memory".into()))?;
        calls += 1;
        assert!(calls < 40);
    }
    assert_eq!(total, 4800);
    assert!(calls > 1);
    assert_eq!(s.thread.summary.as_ref().unwrap().covered, 3);
    let mut messages = vec![
        Message::new("system", "Chat"),
        Message::new("user", "Next question"),
    ];
    s.add_chat_history(s.chat_id, 16384, &mut messages, false, &[], None)?;
    assert!(messages.iter().any(|m| m.content == "Fresh memory"));
    assert!(
        !messages
            .iter()
            .any(|m| m.content.contains("Original constraint"))
    );
    assert_eq!(s.history.len(), 3);
    Ok(())
}

#[test]
fn interrupted_stale_empty_and_limited_responses_leave_previous_context_intact() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = sample(dir.path())?;
    assert!(e.command("/summary", false).is_err());
    let s = &mut e.state;
    let p = part(s)?;
    let first = p.messages[1].content.len();
    dispatched(&mut s.queue[0], p);
    receive(
        s,
        "one",
        &Observation::default(),
        Err(crate::providers::PromptTooLong::no_room().into()),
    )?;
    let p = part(s)?;
    assert!(p.messages[1].content.len() < first);
    assert!(p.messages[1].content.contains("Original constraint"));
    dispatched(&mut s.queue[0], p);
    for obs in [
        Observation {
            output_limited: true,
            ..Default::default()
        },
        Observation {
            rejected: true,
            ..Default::default()
        },
    ] {
        assert!(receive(s, "one", &obs, Ok("partial".into())).is_err());
    }
    assert!(receive(s, "one", &Observation::default(), Ok("   ".into())).is_err());
    assert!(receive(s, "two", &Observation::default(), Ok("bad route".into())).is_err());
    receive(
        s,
        "one",
        &Observation::default(),
        Ok("private working draft".into()),
    )?;
    let wire = serde_json::to_string(&s.queue[0])?;
    assert!(!wire.contains("private working draft") && !wire.contains("Original constraint"));
    let restored: Task = serde_json::from_str(&wire)?;
    assert!(prepare(s, &restored, "one", 4096, None).is_err());
    s.history[0].content = "Corrected text".into();
    assert!(part(s).is_err());
    assert!(receive(s, "one", &Observation::default(), Ok("stale".into())).is_err());
    stop_failed_task(s, "cancelled");
    assert_eq!(s.history.len(), 3);
    assert_eq!(s.thread.summary.as_ref().unwrap().text, "stale summary");
    assert!(s.queue.is_empty());
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn scheduler_uses_only_the_chosen_model_and_accounts_for_each_pass() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    const MODEL: &str = "@fixture/summary";
    let session = dir.path().join("session");
    e.store = Some(Store::open_directory(&session)?.0);
    e.models = vec![MODEL.into()];
    e.state.model = MODEL.into();
    e.state.preferences.ollama_on = false;
    e.state.preferences.ollama = "http://127.0.0.1:1".into();
    e.api = Ollama::with_client(
        reqwest::Client::builder()
            .no_proxy()
            .https_only(true)
            .build()?,
    );
    e.state.tuning.entry(MODEL.into()).or_default().context = Some(8192);
    e.state
        .history
        .push(Message::new("user", "Start of transcript"));
    e.state.history.push(Message::new(
        "assistant",
        format!("{}Final marker", "detail ".repeat(5000)),
    ));
    e.command("/summary", false)?;
    let run = e.state.queue[0].run_id();
    TEST_MODEL.set(Some(|model, msgs, obs| {
        ensure!(
            model == MODEL && msgs.len() == 2 && msgs[0].offered_tools().is_empty(),
            "wrong route"
        );
        ensure!(
            msgs[1].content.contains("Start of transcript")
                || msgs[1].content.contains("working memory"),
            "missing context"
        );
        obs.input = 200;
        obs.output = 36;
        Ok(if msgs[1].content.contains("Final marker") {
            "Finished summary"
        } else {
            "working memory"
        }
        .into())
    }));
    let (tx, input) = channel::unbounded_channel();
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
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        tokio::join!(e.run(input, output, SessionMode::Headless), wait)
    })
    .await;
    TEST_MODEL.set(None);
    let (done, s) = result?;
    done?;
    assert_eq!(
        s.thread.summary.as_ref().context("No summary")?.text,
        "Finished summary"
    );
    assert_eq!(s.history.len(), 2);
    assert!(s.requests.is_empty());
    let calls = s.run_usage[&run].calls;
    assert!(calls > 1);
    assert_eq!(s.automation.meters[MODEL].output, 36 * u64::from(calls));
    let (_, restored) = Store::open_directory(&session)?;
    assert_eq!(
        restored.thread.summary.as_ref().unwrap().text,
        "Finished summary"
    );
    assert_eq!(restored.history.len(), 2);
    Ok(())
}
