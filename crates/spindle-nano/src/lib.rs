//! In-process Nano Q4. Only immutable, verified weights are shared between
//! callers. Workspace, tokens and logits are private to each invocation.
use newmean_pii::{Redactor, Span};

mod kernels;
include!("forward.rs");

#[cfg(test)]
#[path = "../../../tools/privacy-eval/baseline/rust_cpu.rs"]
mod reference;

const MAX_TOKENS: usize = 256;
const TAGS: usize = 27;

#[derive(Debug)]
pub struct ScanError;

#[cfg(test)]
mod tests {
    use super::*;
    use newmean_pii::{Size, Variant};

    #[test]
    fn pinned_model_matches_sdk_for_mixed_history_and_live_input() {
        let model = Redactor::builder()
            .size(Size::Nano)
            .variant(Variant::Q4)
            .build_from_bytes(
                include_bytes!("../../../assets/privacy/model_q4.onnx"),
                include_bytes!("../../../assets/privacy/tokenizer.web.json"),
            )
            .unwrap();
        let engine = Engine::new(model).unwrap();
        let long = "A short update from Jane Smith at 8 Main Street. ".repeat(59);
        let texts = [
            "",
            "My name is John Smith.",
            "🚢🚢",
            "电话 ☎️ +1 212-555-0100",
            &long,
            "Contact Maya at maya@example.com.",
            "Ali🚢ce Smith",
            "👩‍🔬",
            "My name is John Smith.",
        ];
        let batch = engine.history(&texts).unwrap();
        assert_eq!(batch.len(), texts.len());
        for (text, got) in texts.iter().zip(batch) {
            let expected = engine.sdk.detect(text).unwrap();
            assert_eq!(got, expected);
            assert_eq!(engine.detect(text).unwrap(), expected);
        }
        assert!(
            engine
                .sdk
                .detect_with_inference("hello", |_, _| false)
                .is_err()
        );
    }
}

pub struct Engine {
    sdk: Redactor,
    weights: Vec<f32>,
    offsets: [u64; 13],
}

#[derive(Default)]
struct Scratch {
    values: Vec<f32>,
    ids: Vec<u64>,
    lengths: Vec<usize>,
}

impl Scratch {
    fn push(&mut self, window: &[i32]) {
        self.lengths.push(window.len());
        self.ids.extend(window.iter().map(|&id| id as u64));
    }

    fn evaluate(&mut self, engine: &Engine, dest: &mut [f32]) -> bool {
        let n = self.ids.len();
        if !(1..=MAX_TOKENS).contains(&n) || dest.len() != n * TAGS {
            return false;
        }
        self.values.resize(n * (6 * H + 1536 + 32), 0.);
        let (x, rest) = self.values.split_at_mut(n * H);
        let (tmp, rest) = rest.split_at_mut(n * H);
        let (q, rest) = rest.split_at_mut(n * H);
        let (k, rest) = rest.split_at_mut(n * H);
        let (v, rest) = rest.split_at_mut(n * H);
        let (ctx, rest) = rest.split_at_mut(n * H);
        let (ff, logits) = rest.split_at_mut(n * 1536);
        if !forward(
            &self.ids,
            &self.lengths,
            &engine.weights,
            &engine.offsets,
            x,
            tmp,
            q,
            k,
            v,
            ctx,
            ff,
            logits,
        ) {
            return false;
        }
        self.ids.clear();
        self.lengths.clear();
        for (row, out) in logits.chunks_exact(32).zip(dest.chunks_exact_mut(TAGS)) {
            out.copy_from_slice(&row[..TAGS]);
        }
        dest.iter().all(|v| v.is_finite())
    }
}

impl Engine {
    pub fn new(sdk: Redactor) -> Result<Self, ScanError> {
        let sizes = [
            35298 * 32,
            33 * H,
            258 * H,
            2 * H,
            385 * H,
            385 * H,
            385 * H,
            385 * H,
            2 * H,
            385 * 1536,
            1537 * H,
            2 * H,
            385 * 32,
        ];
        let mut count = 0;
        let offsets = sizes.map(|len| {
            let offset = count;
            count += len;
            offset as u64
        });
        let mut weights = vec![0.; count];
        if !sdk.pack_nano(&mut weights) || !weights.iter().all(|v| v.is_finite()) {
            return Err(ScanError);
        }
        Ok(Self {
            sdk,
            weights,
            offsets,
        })
    }

    /// No lock, batch timer, or queue behind history work.
    pub fn detect(&self, text: &str) -> Result<Vec<Span>, ScanError> {
        let mut scratch = Scratch::default();
        self.sdk
            .detect_with_inference(text, |ids, out| {
                scratch.push(ids);
                scratch.evaluate(self, out)
            })
            .map_err(|_| ScanError)
    }

    /// Collect the SDK's exact windows, including emoji removal, then evaluate
    /// consecutive windows together. Each window retains its own positions and
    /// attention mask. Replay into the original decoder only on an exact match.
    pub fn history(&self, texts: &[&str]) -> Result<Vec<Vec<Span>>, ScanError> {
        if texts.len() == 1 {
            return Ok(vec![self.detect(texts[0])?]);
        }
        let mut windows = Vec::new();
        let mut ends = Vec::with_capacity(texts.len());
        for &text in texts {
            self.sdk
                .detect_with_inference(text, |ids, out| {
                    windows.push(ids.to_vec());
                    out.fill(0.);
                    true
                })
                .map_err(|_| ScanError)?;
            ends.push(windows.len());
        }
        let mut scratch = Scratch::default();
        let mut logits = vec![0.; windows.iter().map(Vec::len).sum::<usize>() * TAGS];
        let mut cursor = 0;
        for ids in &windows {
            if scratch.ids.len() + ids.len() > MAX_TOKENS {
                let end = cursor + scratch.ids.len() * TAGS;
                if !scratch.evaluate(self, &mut logits[cursor..end]) {
                    return Err(ScanError);
                }
                cursor = end;
            }
            scratch.push(ids);
        }
        if cursor < logits.len() && !scratch.evaluate(self, &mut logits[cursor..]) {
            return Err(ScanError);
        }
        let (mut index, mut pos) = (0, 0);
        let mut results = Vec::with_capacity(texts.len());
        for (&text, end) in texts.iter().zip(ends) {
            let spans = self
                .sdk
                .detect_with_inference(text, |ids, out| {
                    if index >= end || ids != windows[index] {
                        return false;
                    }
                    out.copy_from_slice(&logits[pos..pos + out.len()]);
                    pos += out.len();
                    index += 1;
                    true
                })
                .map_err(|_| ScanError)?;
            if index != end {
                return Err(ScanError);
            }
            results.push(spans);
        }
        if pos != logits.len() {
            return Err(ScanError);
        }
        Ok(results)
    }
}
