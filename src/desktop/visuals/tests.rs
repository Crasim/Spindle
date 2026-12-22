use super::*;
use crate::desktop::{chat_selection::ChatText, reader::Markdown};

const DOC: &str = include_str!("../../../docs/inline-visuals.md");

fn examples() -> Vec<String> {
    DOC.split("```")
        .skip(1)
        .step_by(2)
        .map(|s| format!("```{s}```"))
        .collect()
}

#[test]
fn inline_visual_examples_parse_render_and_fit_both_layouts() {
    let examples = examples();
    assert_eq!(examples.len(), 7);
    for example in &examples {
        let (info, body) = example.trim_matches('`').split_once('\n').unwrap();
        assert!(Visual::parse(info, body).is_some(), "{info}: {body}");
        assert!(crate::tools::extract(example).1.is_none());
        assert_eq!(
            crate::artifacts::streaming_text("Show it inline", example).as_ref(),
            example
        );
    }
    for (width, light) in [(320., false), (780., true)] {
        let ctx = egui::Context::default();
        apply_style(&ctx, light, 16);
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 8200.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let column = ui.available_width();
                    let start = ui.cursor().top();
                    reader::markdown(ui, &examples.join("\n\n"), true);
                    assert!(
                        ui.min_rect().width() <= column + 1.,
                        "{} exceeded {}",
                        ui.min_rect().width(),
                        column
                    );
                    assert!(ui.cursor().top() - start > 1000.);
                });
            },
        );
        assert!(
            !ctx.tessellate(output.shapes, output.pixels_per_point)
                .is_empty()
        );
    }
    crate::widgets::set_light(false);
}

#[test]
fn inline_visual_rejects_bad_data_and_external_resources() {
    let fake = "```spindle-visual\n{\"name\":\"list\",\"args\":{}}\n```";
    assert!(crate::tools::extract(fake).1.is_none());
    assert!(
        crate::artifacts::streaming_text("", fake.trim_end_matches('`'))
            .contains("Preparing visual")
    );
    for bad in [
        r#"{"title":"broken","chart":"bar","labels":["A","B"],"series":[{"name":"X","values":[2]}]}"#,
        r#"{"title":"broken","chart":"pie","labels":["A"],"series":[{"name":"X","values":[-1]}]}"#,
        r#"{"title":"broken","chart":"line","labels":["A","B"],"series":[{"name":"X","values":[1e70,2]}]}"#,
        r#"{"title":"broken","meters":[["Not a percent",120]]}"#,
        r#"{"title":"broken","flow":[[]]}"#,
        r#"{"title":"broken","gallery":[{"image":"https://example.com/p.png"}]}"#,
        r#"{"title":"broken","gallery":[{"image":"../p.png"}]}"#,
        r#"{"title":"broken","gallery":[{"image":"..%2Fp.png"}]}"#,
    ] {
        assert!(Visual::parse("spindle-visual", bad).is_none(), "{bad}");
    }
    for bad in [
        "<script/>",
        "<image href='file:///secret'/>",
        "<rect width='1' height='1' onclick='x'/>",
        "<circle r='Infinity'/>",
        "<line x2='NaN'/>",
        "<use href='#x'/>",
        "<text style='x'>x</text>",
    ] {
        let src = format!("<svg viewBox='0 0 60 60'><circle r='4'/>{bad}</svg>");
        assert!(Visual::parse("svg", &src).is_none(), "{src}");
    }
    assert!(Visual::parse("svg", &" ".repeat(60_000)).is_none());
}

#[test]
fn inline_visual_chart_handles_negative_and_constant_data() {
    for (kind, values) in [
        ("bar", "[-15,10]"),
        ("line", "[7,7]"),
        ("scatter", "[-1,-2]"),
        ("pie", "[1,2]"),
    ] {
        let block = format!(
            r#"{{"title":"Q","chart":"{kind}","labels":["2","3"],"series":[{{"name":"R","values":{values}}}]}}"#
        );
        let v = Visual::parse("spindle-visual", &block).unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                v.show(ui, None, &Default::default());
            });
        });
    }
}

