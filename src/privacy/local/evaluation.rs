//! Offline comparison only. Alternative weights are never selected by the app.
use super::*;
use crate::privacy::custom::{Action, CustomRule, Match};
use newmean_pii::{Redactor, Size};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Instant};

#[path = "long_history.rs"]
mod long_history;

fn profile() -> Settings {
    Settings {
        health: true,
        contact: true,
        local: true,
        rules: vec![
            CustomRule {
                value: "Night Heron".into(),
                action: Action::Substitute,
                alias: "Project Alpha".into(),
                ..Default::default()
            },
            CustomRule {
                kind: Match::Pattern,
                value: r"\bOPS-\d{5}\b".into(),
                ..Default::default()
            },
            CustomRule {
                kind: Match::PersonalFaith,
                ..Default::default()
            },
            CustomRule {
                kind: Match::HealthDisclosure,
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn examples() -> Vec<(String, String, Option<Range<usize>>)> {
    let rows: Vec<(String, String)> =
        serde_json::from_str(include_str!("../../../tools/privacy-eval/cases.json")).unwrap();
    rows.into_iter()
        .map(|(group, marked)| {
            let expected = marked.split_once("[[").map(|(prefix, rest)| {
                let (value, after) = rest.split_once("]]").unwrap();
                assert!(!value.is_empty() && !after.contains("[["));
                prefix.len()..prefix.len() + value.len()
            });
            assert_eq!(group == "public", expected.is_none());
            (group, marked.replace("[[", "").replace("]]", ""), expected)
        })
        .collect()
}

// Require every byte of the expected span to be covered. A partial identifier is a miss.
fn coverage(range: &Option<Range<usize>>, mut spans: Vec<Range<usize>>) -> &'static str {
    let Some(expected) = range else {
        return if spans.is_empty() {
            "clear"
        } else {
            "false_alarm"
        };
    };
    spans.sort_by_key(|s| s.start);
    let mut pos = expected.start;
    let mut touched = false;
    for span in spans {
        touched |= span.start < expected.end && span.end > expected.start;
        if span.start <= pos {
            pos = pos.max(span.end);
        }
    }
    if pos >= expected.end {
        "full"
    } else if touched {
        "partial"
    } else {
        "miss"
    }
}

#[test]
fn privacy_fixture_checks_coverage_and_public_controls() {
    assert_eq!(coverage(&Some(2..9), vec![2..4, 5..9]), "partial");
    assert_eq!(coverage(&Some(2..9), vec![3..10, 0..3]), "full");
    let p = profile();
    let cases = examples();
    assert!(cases.len() >= 80);
    for (group, text, _) in cases {
        assert_ne!(p.clean(&text), super::super::WITHHELD);
        if group == "project" && text.contains("Night Heron") {
            assert!(p.clean(&text).contains("Project Alpha"));
        }
    }
}

fn millis(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}
fn summarize(mut samples: Vec<f64>) -> Value {
    samples.sort_by(f64::total_cmp);
    json!({"n":samples.len(),"median_ms":samples[samples.len()/2],"p95_ms":samples[samples.len()*95/100]})
}

#[test]
#[ignore = "offline benchmark, requires SDK-pinned files in SPINDLE_PRIVACY_LAB"]
fn privacy_evaluate_newmean() -> anyhow::Result<()> {
    let dir = PathBuf::from(std::env::var("SPINDLE_PRIVACY_LAB")?);
    let name = std::env::var("SPINDLE_PRIVACY_SIZE")?;
    let size = match name.as_str() {
        "nano" => Size::Nano,
        "small" => Size::Small,
        "medium" => Size::Medium,
        "large" => Size::Large,
        _ => anyhow::bail!("unknown size"),
    };
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/privacy");
    let weights = if name == "nano" {
        assets.join("model_q4.onnx")
    } else {
        dir.join(format!("{name}.onnx"))
    };
    let rows = examples();
    let p = profile();
    // Isolate native load and detection from the debug test harness and UI.
    let begin = Instant::now();
    let net = fs::read(weights)?;
    let tokenizer = fs::read(assets.join("tokenizer.web.json"))?;
    let model = Redactor::builder()
        .size(size)
        .build_from_bytes(&net, &tokenizer)?;
    let load_ms = millis(begin);
    let bytes = net.len() + tokenizer.len();
    drop((net, tokenizer));
    let mut native = vec![];
    let mut results = vec![];
    let mut samples = vec![];
    let mut counts = vec![];
    for pass in 0..3 {
        for (_, text, expected) in &rows {
            let start = Instant::now();
            let spans = model.detect(text)?;
            samples.push(millis(start));
            if pass == 0 {
                native.push(coverage(
                    expected,
                    spans.iter().map(|s| s.range()).collect(),
                ));
                counts.push(spans.len());
            }
        }
    }
    let mut long = vec![];
    let paragraph = rows
        .iter()
        .map(|(_, s, _)| s.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for _ in 0..9 {
        let start = Instant::now();
        std::hint::black_box(model.detect(&paragraph)?);
        long.push(millis(start));
    }
    let scanner = Scanner::new(nano::Nano::with_weights(model));
    for (i, (group, text, expected)) in rows.iter().enumerate() {
        let mut rules = "";
        let mut combined = "";
        let output = p.clean_using(text, |hits| {
            let score =
                |list: &[Hit]| coverage(expected, list.iter().map(|h| h.start..h.end).collect());
            rules = score(hits);
            scanner.find(&p, text, hits)?;
            combined = score(hits);
            Ok(())
        });
        assert_ne!(output, super::super::WITHHELD);
        assert!(!rules.is_empty() && !combined.is_empty());
        if let Some(range) = expected
            && combined == "full"
        {
            assert!(!output.contains(&text[range.clone()]));
        }
        results.push(json!({"id":i,"group":group,"native":native[i],"rules":rules,"combined":combined,"detections":counts[i]}));
    }
    // Exercise the same overlapping windows, parallel warm pass and span cache as Spindle.
    let messages = (0..8)
        .map(|i| super::super::Message::new("user", format!("Case {i}\n{paragraph}")))
        .collect::<Vec<_>>();
    let mut times = vec![];
    for _ in 0..10 {
        let start = Instant::now();
        let history = scanner
            .prepare(messages.iter().map(|m| m.content.as_str()))
            .unwrap();
        for m in &messages {
            let mut hits = vec![];
            scanner
                .find_using(&p, &m.content, &mut hits, Some(&history))
                .unwrap();
            std::hint::black_box(hits);
        }
        times.push(millis(start));
    }
    let report = json!({"size":name,"bytes":bytes,"load_ms":load_ms,"short":summarize(samples),
        "paragraph_bytes":paragraph.len(),"paragraph":summarize(long),
        "batch_bytes":messages.iter().map(|m|m.content.len()).sum::<usize>(),
        "batch_first_ms":times.remove(0),"batch_cached":summarize(times),"rows":results});
    fs::write(
        dir.join(format!("eval-{name}.json")),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(())
}
