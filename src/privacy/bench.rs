//! Run with cargo test --release --bin spindle privacy_filter_benchmark -- --ignored --nocapture
use super::*;
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn timed<T>(count: usize, mut f: impl FnMut() -> T) -> (Duration, Duration) {
    let mut samples = Vec::new();
    for _ in 0..count {
        let now = Instant::now();
        black_box(f());
        samples.push(now.elapsed());
    }
    samples.sort();
    (
        samples[count / 2],
        samples[(count * 95 / 100).min(count - 1)],
    )
}

pub(super) fn report() {
    let kind = std::env::var("SPINDLE_BENCH_PROFILE").unwrap_or_else(|_| "all".into());
    if kind == "custom" || kind == "all" {
        custom_timing();
    }
    for profile in ["off", "default", "all-rules", "nano"] {
        if kind != "all" && kind != profile {
            continue;
        }
        let enabled = profile != "off";
        let all = profile == "all-rules" || profile == "nano";
        let p = Settings {
            outbound: enabled,
            replies: enabled,
            contact: all,
            health: all,
            devices: all,
            local: profile == "nano",
            ..Default::default()
        };
        let sample = "My name is John Smith and I live at 123 Main Street, Boston, MA 02108.\nSSN 999-12-3456\nPassword: example\n";
        let cold = Instant::now();
        black_box(p.messages(&[Message::new("user", sample)]).unwrap());
        println!("{profile} · first use {:?}", cold.elapsed());
        for n in [1usize, 16, 128] {
            let mut msgs = Vec::new();
            for i in 0..n {
                let mut text = (0..13).map(|j| format!("Thread {n} section {i} line {j}. We moved the lamp to the deck and checked the lighting.\n")).collect::<String>();
                if i % 4 == 0 {
                    text.push_str(sample);
                }
                msgs.push(Message::new(
                    if i % 2 == 0 { "user" } else { "assistant" },
                    text,
                ));
            }
            let bytes = msgs.iter().map(|m| m.content.len()).sum::<usize>();
            let now = Instant::now();
            black_box(p.messages(&msgs).unwrap());
            let fresh = now.elapsed();
            let warm = timed(21, || p.messages(&msgs).unwrap());
            println!(
                "{profile} · {bytes} B · fresh {fresh:?} · repeat median {:?}, p95 {:?}",
                warm.0, warm.1
            );
            if n == 16 {
                let mut i = 0;
                let delta = timed(11, || {
                    i += 1;
                    let mut extended = msgs.clone();
                    extended.push(Message::new("user", format!("Follow-up {i}.\n{sample}")));
                    black_box(p.messages(&extended).unwrap());
                });
                println!(
                    "{profile} · + short turn {:?} median, {:?} p95",
                    delta.0, delta.1
                );
            }
        }
        let reply = format!("{}\n{}", "The lamp is ready. ".repeat(110), sample);
        let final_check = timed(15, || p.reply(Ok(reply.clone())).unwrap());
        println!(
            "{profile} · final {} B {:?} median, {:?} p95",
            reply.len(),
            final_check.0,
            final_check.1
        );
        let one_line = timed(15, || p.checked_prefix(sample));
        println!("{profile} · preview sample {:?} median", one_line.0);
    }
}

fn custom_timing() {
    use super::custom::{Action, CustomRule, Match};
    for count in [0, 1, 4, 32] {
        let mut p = Settings {
            replies: true,
            ..Default::default()
        };
        let rules = vec![
            CustomRule {
                value: "Night Heron".into(),
                action: Action::Substitute,
                alias: "Project Alpha".into(),
                restore_id: Some(42),
                ..Default::default()
            },
            CustomRule {
                kind: Match::PersonalFaith,
                ..Default::default()
            },
            CustomRule {
                kind: Match::Pattern,
                value: r"\bOPS-[0-9]{5}\b".into(),
                action: Action::Mask,
                ..Default::default()
            },
            CustomRule {
                kind: Match::HealthDisclosure,
                ..Default::default()
            },
        ];
        p.rules = rules.into_iter().take(count).collect();
        for i in p.rules.len()..count {
            p.rules.push(CustomRule {
                value: format!("Internal project {i}"),
                ..Default::default()
            });
        }
        let sample =
            "Night Heron, OPS-13375. I practice Buddhism. I was diagnosed with example condition.";
        let start = Instant::now();
        black_box(p.messages(&[Message::new("user", sample)]).unwrap());
        println!("Custom {count} first input {:?}", start.elapsed());
        for n in [1, 16, 128] {
            let msgs:Vec<_>=(0..n).map(|i| {
                let mut s="We moved the lamp to the deck, then looked at the frame and checked the lighting.\n".repeat(14);
                if i%4==0 {s.push_str(sample);}
                Message::new("user",s)
            }).collect();
            let run = || {
                let policy = p.scoped(Some(7), None, Some("ollama"));
                black_box(policy.warning_matches(&msgs).unwrap());
                let out = policy.messages(&msgs).unwrap();
                black_box(policy.applied_aliases(&msgs, &out));
                black_box(out);
            };
            run();
            let (median, p95) = timed(101, run);
            println!(
                "Custom {count} · {} B · median {median:?}, p95 {p95:?}",
                msgs.iter().map(|m| m.content.len()).sum::<usize>()
            );
        }
        let reply = format!("{} {sample}", "The lighting is ready. ".repeat(85));
        let (median, p95) = timed(101, || p.reply(Ok(reply.clone())).unwrap());
        println!(
            "Custom {count} · reply {} B · median {median:?}, p95 {p95:?}",
            reply.len()
        );
    }
}

#[test]
#[ignore = "manual CPU timing with synthetic data"]
fn privacy_filter_benchmark() {
    report();
}