#[test]
fn inline_visual_images_use_prior_receipts_and_open_in_place() {
    let ctx = egui::Context::default();
    apply_style(&ctx, false, 16);
    let mut thread = crate::state::ThreadInfo::default();
    thread.turns.entry(1).or_default().files = vec!["known.png".into()];
    thread.turns.entry(4).or_default().files = vec!["future.png".into()];
    let content = "Before\n\n![Sunset](artifacts/known.png)\n\nAfter\n\n![Not yet](future.png)\n\n![Blocked](https://example.com/remote.jpg)";
    let mut textures = Textures::default();
    let mut at = None;
    let mut opened = false;
    let mut first = true;
    let mut frame = |events| {
        let output = ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 960.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let state = crate::state::State {
                        thread: thread.clone(),
                        ..Default::default()
                    };
                    let mut md = Markdown::reply(ui, content, &[], &state, 3);
                    let mut missing = BTreeSet::new();
                    if let Some(reader::CodeAction::OpenFile(name)) =
                        md.show_reply(ui, true, &mut ChatText::default(), &textures, &mut missing)
                    {
                        assert_eq!(name, "known.png");
                        opened = true;
                    }
                    if first {
                        assert_eq!(missing, BTreeSet::from(["known.png".to_string()]));
                        textures.insert(
                            "known.png".into(),
                            Some(ctx.load_texture(
                                "sunset",
                                egui::ColorImage::new([200, 100], Color::BLUE),
                                Default::default(),
                            )),
                        );
                        first = false;
                    } else {
                        assert!(missing.is_empty());
                    }
                });
            },
        );
        output
    };
    frame(vec![]);
    let output = frame(vec![]);
    for item in ctx.tessellate(output.shapes, output.pixels_per_point) {
        if let egui::epaint::Primitive::Mesh(mesh) = item.primitive
            && mesh.texture_id != egui::TextureId::default()
        {
            at = Some(mesh.calc_bounds().center());
        }
    }
    let pos = at.expect("a local image was painted");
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
    assert!(opened);
}

#[test]
fn inline_visual_inspect_a_point_and_open_the_source() {
    use crate::desktop::transcript_tests::visible_text;
    let ctx = egui::Context::default();
    apply_style(&ctx, false, 16);
    let chart = examples().remove(0);
    let frame = |events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(360., 780.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    reader::markdown(ui, &chart, true);
                });
            },
        )
    };
    let click = |pos| {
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
        frame(vec![])
    };
    let first = frame(vec![]);
    assert!(visible_text(&first, "Generated  80 MW").is_some());
    let hovered = frame(vec![egui::Event::PointerMoved(pos2(76., 135.))]);
    assert!(visible_text(&hovered, "Generated  21 MW").is_some());
    let src = click(visible_text(&hovered, "</>").expect("source control"));
    assert!(visible_text(&src, "Copy source").is_some());
}

#[test]
fn inline_visual_attachment_slots_cannot_select_earlier_prompts_or_tool_images() {
    use crate::ollama::Message;
    let mut state = crate::state::State::default();
    for role in ["user", "assistant", "user", "user"] {
        state
            .history
            .push(Message::new(role, "Example").with_images(vec!["photo".into()]));
    }
    state.thread.tool_results.insert(3);
    let ctx = egui::Context::default();
    let text = "![A](attachment:1)\n\n![B](attachment:2)\n\n![Invalid](attachment:0:0)";
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let reply = Markdown::reply(ui, text, &[], &state, 4);
            assert_eq!(reply.inline, BTreeSet::from(["attachment:2:0".into()]));
            state
                .history
                .push(Message::new("user", "No pictures on this prompt"));
            assert!(Markdown::reply(ui, text, &[], &state, 5).inline.is_empty());
        });
    });
}
