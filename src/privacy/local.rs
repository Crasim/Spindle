//! Model-independent offline detection. The model reports ranges only. Spindle
//! validates offsets and applies the user's disclosure policy after every lookup.
use super::{Hit, Settings};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

#[cfg(test)]
mod evaluation;
mod nano;

#[derive(Clone, Copy)]
enum Category {
    Name,
    Address,
    Secret,
    Phone,
    Email,
    Personal,
    IdNumber,
}

struct Detection {
    range: Range<usize>,
    category: Category,
}

struct Limits {
    block_bytes: usize,
    overlap_bytes: usize,
    warm_workers: usize,
}

/// Each instance has a fixed model, tokenizer and detection configuration.
/// Implementations run locally and return UTF-8 byte ranges relative to the input.
/// Any load or inference failure must propagate, never fall back to a cloud model.
trait Detector: Sync {
    fn limits(&self) -> Limits;
    fn detect(&self, text: &str) -> Result<Vec<Detection>, ()>;
    fn detect_batch(&self, texts: &[&str]) -> Result<Vec<Vec<Detection>>, ()> {
        texts.iter().map(|text| self.detect(text)).collect()
    }
}

type Detections = Arc<[Detection]>;
type Key = [u8; 32];
type History = HashMap<Key, Detections>;

// Only digests and validated offsets survive a request. Bound both the
// mostly-empty case and the case where every block contains many entities.
const CACHE_SIZE: usize = if cfg!(target_os = "android") {
    8192
} else {
    32768
};
const MAX_SPANS: usize = CACHE_SIZE * 2;
#[derive(Default)]
struct Cache {
    ranges: History,
    fifo: VecDeque<Key>,
    spans: usize,
}

impl Cache {
    fn insert(&mut self, key: Key, found: &Detections) {
        if found.len() > 256 || self.ranges.contains_key(&key) {
            return;
        }
        while self.ranges.len() >= CACHE_SIZE || self.spans + found.len() > MAX_SPANS {
            if let Some(old) = self.fifo.pop_front() {
                self.spans -= self.ranges.remove(&old).unwrap().len();
            }
        }
        self.spans += found.len();
        self.fifo.push_back(key);
        self.ranges.insert(key, found.clone());
    }
}

// A scanner owns both its model and its cache. Changing models cannot reuse
// another detector's results, including an earlier "no matches" result.
struct Scanner<D> {
    detector: D,
    limits: Limits,
    cache: Mutex<Cache>,
    warming: Mutex<()>,
}

static SCANNER: LazyLock<Scanner<nano::Nano>> =
    LazyLock::new(|| Scanner::new(nano::Nano::default()));

pub(super) fn messages<'a>(
    settings: &Settings,
    input: &'a [super::Message],
) -> anyhow::Result<std::borrow::Cow<'a, [super::Message]>> {
    SCANNER.messages(settings, input)
}

pub(super) fn find(settings: &Settings, text: &str, hits: &mut Vec<Hit>) -> Result<(), ()> {
    SCANNER.find(settings, text, hits)
}

fn fingerprint(block: &str) -> [u8; 32] {
    let mut key = [0; 32];
    key.copy_from_slice(ring::digest::digest(&ring::digest::SHA256, block.as_bytes()).as_ref());
    key
}

impl<D: Detector> Scanner<D> {
    fn new(detector: D) -> Self {
        Self {
            limits: detector.limits(),
            detector,
            cache: Mutex::new(Cache::default()),
            warming: Mutex::new(()),
        }
    }

