use super::*;

#[cfg(not(target_os = "android"))]
#[tokio::test]
#[ignore = "Requires connected_roundtrip.py handoff in a synthetic CLI home"]
async fn isolated_native_handoff() -> Result<()> {
    let home = std::path::PathBuf::from(std::env::var("SPINDLE_TEST_LIBRARY")?);
    ensure!(home.is_absolute() && home.join("test-only").is_file());
    for key in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "HOME"] {
        ensure!(std::path::PathBuf::from(std::env::var(key)?) == home);
    }
    for key in ["OPENAI_BASE_URL", "ANTHROPIC_BASE_URL"] {
        ensure!(std::env::var(key)?.starts_with("http://127.0.0.1:"));
    }
    let mut state = State::default();
    let mut c = Controller::default();
    let lib = &mut state.libraries;
    for kind in ["codex", "claude-code"] {
        lib.enabled.insert(kind.into());
        lib.connected_send.insert(kind.into());
    }
    let book = reader::scan(lib, "", true).await?;
    ensure!(
        book.entries.len() == 2,
        "Expected exactly two disposable native sessions"
    );
    let lookup = |kind: &str| {
        book.entries
            .values()
            .find(|s| s.kind == kind)
            .unwrap()
            .key
            .clone()
    };
    let a = lookup("codex");
    let b = lookup("claude-code");
    lib.index = Arc::new(book);
    for (from, to, prompt) in [(&a, &b, "LANTERN_SECOND"), (&b, &a, "LANTERN_THIRD")] {
        c.apply(&mut state, Action::Open(from.clone()), &[])?;
        c.apply(&mut state, Action::Inspect(Some(to.clone())), &[])?;
        state.libraries.index = Arc::new(reader::scan(&state.libraries, from, true).await?);
        let (preview, _) = prepare(&state, Origin::Native(from.clone()), to, false)?;
        if from == &b {
            ensure!(
                !preview.context.contains("DESTINATION_ONLY")
                    && !preview.context.contains("LANTERN_FIRST")
                    && preview.context.contains("LANTERN_SECOND")
                    && preview.context.contains("LANTERN_REPLY_TWO"),
                "The return transfer was not incremental"
            );
        } else {
            ensure!(preview.context.contains("LANTERN_FIRST"));
        }
        c.apply(&mut state, Action::Handoff(preview, prompt.into()), &[])?;
        let result = c.wait().await;
        c.finish(&mut state, result);
        ensure!(
            matches!(&state.libraries.feedback,Some((k,true,_)) if k==to),
            "{:?}",
            state.libraries.feedback
        );
    }
    ensure!(state.libraries.handoffs.len() == 2);
    Ok(())
}

fn msg(role: &str, content: &str) -> Line {
    Line {
        role: role.into(),
        content: content.into(),
    }
}
fn fixture() -> State {
    let mut s = State::default();
    for (key, kind) in [("a", "claude-code"), ("b", "opencode"), ("c", "codex")] {
        s.libraries.enabled.insert(kind.into());
        s.libraries.connected_send.insert(kind.into());
        Arc::get_mut(&mut s.libraries.index)
            .unwrap()
            .entries
            .insert(
                key.into(),
                Session {
                    key: key.into(),
                    kind: kind.into(),
                    sid: format!("private-{key}"),
                    revision: "r1".into(),
                    folder: "not-in-prompt".into(),
                    lines: Arc::new(vec![
                        msg("user", &format!("original {key}")),
                        msg("assistant", "result"),
                    ]),
                    ..Default::default()
                },
            );
    }
    s
}
fn entry<'a>(s: &'a mut State, k: &str) -> &'a mut Session {
    Arc::get_mut(&mut s.libraries.index)
        .unwrap()
        .entries
        .get_mut(k)
        .unwrap()
}

