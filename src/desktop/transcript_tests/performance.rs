//! Repeatable CPU benchmark. Use the same release profile, workload and window
//! on both sides of a change. Separate setup, scrolling and engine/view updates.
use super::*;
use crate::state::{ToolNote, Turn};
use std::{hint::black_box, time::Instant};

fn sample(times: &mut [f64]) -> String {
    times.sort_by(f64::total_cmp);
    format!(
        "{:.3}/{:.3}",
        times[times.len() / 2],
        times[(times.len() * 95).div_ceil(100) - 1]
    )
}

fn elapsed(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1_000_000.
}

#[test]
#[ignore = "Synthetic transcript benchmark. Times are microseconds, p50/p95."]
fn long_thread_profile() {
    use egui::{Event, Modifiers, MouseWheelUnit};
    for (size, tools) in [
        (512, false),
        (8192, false),
        (8192, true),
        (32768, true),
        (65536, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), size);
        let state = &mut app.view.state;
        if tools {
            for base in (0..size).step_by(8) {
                for index in [base + 1, base + 3, base + 5] {
                    state.history[index].content.clear();
                    state.thread.turns.insert(
                        index,
                        Turn {
                            model: "fixture".into(),
                            tool: Some(ToolNote {
                                summary: "Read file".into(),
                                status: "Done".into(),
                            }),
                            ..Default::default()
                        },
                    );
                    state.thread.tool_results.insert(index + 1);
                }
                state.thread.turns.insert(
                    base + 7,
                    Turn {
                        model: "fixture".into(),
                        ..Default::default()
                    },
                );
            }
        }
        let t = Instant::now();
        black_box(draw(&ctx, &mut app, 0, vec![]));
        let first = elapsed(t);
        for f in 1..10 {
            black_box(draw(&ctx, &mut app, f, vec![]));
        }
        let mut scroll = Vec::new();
        for f in 10..42 {
            let events = vec![
                Event::PointerMoved(egui::pos2(550., 320.)),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: egui::vec2(0., if f < 26 { 125. } else { -125. }),
                    modifiers: Modifiers::NONE,
                },
            ];
            let t = Instant::now();
            let out = draw(&ctx, &mut app, f, events);
            black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
            scroll.push(elapsed(t));
        }
        let mut snapshot = Vec::new();
        let mut update = Vec::new();
        for n in 0..24 {
            let t = Instant::now();
            let mut next = black_box(&app.view.state).clone();
            next.held = n % 2 == 0;
            app.transcript.observe(&app.view.state, &next);
            drop(black_box(next));
            snapshot.push(elapsed(t));
        }
        for n in 0..8 {
            let t = Instant::now();
            let mut next = app.view.state.clone();
            next.history
                .push(crate::ollama::Message::new("user", "One more prompt"));
            let idx = next.history.len();
            next.history
                .push(crate::ollama::Message::new("assistant", "One more answer"));
            next.thread.turns.insert(
                idx,
                Turn {
                    model: "fixture".into(),
                    ..Default::default()
                },
            );
            app.transcript.observe(&app.view.state, &next);
            app.view.state = next;
            black_box(draw(&ctx, &mut app, n + 42, vec![]));
            update.push(elapsed(t));
        }
        println!(
            "rows={size} tools={tools} first_us={first:.0} scroll_us={} snapshot_us={} append_us={}",
            sample(&mut scroll),
            sample(&mut snapshot),
            sample(&mut update)
        );
    }
}
