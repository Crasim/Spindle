use super::*;
use crate::trust::{self, Capability, Permit};
use serde_json::json;

fn sibling(root: &Path, title: &str, body: &str) -> Conversation {
    let mut c = Conversation::default();
    c.thread.project = Some(root.to_owned());
    c.thread.title = title.into();
    c.history = vec![
        Message::new("user", "Review the launch plan"),
        Message::new("assistant", body),
    ]
    .into();
    c
}

fn project(root: &Path, level: &str) -> Engine {
    let mut e = tests::fixture(root);
    let state = &mut e.state;
    state.preferences.privacy.titles = true;
    state.chat_id = 1;
    state.serial = 100;
    state.thread.project = Some(root.to_owned());
    state.tuning.entry("one".into()).or_default().trust_level = Some(level.into());
    state.tuning.entry("two".into()).or_default().trust_level = Some("low".into());
    let mut a = sibling(root, "Harbor lighting", "Harbor lantern dawn project ALPHA");
    for _ in 0..9 {
        a.history
            .push(Message::new("assistant", "Harbor lantern timing"));
    }
    state.chats.insert(2, a);
    state.chats.insert(
        3,
        sibling(root, "Festival lights", "Harbor lantern at sunset BETA"),
    );
    state.chats.insert(
        4,
        sibling(&root.join("Elsewhere"), "Outside", "Harbor lantern PRIVATE"),
    );
    let mut secret = sibling(root, "Another Bobbin", "Harbor lantern PRIVATE");
    secret.thread.section = "Bobbin runs".into();
    state.chats.insert(5, secret);
    let mut hidden = sibling(root, "", "Harbor lantern PRIVATE");
    hidden.thread.tool_results.insert(1);
    hidden.history[0].content = "Harbor lantern PRIVATE".into();
    hidden.thread.tool_results.insert(0);
    hidden
        .history
        .push(Message::new("assistant", "Harbor lantern PRIVATE"));
    hidden.thread.turns.entry(2).or_default().failed = true;
    hidden
        .history
        .push(Message::new("system", "Harbor lantern PRIVATE"));
    hidden
        .history
        .push(Message::new("user", "Harbor lantern public"));
    state.chats.insert(6, hidden);
    e
}

fn call(e: &mut Engine, args: serde_json::Value) -> Result<()> {
    let answer = json!({"name":"project_chats","args":args}).to_string();
    finish_turn(&mut e.state, answer, Turn::default(), Some(&e.root))?;
    Ok(())
}

fn input(e: &Engine) -> Result<String> {
    let task = e.state.queue.front().context("no followup")?;
    Ok(request(&e.state, task)?.1[1].content.clone())
}

#[tokio::test]
async fn privacy_custom_rules_apply_to_the_actual_model_input() -> Result<()> {
    use crate::privacy::custom::{Action, CustomRule, Match, Scope};
    let tmp = tempfile::tempdir()?;
    let mut e = project(tmp.path(), "full");
    let settings = &mut e.state.preferences.privacy;
    settings.replies = true;
    settings.rules = vec![
        CustomRule {
            scope: Scope::Project(tmp.path().to_owned()),
            value: "Night Heron".into(),
            action: Action::Substitute,
            alias: "Project Alpha".into(),
            restore_id: Some(45),
            ..Default::default()
        },
        CustomRule {
            scope: Scope::Provider("ollama".into()),
            kind: Match::PersonalFaith,
            ..Default::default()
        },
    ];
    let obs = Observation {
        privacy: crate::privacy::for_chat(&e.state, 1, "one"),
        ..Default::default()
    };
    let input = [
        Message::new("system", "Plan Night Heron"),
        Message::new("user", "I practice Buddhism. Review NIGHT HERON."),
        Message::new("assistant", "Night Heron"),
        Message::new("tool", "Night Heron. My religion is Judaism."),
    ];
    TEST_MODEL.set(Some(|_, msgs, _| {
        assert_eq!(msgs.len(), 4);
        for m in msgs {
            assert!(m.content.contains("Project Alpha"));
            assert!(!m.content.to_lowercase().contains("heron"));
        }
        assert_eq!(
            msgs[1].content,
            "<Redacted religion>. Review Project Alpha."
        );
        assert_eq!(msgs[3].content, "Project Alpha. My <Redacted religion>.");
        Ok("Project Alpha. I practice Buddhism.".into())
    }));
    let (obs, reply) = model_reply(&Ollama::new()?, "one", None, &input, 100, obs).await;
    TEST_MODEL.set(None);
    let reply = reply?;
    assert_eq!(reply, "Project Alpha. <Redacted religion>.");
    assert_eq!(
        obs.privacy
            .local_display(&obs.privacy_aliases, &reply)
            .as_deref(),
        Some("Night Heron. <Redacted religion>.")
    );
    assert_eq!(input[2].content, "Night Heron");
    Ok(())
}