    // Warm and foreground passes must produce exactly the same windows. Leave
    // room for UTF-8 rounding at both ends so even four-byte text advances.
    fn blocks<'a>(&self, text: &'a str) -> Result<impl Iterator<Item = (usize, &'a str)>, ()> {
        let size = self.limits.block_bytes;
        let overlap = self.limits.overlap_bytes;
        if size.saturating_sub(overlap) < 8 {
            return Err(());
        }
        let mut start = 0;
        Ok(std::iter::from_fn(move || {
            if start >= text.len() {
                return None;
            }
            let base = start;
            let end = text.floor_char_boundary(base.saturating_add(size).min(text.len()));
            start = if end == text.len() {
                end
            } else {
                text.floor_char_boundary(end - overlap)
            };
            Some((base, &text[base..end]))
        }))
    }

    // The latest prompt goes first, even on a cold conversation. No message
    // leaves Spindle until every other part has passed the same policy.
    fn messages<'a>(
        &self,
        settings: &Settings,
        input: &'a [super::Message],
    ) -> anyhow::Result<std::borrow::Cow<'a, [super::Message]>> {
        use std::borrow::Cow;
        let mut output = Cow::Borrowed(input);
        let Some(last) = input.len().checked_sub(1) else {
            return Ok(output);
        };
        let live = input.iter().rposition(|m| m.role == "user").unwrap_or(last);
        let mut check = |i: usize, history: Option<&History>| -> anyhow::Result<()> {
            let text = &input[i].content;
            let safe =
                settings.clean_using(text, |hits| self.find_using(settings, text, hits, history));
            if let Cow::Owned(clean) = Settings::validate_clean(safe)? {
                output.to_mut()[i].content = clean;
            }
            Ok(())
        };
        check(live, None)?;
        if live != last {
            check(last, None)?;
        }
        let past = (0..last).filter(|&i| i != live);
        let history = self
            .prepare(past.clone().map(|i| input[i].content.as_str()))
            .map_err(|_| anyhow::anyhow!("Local privacy check failed. No data was sent."))?;
        for i in past {
            check(i, Some(&history))?;
        }
        Ok(output)
    }

    fn prepare<'a>(&self, texts: impl Iterator<Item = &'a str>) -> Result<History, ()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // Pin this request's results. A scan larger than the shared cache must
        // never evict its own beginning and trigger a second inference pass.
        let mut history = History::new();
        let mut queued = std::collections::HashSet::new();
        let mut missing = Vec::new();
        for text in texts {
            for (_, part) in self.blocks(text)? {
                let key = fingerprint(part);
                if let std::collections::hash_map::Entry::Vacant(entry) = history.entry(key) {
                    if let Some(found) = self.cached(&key)? {
                        entry.insert(found);
                    } else if queued.insert(key) {
                        missing.push((key, part));
                    }
                }
            }
        }
        drop(queued);
        if missing.is_empty() {
            return Ok(history);
        }
        if let [(key, part)] = missing.as_slice() {
            history.insert(*key, self.spans(part)?);
            return Ok(history);
        }
        // Bound concurrent bulk work across conversations. Live calls and
        // already-cached histories never acquire this lock.
        let _guard = self.warming.lock().map_err(|_| ())?;
        let mut pending = Vec::new();
        for (key, part) in missing {
            if let Some(found) = self.cached(&key)? {
                history.insert(key, found);
            } else {
                pending.push((key, part));
            }
        }
        let mut jobs = Vec::new();
        let mut rest = pending.as_slice();
        // Long messages often fill a model window by themselves. Give each
        // one its own job so it can use the single-pass decoder. Bytes are
        // only a scheduling hint. The engine enforces the actual token cap.
        const SINGLE_PASS_BYTES: usize = 512;
        while !rest.is_empty() {
            let mut bytes = 0;
            let mut count = 0;
            for (_, part) in rest.iter().take(24) {
                if count > 0 && (part.len() >= SINGLE_PASS_BYTES || bytes + part.len() > 4096) {
                    break;
                }
                count += 1;
                bytes += part.len();
                if part.len() >= SINGLE_PASS_BYTES {
                    break;
                }
            }
            jobs.push(&rest[..count]);
            rest = &rest[count..];
        }
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| {
                (n.get() / 2).clamp(1, self.limits.warm_workers.max(1))
            })
            .min(jobs.len());
        let next = AtomicUsize::new(0);
        let results = Mutex::new(history);
        std::thread::scope(|scope| -> Result<(), ()> {
            let work = || -> Result<(), ()> {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let texts: Vec<_> = job.iter().map(|(_, text)| *text).collect();
                    let lists = self.detector.detect_batch(&texts)?;
                    if lists.len() != job.len() {
                        return Err(());
                    }
                    let mut done = results.lock().map_err(|_| ())?;
                    for (&(key, part), list) in job.iter().zip(lists) {
                        done.insert(key, self.store(key, part, list)?);
                    }
                }
                Ok(())
            };
            let mut handles = Vec::new();
            for _ in 1..workers {
                if let Ok(handle) = std::thread::Builder::new()
                    .name("privacy".into())
                    .spawn_scoped(scope, work)
                {
                    handles.push(handle);
                }
            }
            let mut result = work();
            for handle in handles {
                result = result.and(handle.join().unwrap_or(Err(())));
            }
            result
        })?;
        results.into_inner().map_err(|_| ())
    }

    fn cached(&self, key: &Key) -> Result<Option<Detections>, ()> {
        Ok(self.cache.lock().map_err(|_| ())?.ranges.get(key).cloned())
    }

    fn spans(&self, block: &str) -> Result<Detections, ()> {
        let key = fingerprint(block);
        if let Some(found) = self.cached(&key)? {
            return Ok(found);
        }
        self.store(key, block, self.detector.detect(block)?)
    }

    fn store(&self, key: Key, block: &str, list: Vec<Detection>) -> Result<Detections, ()> {
        if list
            .iter()
            .any(|s| s.range.is_empty() || block.get(s.range.clone()).is_none())
        {
            return Err(());
        }
        let found: Detections = list.into();
        self.cache.lock().map_err(|_| ())?.insert(key, &found);
        Ok(found)
    }

    fn find(&self, settings: &Settings, text: &str, hits: &mut Vec<Hit>) -> Result<(), ()> {
        self.find_using(settings, text, hits, None)
    }

    fn find_using(
        &self,
        settings: &Settings,
        text: &str,
        hits: &mut Vec<Hit>,
        history: Option<&History>,
    ) -> Result<(), ()> {
        for (base, part) in self.blocks(text)? {
            let spans = match history {
                Some(map) => map.get(&fingerprint(part)).ok_or(())?.clone(),
                None => self.spans(part)?,
            };
            for span in spans.iter() {
                let label = match span.category {
                    Category::Name => "name",
                    Category::Address => "address",
                    Category::Secret if settings.secrets => "secret",
                    Category::Phone if settings.contact => "phone",
                    Category::Email if settings.contact => "email",
                    Category::Personal if settings.contact => "personal data",
                    Category::IdNumber if settings.contact => {
                        // The explicit SSN rule controls the last two digits.
                        if super::SSN.pattern.is_match(&part[span.range.clone()]) {
                            continue;
                        }
                        "ID"
                    }
                    _ => continue,
                };
                hits.push(Hit {
                    custom: None,
                    start: base + span.range.start,
                    end: base + span.range.end,
                    label,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    // A second synthetic backend uses different window limits and labels.
    // This exercises the extension point without downloading a second model.
    struct Fixture {
        category: Category,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl Fixture {
        fn new(category: Category) -> Self {
            Self {
                category,
                calls: 0.into(),
            }
        }
    }

    impl Detector for Fixture {
        fn limits(&self) -> Limits {
            Limits {
                block_bytes: 24,
                overlap_bytes: 12,
                warm_workers: 2,
            }
        }

        fn detect(&self, text: &str) -> Result<Vec<Detection>, ()> {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if text == "fail" {
                return Err(());
            }
            if text == "🚢" {
                return Ok(vec![Detection {
                    range: 0..1,
                    category: self.category,
                }]);
            }
            Ok(text
                .match_indices("Night Heron")
                .map(|(start, value)| Detection {
                    range: start..start + value.len(),
                    category: self.category,
                })
                .collect())
        }
    }

    #[test]
    fn privacy_history_pins_evicted_results_and_deduplicates_blocks() {
        use super::super::Message;
        let scanner = Scanner::new(Fixture::new(Category::Name));
        let mut messages: Vec<_> = (0..CACHE_SIZE + 17)
            .map(|i| Message::new("assistant", format!("Night Heron {i}")))
            .collect();
        messages.push(messages[0].clone());
        messages.push(Message::new("user", "next"));
        let policy = Settings {
            local: true,
            ..Default::default()
        };
        let out = scanner.messages(&policy, &messages).unwrap();
        assert_eq!(out.len(), messages.len());
        assert_eq!(out[0].content, "<Redacted name> 0");
        assert_eq!(out[0].content, out[messages.len() - 2].content);
        assert_eq!(messages[0].content, "Night Heron 0");
        assert_eq!(
            scanner
                .detector
                .calls
                .load(std::sync::atomic::Ordering::Relaxed),
            CACHE_SIZE + 18
        );
        assert_eq!(scanner.cache.lock().unwrap().ranges.len(), CACHE_SIZE);
    }

    #[test]
    fn privacy_live_prompt_precedes_history_and_bypasses_bulk_lock() {
        use super::super::Message;
        let scanner = Scanner::new(Fixture::new(Category::Name));
        let policy = Settings {
            local: true,
            ..Default::default()
        };
        let bulk = scanner.warming.lock().unwrap();
        let input = [Message::new("user", "Night Heron")];
        assert_eq!(
            scanner.messages(&policy, &input).unwrap()[0].content,
            "<Redacted name>"
        );
        drop(bulk);
        let input = [
            Message::new("assistant", "earlier"),
            Message::new("user", "fail"),
            Message::new("tool", "latest result"),
        ];
        assert!(scanner.messages(&policy, &input).is_err());
        // A failed live prompt aborts before either of the other two.
        assert_eq!(
            scanner
                .detector
                .calls
                .load(std::sync::atomic::Ordering::Relaxed),
            2
        );
    }

    #[test]
    fn privacy_failed_or_incomplete_batch_never_releases_history() {
        use super::super::Message;
        struct Truncated(Fixture);
        impl Detector for Truncated {
            fn limits(&self) -> Limits {
                self.0.limits()
            }
            fn detect(&self, text: &str) -> Result<Vec<Detection>, ()> {
                self.0.detect(text)
            }
            fn detect_batch(&self, _: &[&str]) -> Result<Vec<Vec<Detection>>, ()> {
                Ok(vec![vec![]])
            }
        }
        let input = [
            Message::new("assistant", "Night Heron"),
            Message::new("assistant", "fail"),
            Message::new("user", "next"),
        ];
        let policy = Settings {
            local: true,
            ..Default::default()
        };
        let scanner = Scanner::new(Fixture::new(Category::Name));
        assert!(scanner.messages(&policy, &input).is_err());
        let truncated = Scanner::new(Truncated(Fixture::new(Category::Name)));
        assert!(truncated.messages(&policy, &input).is_err());
        assert!(
            truncated
                .cached(&fingerprint("Night Heron"))
                .unwrap()
                .is_none()
        );
        assert!(truncated.cached(&fingerprint("fail")).unwrap().is_none());
    }

    #[test]
    fn privacy_backends_isolate_caches_and_reuse_only_checked_offsets() {
        let first = Scanner::new(Fixture::new(Category::Name));
        let second = Scanner::new(Fixture::new(Category::Email));
        let text = "🚢🚢🚢🚢🚢Night Heron now";
        let mut hits = Vec::new();
        let mut policy = Settings::default();
        first.prepare(std::iter::once(text)).unwrap();
        first.find(&policy, text, &mut hits).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(&text[hits[0].start..hits[0].end], "Night Heron");
        assert_eq!(hits[0].label, "name");
        hits.clear();
        second.find(&policy, text, &mut hits).unwrap();
        assert!(hits.is_empty());
        policy.contact = true;
        second.find(&policy, text, &mut hits).unwrap();
        assert_eq!(hits[0].label, "email");
        for scanner in [&first, &second] {
            assert_eq!(
                scanner
                    .detector
                    .calls
                    .load(std::sync::atomic::Ordering::Relaxed),
                2
            );
        }
    }

    #[test]
    fn privacy_bad_model_output_or_limits_never_count_as_a_clean_scan() {
        let mut scanner = Scanner::new(Fixture::new(Category::Name));
        for text in ["fail", "🚢"] {
            assert!(
                scanner
                    .find(&Settings::default(), text, &mut Vec::new())
                    .is_err()
            );
        }
        assert!(scanner.cache.lock().unwrap().ranges.is_empty());
        scanner.limits.overlap_bytes = scanner.limits.block_bytes;
        assert!(
            scanner
                .find(&Settings::default(), "private", &mut Vec::new())
                .is_err()
        );
    }

    #[test]
    fn privacy_nano_offline_prose_and_repeat_history() {
        let example = "My name is John Smith and I live at 123 Main Street, Boston, MA 02108.";
        let settings = Settings {
            local: true,
            ..Default::default()
        };
        assert_eq!(Settings::default().clean(example), example);
        let t = Instant::now();
        let clean = settings.clean(example);
        eprintln!("CPU cold start + sentence {:?} · {clean}", t.elapsed());
        assert!(clean.contains("<Redacted name>") && !clean.contains("John Smith"));
        assert!(clean.contains("<Redacted address>") && !clean.contains("123 Main Street"));
        let context = (0..250).map(|i| format!("🚢 Topic {i}. We reviewed the lighting plan and moved the lamp to the entrance.\n")).collect::<String>();
        let text = format!("{context}\n{example}");
        let t = Instant::now();
        let filtered = settings.clean(&text);
        let cold = t.elapsed();
        assert!(filtered.contains("<Redacted") && !filtered.contains("John Smith"));
        let t = Instant::now();
        assert_eq!(settings.clean(&text), filtered);
        eprintln!(
            "{} bytes CPU scan {cold:?}, repeat {:?}",
            text.len(),
            t.elapsed()
        );
    }
}
