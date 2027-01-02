use super::*;
use crate::privacy::custom::{self, Action, CustomRule, Match, Scope};

fn codename() -> CustomRule {
    CustomRule {
        value: "Night Heron".into(),
        action: Action::Substitute,
        alias: "Project Alpha".into(),
        restore_id: Some(17),
        ..Default::default()
    }
}
fn policy() -> Settings {
    Settings {
        replies: true,
        rules: vec![
            codename(),
            CustomRule {
                kind: Match::PersonalFaith,
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

#[test]
fn codename_persists_and_is_reversible_only_for_an_affected_reply() -> Result<()> {
    let p: Settings = serde_json::from_str(&serde_json::to_string(&policy())?)?;
    let before = [Message::new(
        "user",
        "Night Heron, NIGHT HERON and night heron.",
    )];
    let after = p.messages(&before)?;
    assert_eq!(
        after[0].content,
        "Project Alpha, Project Alpha and Project Alpha."
    );
    let ids = p.applied_aliases(&before, &after);
    assert_eq!(ids, vec![17]);
    let reply = p.reply(Ok("Project Alpha: start tomorrow.".into()))?;
    assert_eq!(
        p.local_display(&ids, &reply).as_deref(),
        Some("Night Heron: start tomorrow.")
    );
    assert_eq!(reply, "Project Alpha: start tomorrow.");
    assert!(p.local_display(&[], &reply).is_none());
    assert!(p.local_display(&[99], &reply).is_none());
    assert!(p.local_display(&ids, "Project Alphabet").is_none());
    assert!(p.applied_aliases(&after, &after).is_empty());
    assert_eq!(
        before[0].content,
        "Night Heron, NIGHT HERON and night heron."
    );
    Ok(())
}

#[test]
fn personal_faith_vs_religious_terms() {
    let mut p = policy();
    for (text, hidden) in [
        ("I practice Buddhism. Keep this deadline.", "Buddhism"),
        (
            "I attend services at the synagogue on Saturdays.",
            "synagogue",
        ),
        ("I'm a Catholic.", "Catholic"),
        ("I’m an atheist.", "atheist"),
        ("Her faith is Jewish.", "Jewish"),
        ("Religion: Islam", "Islam"),
        ("My religion is Sikhism.", "Sikhism"),
        ("They are Muslim.", "Muslim"),
        ("I believe in God.", "God"),
        ("I identify as Hindu.", "Hindu"),
        ("She identifies as a Buddhist.", "Buddhist"),
        ("I converted to Judaism.", "Judaism"),
        ("He goes to church on Sundays.", "church"),
        ("I am a Roman Catholic.", "Catholic"),
    ] {
        let output = p.clean(text);
        assert!(
            !output.contains(hidden) && output.contains("<Redacted religion>"),
            "{text} => {output}"
        );
    }
    for text in [
        "The old parish church has a stained-glass window.",
        "I have faith in the build.",
        "We study Buddhist architecture.",
        "I am writing about Islam.",
        "Meet at Temple Street.",
    ] {
        assert_eq!(p.clean(text), text);
    }
    p.rules[1].kind = Match::ReligiousTopic;
    assert_eq!(
        p.clean("Buddhist architecture and a church."),
        "<Redacted religion> architecture and a <Redacted religion>."
    );
    assert_eq!(
        p.clean("Read a history of Judaism."),
        "Read a history of <Redacted religion>."
    );
    assert_eq!(
        Settings::default().clean("I practice Buddhism."),
        "I practice Buddhism."
    );
}

#[test]
fn more_categories_unicode_mask_patterns_overlaps_and_secrets() -> Result<()> {
    let mut p = policy();
    p.rules.extend([
        CustomRule {
            kind: Match::PoliticalAffiliation,
            ..Default::default()
        },
        CustomRule {
            kind: Match::HealthDisclosure,
            ..Default::default()
        },
        CustomRule {
            kind: Match::Pattern,
            value: r"\bOPS-\d{5}\b".into(),
            action: Action::Mask,
            ..Default::default()
        },
        CustomRule {
            value: "Étoile 青".into(),
            action: Action::Mask,
            ..Default::default()
        },
    ]);
    custom::validate(&p.rules)?;
    assert_eq!(
        p.clean("I voted for Example. I was diagnosed with example illness."),
        "<Redacted political affiliation>. <Redacted health data>."
    );
    assert_eq!(p.clean("OPS-12345 · étoile 青"), "O******** · é***** *");
    assert_eq!(
        p.clean("Password: Night Heron"),
        "Password: <Redacted sensitive data>"
    );
    p.rules.push(CustomRule {
        value: "Heron launch".into(),
        action: Action::Mask,
        ..Default::default()
    });
    assert_eq!(p.clean("Night Heron launch!"), "<Redacted sensitive data>!");
    p.rules[0].action = Action::Mask;
    assert_eq!(p.clean("Night Heron"), "N**** H****");
    Ok(())
}

#[test]
fn invalid_rules_fail_closed_and_block_prevents_transmission() -> Result<()> {
    let mut p = policy();
    let messages = [Message::new("tool", "Night Heron")];
    p.rules[0].action = Action::Block;
    assert!(p.messages(&messages).is_err());
    assert!(p.reply(Ok("Night Heron".into())).is_err());
    assert!(
        p.mcp_response("show", &mut json!({"text":"Night Heron"}))
            .is_err()
    );
    p.rules[0].enabled = false;
    assert_eq!(p.messages(&messages)?[0].content, "Night Heron");
    for value in ["[", ".*", "x{9999999}"] {
        p.rules[0] = CustomRule {
            kind: Match::Pattern,
            value: value.into(),
            ..Default::default()
        };
        assert!(custom::validate(&p.rules).is_err());
        assert!(p.messages(&messages).is_err());
        assert!(p.reply(Ok("not a match".into())).is_err());
    }
    for alias in ["", "Night Heron X", "999-12-3456", "tool()"] {
        p.rules[0] = CustomRule {
            alias: alias.into(),
            ..codename()
        };
        assert!(custom::validate(&p.rules).is_err());
    }
    p.rules = vec![codename(); custom::LIMIT + 1];
    assert!(custom::validate(&p.rules).is_err());
    Ok(())
}

#[test]
fn scope_is_rechecked_and_unknown_clients_are_protected() {
    use std::path::Path;
    let mut p = policy();
    for scope in [
        Scope::Chat(5),
        Scope::Project("A".into()),
        Scope::Provider("local".into()),
    ] {
        p.rules[0].scope = scope;
        assert_eq!(
            p.scoped(Some(5), Some(Path::new("A")), Some("local"))
                .clean("Night Heron"),
            "Project Alpha"
        );
        assert_eq!(
            p.scoped(Some(6), Some(Path::new("B")), Some("other"))
                .clean("Night Heron"),
            "Night Heron"
        );
        assert_eq!(
            p.scoped(None, None, None).clean("Night Heron"),
            "Project Alpha"
        );
    }
}

#[test]
fn streaming_tools_and_mcp_do_not_reveal_or_execute_private_text() -> Result<()> {
    let mut p = policy();
    let mut packet = json!({"title":"hidden","messages":["Night Heron","I practice Buddhism."]});
    p.mcp_response("show", &mut packet)?;
    assert_eq!(
        packet,
        json!({"messages":["Project Alpha","<Redacted religion>."]})
    );
    let action = r#"{"name":"write","args":{"path":"demo.txt","content":"Night\u0020Heron"}}"#;
    assert!(p.reply(Ok(action.into())).is_err());
    let alias_action = r#"{"name":"write","args":{"path":"demo.txt","content":"Project Alpha"}}"#;
    assert_eq!(p.reply(Ok(alias_action.into()))?, alias_action);
    assert_eq!(p.checked_prefix("Night Heron.\nI practice Bud"), "");
    p.rules.pop();
    assert_eq!(p.checked_prefix("Ready.\nNight He"), "Ready.\n");
    assert_eq!(
        p.checked_prefix("Ready.\nNight Heron\n"),
        "Ready.\nProject Alpha\n"
    );
    p.rules[0].action = Action::Block;
    assert_eq!(p.checked_prefix("Ready.\n"), "");
    p.outbound = false;
    let m = [Message::new("user", "Night Heron")];
    assert_eq!(p.messages(&m)?[0].content, "Night Heron");
    assert!(p.reply(Ok("Night Heron".into())).is_err());
    Ok(())
}

#[test]
fn nano_name_detection_does_not_discard_a_complete_codename_alias() {
    let mut p = policy();
    p.local = true;
    assert_eq!(p.clean("Codename: Night Heron"), "Codename: Project Alpha");
}