#[tokio::test]
async fn privacy_provider_boundary_filters_all_roles_and_checks_complete_response() -> Result<()> {
    let api = Ollama::new()?;
    let original = [
        Message::new("system", "Password: synthetic"),
        Message::new("user", "SSN 999-12-3456"),
        Message::new("assistant", "Email test@example.invalid"),
        Message::new("tool", "MRN: synthetic"),
    ];
    let mut obs = Observation::default();
    obs.privacy.replies = true;
    obs.privacy.health = true;
    obs.privacy.contact = true;
    TEST_MODEL.set(Some(|_, msgs, _| {
        assert_eq!(msgs.len(), 4);
        for m in msgs {
            assert!(m.content.contains("<Redacted"));
        }
        Ok("Password: fake response".into())
    }));
    let (_, answer) = model_reply(&api, "one", None, &original, 100, obs).await;
    TEST_MODEL.set(None);
    assert_eq!(answer?, "Password: <Redacted secret>");
    assert!(original[1].content.contains("999-12"));
    Ok(())
}

#[test]
fn privacy_titles_require_separate_consent_even_on_full() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = project(tmp.path(), "full");
    e.state.preferences.privacy = Default::default();
    e.enqueue(
        "Where did we discuss the harbor lantern?",
        Mode::Chat,
        String::new(),
    )?;
    let (_, msgs) = request(&e.state, &e.state.queue[0])?;
    assert!(msgs[1].content.contains("chat #3"));
    assert!(!msgs[1].content.contains("Festival lights"));
    call(&mut e, json!({"chat":3,"message":2}))?;
    let result = input(&e)?;
    assert!(result.contains("BETA") && !result.contains("Festival lights"));
    assert_eq!(e.state.chats[&3].thread.title, "Festival lights");
    Ok(())
}

#[test]
fn project_chat_explicit_limits_suppress_implicit_and_requested_history() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for prefix in [
        "Use only this chat.",
        "No other conversations.",
        "@files-only",
        "No tools.",
    ] {
        let mut e = project(tmp.path(), "full");
        let prompt = format!("{prefix} What did we decide about the harbor lantern?");
        e.enqueue(&prompt, Mode::Chat, String::new())?;
        let (_, messages) = request(&e.state, &e.state.queue[0])?;
        assert!(
            !messages[0]
                .offered_tools()
                .iter()
                .any(|f| f["function"]["name"] == "project_chats"),
            "{prefix}"
        );
        assert!(!messages[1].content.contains("BETA"), "{prefix}");
        call(&mut e, json!({"chat":3,"message":2}))?;
        assert!(!input(&e)?.contains("BETA"), "{prefix}");
        assert!(e.state.queue[0].continuation.project_lookup.is_none());
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn project_chat_search_leaves_long_threads_paged_and_denied_reads_at_zero() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = project(tmp.path(), "high");
    let history = &mut e.state.chats.get_mut(&2).unwrap().history;
    for i in 0..4096 {
        history.push(Message::new("assistant", format!("Beacon maintenance {i}")));
    }
    let (store, _) = Store::open_directory(tmp.path())?;
    store.save(&e.state)?;
    drop(store);
    let (_store, state) = Store::open_directory(tmp.path())?;
    let first = &state.chats[&2].history[0];
    let start = first.pages_read();
    assert!(crate::project_history::access(&state, 1, "two", None).is_none());
    assert_eq!(start, first.pages_read());
    let access = crate::project_history::access(&state, 1, "one", None).unwrap();
    assert!(access.related("missing unrelated data").is_none());
    let scanned = first.pages_read();
    assert!(scanned > start);
    assert_eq!(first.content, "Review the launch plan");
    assert_eq!(
        first.pages_read(),
        scanned + 1,
        "scan should not pin the first page"
    );
    let found = access.related("harbor lantern").unwrap();
    assert!(found.contains("Harbor lighting") && found.contains("Festival lights"));
    assert!(found.len() < 2300);
    Ok(())
}

#[test]
fn project_chat_tools_and_automatic_quotes_use_the_same_grant() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for level in ["untrusted", "observer", "low", "medium", "high", "full"] {
        let mut e = project(tmp.path(), level);
        let allowed = matches!(level, "high" | "full");
        e.enqueue(
            "Where did we discuss the harbor lantern?",
            Mode::Chat,
            String::new(),
        )?;
        let (_, msgs) = request(&e.state, &e.state.queue[0])?;
        assert_eq!(
            msgs[0]
                .offered_tools()
                .iter()
                .any(|f| f["function"]["name"] == "project_chats"),
            allowed,
            "{level}"
        );
        assert_eq!(
            msgs[1].content.contains("Festival lights"),
            allowed,
            "{level}"
        );
        assert!(!msgs[1].content.contains("PRIVATE"));
        call(&mut e, json!({"chat":3,"message":2}))?;
        assert!(e.state.requests.is_empty());
        assert!(!e.state.queue[0].text.contains("BETA"));
        assert_eq!(input(&e)?.contains("BETA"), allowed, "{level}");
        if !allowed {
            assert!(!input(&e)?.contains("Festival lights"));
        }
    }
    Ok(())
}

