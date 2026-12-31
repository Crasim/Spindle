use super::*;

#[test]
fn saved_jobs_are_excluded_from_serialized_library_state() {
    let session = crate::libraries::Session {
        delegates: Some(Arc::new(vec![crate::libraries::Delegate {
            model: "one".into(),
            task: "local-private".into(),
            answer: "test".into(),
            failed: false,
            at: 1,
            native_agent: true,
        }])),
        activity: Arc::new(vec![crate::libraries::ClaudeActivity {
            at: 1,
            tools: 2,
            posts: vec!["local-private-post".into()],
        }]),
        ..Default::default()
    };
    let saved = serde_json::to_string(&session).unwrap();
    assert!(!saved.contains("delegates"));
    assert!(!saved.contains("activity"));
    assert!(!saved.contains("local-private"));
}

fn example() -> Session {
    Session {
        kind: "claude-code".into(),
        sid: Some("12345678-0000-4000-a000-0123456789ab".into()),
        folder: PathBuf::new(),
        models: vec![],
    }
}

#[test]
fn resume_only_the_explicit_native_session() {
    let mut s = example();
    let server = Endpoints {
        hook: "http://127.0.0.1:1/watch".into(),
        mcp: "http://127.0.0.1:1/tools".into(),
    };
    for kind in ["claude-code", "codex"] {
        s.kind = kind.into();
        let args = launch::arguments(&s, &server).unwrap();
        assert_eq!(args.last(), s.sid.as_ref());
        assert!(!args.join(" ").contains(&server.mcp));
        assert!(!args.iter().any(|a| matches!(
            a.as_str(),
            "-p" | "--print" | "exec" | "--dangerously-skip-permissions"
        )));
        s.models.push("one".into());
        let args = launch::arguments(&s, &server).unwrap().join(" ");
        assert!(args.contains(&server.mcp));
        assert!(args.contains("spindle_delegate"));
        s.models.clear();
    }
    s.sid = Some("--latest".into());
    assert!(launch::arguments(&s, &server).is_err());
}

#[test]
fn fail_closed_for_unverified_cloud_allowance_and_reserved_codex() {
    for b in [
        json!({}),
        json!({"included":{"session":{"remaining_percent":100}}}),
        json!({"purchased":{"balance_usd":0}}),
        json!({"purchased":{"balance_usd":10},"included":{"session":{"remaining_percent":75}}}),
        json!({"purchased":{"balance_usd":0},"included":{"weekly":{"remaining_percent":0}}}),
    ] {
        assert!(check_balance(&b).is_err())
    }
    assert_eq!(check_balance(&json!({"included":{"session":{"remaining_percent":73},"weekly":{"remaining_percent":10}},"purchased":{"balance_usd":0}})).unwrap(),90.);
    let mut state = crate::state::State::default();
    state.household_reserve = 5;
    assert_eq!(
        account(&mut state, &[], "companion-policy", None, "").unwrap()["codex"],
        false
    );
    for bad in [
        "",
        "@other/a",
        "@openai/gpt",
        "@relay-device/ergo",
        "--tool x",
        "http://a/?secret=1",
    ] {
        assert!(!valid(bad));
    }
}

#[test]
fn worker_assignment_cannot_be_replayed_or_retargeted() {
    let (tx, _) = mpsc::sync_channel(1);
    let w = Worker {
        root: PathBuf::new(),
        models: Arc::new(vec!["one".into()]),
        events: tx,
        client: reqwest::Client::new(),
        jobs: Default::default(),
    };
    assert!(w.begin("two", "task").is_err());
    assert!(w.begin("one", "task").unwrap().is_none());
    assert!(w.begin("one", "task").is_err());
    w.jobs.lock().unwrap().get_mut("one").unwrap().1 = Some(Ok("already done".into()));
    assert_eq!(w.begin("one", "task").unwrap().unwrap(), "already done");
    assert!(w.begin("one", "second").is_err());
}

#[tokio::test]
async fn live_observer_and_single_tool_are_separate_and_private() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (tx, mut_rx) = mpsc::sync_channel(5);
    let urls = serve(dir.path(), vec!["one".into()], tx).await?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let event = json!({"hook_event_name":"PostToolUse","session_id":"s","tool_name":"Read","tool_response":"private","tool_input":{"key":"private"},"transcript_path":"private"});
    let result = client
        .post(&urls.hook)
        .json(&event)
        .send()
        .await?
        .json::<Value>()
        .await?;
    assert_eq!(result, json!({}));
    let saved = mut_rx.try_recv()?;
    assert_eq!(
        saved,
        json!({"event":"PostToolUse","session_id":"s","tool_name":"Read"})
    );
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    assert_eq!(
        client
            .post(&urls.mcp)
            .header("Origin", "https://outside.invalid")
            .json(&request)
            .send()
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    let list = client
        .post(&urls.mcp)
        .json(&request)
        .send()
        .await?
        .json::<Value>()
        .await?;
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(list["result"]["tools"][0]["name"], "spindle_delegate");
    let bad = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"spindle_delegate","arguments":{"model":"unapproved","task":"test"}}});
    assert_eq!(
        client
            .post(&urls.mcp)
            .json(&bad)
            .send()
            .await?
            .json::<Value>()
            .await?["result"]["isError"],
        true
    );
    let (tx, _) = mpsc::sync_channel(1);
    let empty = serve(dir.path(), vec![], tx).await?;
    assert_eq!(
        client
            .post(&empty.mcp)
            .json(&request)
            .send()
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    Ok(())
}
