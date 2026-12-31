use super::*;

fn line(role: &str, content: &str) -> Line {
    Line {
        role: role.into(),
        content: content.into(),
    }
}

fn sample() -> Session {
    Session {
        kind: "claude-code".into(),
        key: "one".into(),
        lines: Arc::new(vec![
            line(
                "user",
                r#"<wake reason="mention"><project><thread><message from="human" trigger="true">Explore &amp; report</message></thread></project></wake>"#,
            ),
            line("assistant", "Looking for issues"),
            line(
                "user",
                "<task-notification><status>Done</status></task-notification>",
            ),
            line("user", "<relay from=\"coordinator\">Extra data</relay>"),
            line(
                "user",
                "This session is being continued from a previous conversation: extra context",
            ),
            line("assistant", "Intermediate status"),
            line("user", "Second question"),
            line("assistant", "Answer **two**"),
        ]),
        delegates: Some(Arc::new(vec![Delegate {
            model: "Explore".into(),
            task: "Read only".into(),
            answer: "Found it".into(),
            failed: false,
            at: 2,
            native_agent: true,
        }])),
        activity: Arc::new(vec![ClaudeActivity {
            at: 6,
            tools: 10,
            posts: vec!["Published answer".into()],
        }]),
        ..Default::default()
    }
}

#[test]
fn notices_and_activity_follow_the_correct_prompt() {
    let row = sample();
    let items = turns(&row);
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0].request,
        Some(Content::Request("Explore & report".into()))
    );
    assert_eq!(items[0].notices.len(), 3);
    assert_eq!(items[0].agents, [0]);
    assert_eq!(items[0].activity, [0]);
    assert_eq!(items[1].start, 6);
    assert_eq!(items[1].replies, [7]);
    assert!(items[1].agents.is_empty());
    assert!(row.lines[0].content.starts_with("<wake"));
    assert_eq!(
        classify("<wake reason=\"mention\">Incomplete"),
        Content::Plain
    );
    assert_eq!(classify("<hello>my XML</hello>"), Content::Plain);
}
#[test]
fn expand_agent_without_replacing_the_conversation() {
    use crate::desktop::transcript_tests::visible_text;
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    let row = sample();
    let mut reading = Reading::default();
    let mut frame = |events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360., 1100.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| reading.show(ui, &row));
            },
        )
    };
    let mut out = frame(vec![]);
    for label in ["Subagents · 1", "Claude · Explore · Replied"] {
        let pos = visible_text(&out, label).expect("visible agent control");
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
        out = frame(vec![]);
    }
    assert!(visible_text(&out, "Found it").is_some());
    assert!(visible_text(&out, "Copy quote for parent").is_some());
    assert!(visible_text(&out, "Second question").is_some());
    assert!(visible_text(&out, "Intermediate status").is_none());
}

#[test]
fn renders_confirmed_replies_without_exposing_background_messages() {
    for width in [320., 1040.] {
        let ctx = egui::Context::default();
        let row = sample();
        let mut reading = Reading::default();
        let frame = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 1100.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    reading.show(ui, &row);
                    assert!(
                        ui.min_rect().width() <= width,
                        "overflow {:?}",
                        ui.min_rect()
                    );
                });
            },
        );
        let visible = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        for label in [
            "Explore & report",
            "Subagents",
            "Published answer",
            "Second question",
        ] {
            assert!(visible.contains(label), "missing {label} in {visible}");
        }
        for hidden in [
            "<wake",
            "<relay",
            "Intermediate status",
            "Extra data",
            "Found it",
        ] {
            assert!(!visible.contains(hidden));
        }
    }
}