#[test]
fn project_chat_rechecks_fallback_parent_scope_and_permission_before_reading() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = project(tmp.path(), "high");
    e.enqueue("What is the timing?", Mode::Conversation, String::new())?;
    call(&mut e, json!({"query":"harbor lantern"}))?;
    assert!(input(&e)?.contains("Festival lights"));
    assert!(matches!(e.state.queue[0].mode, Mode::Conversation));
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    assert!(input(&e)?.contains("Festival lights"));
    e.state.queue[0].actual = Some("two".into());
    assert!(!input(&e)?.contains("BETA"));
    e.state.queue[0].actual = None;
    e.state.queue[0].parent_model = Some("two".into());
    assert!(!input(&e)?.contains("BETA"));
    e.state.queue[0].parent_model = None;
    e.state.thread.project = Some(tmp.path().join("Elsewhere"));
    assert!(!input(&e)?.contains("PRIVATE"));
    e.state.thread.project = Some(tmp.path().to_owned());
    let mut rule = trust::ProjectRule::default();
    rule.at_most = Some("medium".into());
    e.state
        .preferences
        .project_trust
        .insert(tmp.path().into(), rule);
    assert!(!input(&e)?.contains("BETA"));
    e.state.preferences.project_trust.clear();
    let mut high = trust::find(&[], "high");
    high.permits.insert(Capability::ProjectChats, Permit::Deny);
    e.state.preferences.trust_levels.push(high);
    assert!(!input(&e)?.contains("BETA"));
    Ok(())
}

#[test]
fn project_chat_clarification_uses_distinct_threads_and_leaves_them_untouched() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = project(tmp.path(), "full");
    e.enqueue("Can we move that to 5?", Mode::Chat, String::new())?;
    call(&mut e, json!({"query":"lantern"}))?;
    let matches = input(&e)?;
    assert_eq!(matches.matches("Harbor lighting (chat #2").count(), 1);
    assert!(matches.contains("Festival lights (chat #3"));
    assert!(!matches.contains("PRIVATE"));
    call(&mut e, json!({"chat":2,"message":2}))?;
    let nearby = input(&e)?;
    assert!(nearby.contains("ALPHA") && nearby.contains("Review the launch plan"));
    assert!(!nearby.contains("BETA"));
    let ask = json!({"name":"ask_user","args":{"question":"Which lighting plan?","choices":["This chat","Harbor lighting (#2)","Festival lights (#3)"]}});
    finish_turn(
        &mut e.state,
        ask.to_string(),
        Turn::default(),
        Some(tmp.path()),
    )?;
    assert_eq!(e.state.thread.questions.len(), 1);
    let id = e.state.thread.questions[0].id;
    e.answer_in(1, id, json!(2), None)?;
    assert!(e.state.queue.iter().any(|q| q.origin == Some(1)
        && (q.text.contains("Festival lights")
            || q.steering.iter().any(|s| s.contains("Festival lights")))));
    assert_eq!(e.state.chat_id, 1);
    assert_eq!(e.state.chats[&2].history.len(), 11);
    assert_eq!(e.state.chats[&3].history.len(), 2);
    Ok(())
}

#[test]
fn project_chat_guesses_do_not_disclose_hidden_siblings_or_raw_tools() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for args in [
        json!({"chat":1}),
        json!({"chat":4}),
        json!({"chat":5}),
        json!({"chat":6,"message":2}),
        json!({"chat":12345}),
        json!({"chat":3,"message":99999}),
    ] {
        let mut e = project(tmp.path(), "full");
        e.enqueue("Which plan?", Mode::Chat, String::new())?;
        call(&mut e, args)?;
        let text = input(&e)?;
        assert!(
            text.contains("No readable match") && !text.contains("PRIVATE"),
            "{text}"
        );
    }
    let mut e = project(tmp.path(), "full");
    e.enqueue("Which plan?", Mode::Chat, String::new())?;
    call(&mut e, json!({"chat":6,"message":5}))?;
    let text = input(&e)?;
    assert!(text.contains("lantern public") && !text.contains("PRIVATE"));
    for key in ["path", "device", "project", "include_private"] {
        let bad = json!({"name":"project_chats","args":{(key):"another"}}).to_string();
        assert!(crate::tools::extract(&bad).1.unwrap().is_err(), "{bad}");
    }
    Ok(())
}
