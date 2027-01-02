use super::*;
mod custom_rules;
use serde_json::json;

fn strict() -> Settings {
    Settings {
        contact: true,
        health: true,
        replies: true,
        devices: true,
        fields: "Case ID, Label+1".into(),
        ..Default::default()
    }
}

#[test]
fn defaults_masking_and_unicode() -> Result<()> {
    let mut p: Settings = serde_json::from_value(json!({}))?;
    assert_eq!(p, Settings::default());
    assert_eq!(p.clean("🚀 SSN 999-12-3456"), "🚀 SSN <Redacted SSN>");
    p.ssn = Ssn::LastTwo;
    for input in ["SSN 999-12-3456", "SSN 999123456", "SSN 999‑12‑3456"] {
        assert_eq!(p.clean(input), "SSN ###-##-##56");
    }
    assert_eq!(
        p.clean("Password: 999-12-3456"),
        "Password: <Redacted sensitive data>"
    );
    assert_eq!(
        p.clean("Release 2026-11-27. Port 8188."),
        "Release 2026-11-27. Port 8188."
    );
    p.ssn = Ssn::Off;
    assert_eq!(p.clean("999-12-3456"), "999-12-3456");
    Ok(())
}

#[test]
fn redact_labelled_values_tokens_keys_and_contact() {
    let p = strict();
    for (s, secret) in [
        ("my password is ice cream", "cream"),
        ("Password:\r\n   dummy credential", "credential"),
        ("token Bearer abc.def-ghi_jkl", "def-ghi"),
        ("SERVICE_API_KEY=example-test", "example-test"),
        (r#"{"password":"secret data","public":42}"#, "secret data"),
        ("https://test:demo@host.invalid", "demo"),
        ("sk-abcdefghi0123456789", "abcdef"),
        (
            "-----BEGIN PRIVATE KEY-----\ndummy\n-----END PRIVATE KEY-----",
            "dummy",
        ),
        ("test@example.invalid", "example.invalid"),
        ("+1 (202) 555-0142", "0142"),
        ("4111 1111 1111 1111", "4111"),
        ("MRN: 12345", "12345"),
        ("Patient name: Example Person", "Person"),
        ("Diagnosis: example condition", "condition"),
        ("Case ID: 142", "142"),
        ("Label+1 = sensitive", "sensitive"),
        ("Host name: test-pc", "test-pc"),
        ("10.20.30.4", "10.20"),
        (r"C:\Users\Test\project", "Test"),
    ] {
        let safe = p.clean(s);
        assert!(!safe.contains(secret), "{s} -> {safe}");
        assert_eq!(p.clean(&safe), safe);
    }
    assert_eq!(p.clean("4111 1111 1111 1112"), "4111 1111 1111 1112");
    assert_eq!(
        p.clean(r#"{"password":"secret data","public":42}"#),
        r#"{"password":"<Redacted secret>","public":42}"#
    );
}

#[test]
fn reply_actions_are_never_rewritten_and_run() -> Result<()> {
    let mut p = strict();
    let action = r#"{"name":"write","args":{"path":"demo.txt","content":"SSN 999-12-3456"}}"#;
    assert!(crate::tools::extract(action).1.is_some());
    assert!(p.reply(Ok(action.into())).is_err());
    assert!(p.reply(Ok(action.replace("999", r"\u003999"))).is_err());
    let safe = r#"{"name":"read","args":{"path":"demo.txt"}}"#;
    assert_eq!(p.reply(Ok(safe.into()))?, safe);
    assert_eq!(p.reply(Ok("SSN 999-12-3456".into()))?, "SSN <Redacted SSN>");
    assert!(
        !p.reply(Err(anyhow::anyhow!("Password: synthetic")))
            .unwrap_err()
            .to_string()
            .contains("synthetic")
    );
    p.replies = false;
    assert_eq!(p.reply(Ok(action.into()))?, action);
    Ok(())
}

#[test]
fn mcp_limits_and_metadata_are_independent() -> Result<()> {
    let mut p = strict();
    let original = json!([{"title":"private","project":"secret-path","chat":2,"answer":"MRN: 42"}]);
    let mut safe = original.clone();
    p.mcp_response("chats", &mut safe)?;
    assert_eq!(
        safe,
        json!([{"chat":2,"answer":"MRN: <Redacted health data>"}])
    );
    assert!(p.mcp_request("projects", &mut json!({})).is_err());
    p.titles = true;
    let mut consent = original;
    p.mcp_response("chats", &mut consent)?;
    assert_eq!(consent[0]["title"], "private");
    assert!(p.mcp_request("projects", &mut json!({})).is_ok());
    let mut prompt = json!({"text":"Password: fake"});
    p.mcp_request("ask", &mut prompt)?;
    assert_eq!(prompt["text"], "Password: <Redacted secret>");
    p.mcp_history = false;
    for op in ["show", "file", "chats", "status", "send", "projects"] {
        assert!(p.mcp_request(op, &mut json!({})).is_err());
    }
    p.images_blocked = true;
    assert!(
        p.mcp_response("file", &mut json!({"base64":"abc"}))
            .is_err()
    );
    assert!(
        p.messages(&[Message::new("user", "hi").with_images(vec!["abc".into()])])
            .is_err()
    );
    Ok(())
}

#[test]
fn original_local_history_is_preserved_and_disabled_filters_pass_through() -> Result<()> {
    let mut p = strict();
    let input = vec![
        Message::new("user", "SSN 999-12-3456"),
        Message::new("tool", "Patient: example"),
    ];
    let output = p.messages(&input)?;
    assert!(!output[0].content.contains("999"));
    assert!(!output[1].content.contains("example"));
    assert!(input[0].content.contains("999"));
    p.outbound = false;
    assert!(matches!(p.messages(&input)?, Cow::Borrowed(_)));
    Ok(())
}