#[cfg(not(target_os = "android"))]
#[test]
fn returns_only_intervening_turns_after_verified_delivery() -> Result<()> {
    let mut s = fixture();
    let from = Origin::Native("a".into());
    let (p, _) = prepare(&s, from.clone(), "b", false)?;
    assert!(p.context.contains("original a"));
    let (action, receipt) = p.validate(&s, "check the build")?;
    let Action::Send(_, _, payload) = action else {
        panic!()
    };
    assert!(!payload.contains("private-") && !payload.contains("not-in-prompt"));
    let before = entry(&mut s, "b").clone();
    let mut after = before.clone();
    Arc::make_mut(&mut after.lines).push(msg("user", &payload));
    assert!(!native::matches_reply(&before, &after, &payload));
    assert!(s.libraries.handoffs.is_empty());
    Arc::make_mut(&mut after.lines).push(msg("assistant", "tests passed"));
    after.revision = "r2".into();
    assert!(native::matches_reply(&before, &after, &payload));
    *entry(&mut s, "b") = after.clone();
    receipt.confirm(&mut s.libraries, &after);
    let saved = serde_json::to_string(&s.libraries)?;
    assert!(!saved.contains("original a") && !saved.contains("tests passed"));
    s.libraries.handoffs = serde_json::from_str::<Library>(&saved)?.handoffs;
    assert!(prepare(&s, from.clone(), "b", false)?.0.context.is_empty());
    let back = prepare(&s, Origin::Native("b".into()), "a", false)?.0;
    assert!(back.context.contains("check the build") && back.context.contains("tests passed"));
    assert!(!back.context.contains("original a") && !back.context.contains("original b"));
    Arc::make_mut(&mut entry(&mut s, "a").lines).push(msg("user", "new item"));
    let delta = prepare(&s, from.clone(), "b", false)?.0;
    assert!(!delta.context.contains("original a") && delta.context.contains("new item"));
    assert!(
        prepare(&s, from.clone(), "b", true)?
            .0
            .context
            .contains("original a")
    );
    Arc::make_mut(&mut entry(&mut s, "b").lines)[0].content = "rewritten".into();
    assert!(delta.validate(&s, "go").is_err());
    assert!(
        prepare(&s, from.clone(), "b", false)?
            .0
            .context
            .contains("original a")
    );
    Ok(())
}
#[cfg(not(target_os = "android"))]
#[test]
fn source_edits_grants_and_account_protections_are_rechecked() -> Result<()> {
    let mut s = fixture();
    let from = Origin::Native("a".into());
    let (preview, _) = prepare(&s, from.clone(), "b", false)?;
    entry(&mut s, "a").revision = "changed".into();
    assert!(preview.validate(&s, "continue").is_err());
    let (p, _) = prepare(&s, from.clone(), "b", false)?;
    s.libraries.connected_send.remove("opencode");
    assert!(p.validate(&s, "continue").is_err());
    s.household_reserve = 15;
    assert!(prepare(&s, from.clone(), "c", false).is_err());
    assert!(prepare(&s, from, "a", false).is_err());
    Ok(())
}
#[cfg(not(target_os = "android"))]
#[test]
fn branch_handoff_uses_summary_and_new_text_without_tool_or_image_payloads() -> Result<()> {
    use crate::ollama::Message;
    let mut s = fixture();
    s.history.push(Message::new("user", "old prompt"));
    s.history.push(Message::new("assistant", "old result"));
    s.thread.summary = Some(crate::compaction::Summary {
        covered: 2,
        text: "chosen facts".into(),
    });
    s.history.push(Message::new("user", "private tool output"));
    s.thread.tool_results.insert(2);
    s.history
        .push(Message::new("assistant", "after summary").with_images(vec!["image bytes".into()]));
    let (p, _) = prepare(&s, Origin::Chat(s.chat_id), "b", false)?;
    assert!(p.context.contains("chosen facts") && p.context.contains("after summary"));
    for hidden in ["old result", "private tool output", "image bytes"] {
        assert!(!p.context.contains(hidden));
    }
    s.history.push(Message::new("user", "late edit"));
    assert!(p.validate(&s, "continue").is_err());
    Ok(())
}
#[test]
fn huge_unicode_transfer_is_bounded_and_marked() {
    let big = format!("first{}last", "🧪".repeat(36000));
    let (body, info) = bounded(&[("user", "old"), ("assistant", &big)], None, 0);
    assert!(body.len() <= CONTEXT_BYTES && body.contains("first") && body.contains("last"));
    assert!(info.contains("omitted") && info.contains("partial"));
}

#[cfg(not(target_os = "android"))]
#[test]
fn consecutive_transfers_preserve_all_unreturned_replies() -> Result<()> {
    let mut s = fixture();
    for reply in ["first response", "second response"] {
        let (p, receipt) = prepare(&s, Origin::Native("a".into()), "b", false)?;
        let mut dest = entry(&mut s, "b").clone();
        Arc::make_mut(&mut dest.lines).extend([
            msg("user", &p.payload("continue")?),
            msg("assistant", reply),
        ]);
        *entry(&mut s, "b") = dest.clone();
        receipt.confirm(&mut s.libraries, &dest);
        Arc::make_mut(&mut entry(&mut s, "a").lines).push(msg("user", "another change"));
    }
    let (p, _) = prepare(&s, Origin::Native("b".into()), "a", false)?;
    assert!(p.context.contains("first response") && p.context.contains("second response"));
    assert!(!p.context.contains("original b"));
    Ok(())
}
