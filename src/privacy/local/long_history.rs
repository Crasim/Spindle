//! End-to-end synthetic context checks. Only aggregate times/counts are emitted.
use super::*;
use crate::privacy::{Message, Settings};
use std::{borrow::Cow, time::Duration};

fn reference() -> Redactor {
    Redactor::builder()
        .size(Size::Nano)
        .variant(newmean_pii::Variant::Q4)
        .build_from_bytes(
            include_bytes!("../../../assets/privacy/model_q4.onnx"),
            include_bytes!("../../../assets/privacy/tokenizer.web.json"),
        )
        .unwrap()
}

fn conversation(n: usize, lines: usize) -> Vec<Message> {
    let cases = examples();
    (0..n)
        .map(|i| {
            let mut text = format!("Update {i}. ");
            for j in 0..lines {
                text.push_str(&cases[(i * 17 + j) % cases.len()].1);
                text.push('\n');
            }
            Message::new(if i % 2 == 0 { "user" } else { "assistant" }, text)
        })
        .collect()
}

struct Singles(nano::Nano);

impl Detector for Singles {
    fn limits(&self) -> Limits {
        self.0.limits()
    }
    fn detect(&self, text: &str) -> Result<Vec<Detection>, ()> {
        self.0.detect(text)
    }
}

fn serial<'a>(
    scanner: &Scanner<nano::Nano>,
    policy: &Settings,
    input: &'a [Message],
) -> Cow<'a, [Message]> {
    // The previous scanner returned from warm() after 512 misses. Use
    // its serial path with the new faster hash lookup, favoring the baseline.
    let mut result = Cow::Borrowed(input);
    for (i, message) in input.iter().enumerate() {
        let text = &message.content;
        let safe = policy.clean_using(text, |hits| scanner.find(policy, text, hits));
        if let Cow::Owned(text) = Settings::validate_clean(safe).unwrap() {
            result.to_mut()[i].content = text;
        }
    }
    result
}

#[test]
fn privacy_rust_and_sdk_match_in_history_and_on_separate_prompts() {
    let policy = profile();
    let input = conversation(82, 1);
    let sdk = Scanner::new(nano::Nano::with_weights(reference()));
    let expected = serial(&sdk, &policy, &input);
    let output = policy.messages(&input).unwrap();
    assert!(output == expected);
    let fresh = Scanner::new(nano::Nano::default());
    for (msg, safe) in input.iter().zip(expected.iter()) {
        assert!(fresh.messages(&policy, std::slice::from_ref(msg)).unwrap()[0] == *safe);
    }
}

#[test]
#[ignore = "manual long conversation CPU benchmark, synthetic data only"]
fn privacy_long_history_benchmark() {
    let policy = profile();
    let mut records = vec![];
    let tokenizer = reference();
    for (n, lines) in [(1024, 1), (8192, 1), (24576, 1), (1024, 24)] {
        let input = conversation(n, lines);
        let bytes = input.iter().map(|m| m.content.len()).sum::<usize>();
        let tokens = input
            .iter()
            .map(|m| tokenizer.tokenize(&m.content).unwrap().len())
            .sum::<usize>();
        let scanner = Scanner::new(nano::Nano::default());
        let live = |i| {
            Message::new(
                "user",
                format!("Message {i}. My name is John Smith. My email is person@example.com."),
            )
        };
        let prompt = |i| {
            let msg = live(i);
            let start = Instant::now();
            let output = scanner
                .messages(&policy, std::slice::from_ref(&msg))
                .unwrap();
            let elapsed = millis(start);
            assert!(!output[0].content.contains("person@example.com"));
            elapsed
        };
        let startup = prompt(0);
        let idle = summarize((1..=31).map(prompt).collect());
        let (under_load, busy_ms, busy) = std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                let start = Instant::now();
                let first = scanner.messages(&policy, &input).unwrap();
                (first, millis(start))
            });
            let mut probes = vec![];
            while !handle.is_finished() && probes.len() < 31 {
                if scanner.warming.try_lock().is_err() {
                    probes.push(prompt(100 + probes.len()));
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            let (result, elapsed) = handle.join().unwrap();
            assert!(!probes.is_empty());
            (result, elapsed, summarize(probes))
        });
        // Isolate the time comparison from the additional prompt probes.
        let scanner = Scanner::new(nano::Nano::default());
        scanner.spans("Warm up").unwrap();
        let start = Instant::now();
        let first = scanner.messages(&policy, &input).unwrap();
        let cold = millis(start);
        assert!(first == under_load);
        eprintln!("Rust history {n} x {lines}: {bytes} B, {tokens} input tokens, {cold:.1} ms");
        let repeats = summarize(
            (0..9)
                .map(|_| {
                    let start = Instant::now();
                    let out = scanner.messages(&policy, &input).unwrap();
                    let time = millis(start);
                    assert!(out == first);
                    time
                })
                .collect(),
        );
        let mut extended = input.clone();
        let appended = summarize(
            (0..9)
                .map(|i| {
                    extended.push(live(200 + i));
                    let start = Instant::now();
                    let out = scanner.messages(&policy, &extended).unwrap();
                    let time = millis(start);
                    assert!(out[..n] == first[..]);
                    assert!(!out[n].content.contains("person@example.com"));
                    extended.pop();
                    time
                })
                .collect(),
        );
        let single = Scanner::new(Singles(nano::Nano::default()));
        single.spans("Warm up").unwrap();
        let start = Instant::now();
        let ungrouped = single.messages(&policy, &input).unwrap();
        let singles_ms = millis(start);
        assert!(first == ungrouped);
        let sdk = Scanner::new(nano::Nano::with_weights(reference()));
        let start = Instant::now();
        let old = serial(&sdk, &policy, &input);
        let serial_ms = millis(start);
        let differences = old.iter().zip(first.iter()).filter(|(a, b)| a != b).count();
        let changed = input
            .iter()
            .zip(first.iter())
            .filter(|(a, b)| a != b)
            .count();
        let row = json!({"messages":n, "lines":lines, "bytes":bytes, "tokenizer_tokens":tokens,
            "first_live_ms":startup, "live_idle":idle, "live_busy":busy, "busy_history_ms":busy_ms, "rust_history_ms":cold,
            "repeat":repeats, "append":appended, "rust_parallel_singles_ms":singles_ms,
            "sdk_serial_ms":serial_ms, "redacted_messages":changed, "differences":differences});
        eprintln!("{row}");
        records.push(row);
        if let Ok(path) = std::env::var("SPINDLE_HISTORY_REPORT") {
            fs::write(path, serde_json::to_vec_pretty(&records).unwrap()).unwrap();
        }
        assert_eq!(differences, 0);
    }
}
