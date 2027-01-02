//! Original one-row Rust implementation retained for A/B testing.
use super::{H, TILE};
// The innermost loop operates on independent outputs so LLVM can vectorize it
// without reordering any neuron's reduction.
pub(super) fn linear(input: &[f32], params: &[f32], output: &mut [f32], inner: usize, cols: usize) {
    let (matrix, bias) = params.split_at(inner * cols);
    for (block, weights) in matrix.chunks_exact(TILE * inner).enumerate() {
        let column = block * TILE;
        for (row, dst) in input.chunks_exact(inner).zip(output.chunks_exact_mut(cols)) {
            let mut tile: [f32; TILE] = bias[column..column + TILE].try_into().unwrap();
            for (&value, w) in row.iter().zip(weights.chunks_exact(TILE)) {
                for c in 0..TILE {
                    tile[c] += value * w[c];
                }
            }
            dst[column..column + TILE].copy_from_slice(&tile);
        }
    }
}

pub(super) fn attend(q: &[f32], k: &[f32], v: &[f32], out: &mut [f32], scores: &mut [f32]) {
    let scores = &mut scores[..q.len() / H];
    for head in (0..H).step_by(32) {
        for (query, dest) in q.chunks_exact(H).zip(out.chunks_exact_mut(H)) {
            let mut peak = f32::NEG_INFINITY;
            let query = &query[head..head + 32];
            for (key, score) in k.chunks_exact(H).zip(scores.iter_mut()) {
                let key = &key[head..head + 32];
                *score = query.iter().zip(key).map(|(a, b)| a * b).sum::<f32>() * 0.1767767;
                peak = peak.max(*score);
            }
            let mut denom = 0.0;
            for s in scores.iter_mut() {
                *s = (*s - peak).exp();
                denom += *s;
            }
            let d = &mut dest[head..head + 32];
            d.fill(0.);
            for (value, score) in v.chunks_exact(H).zip(scores.iter()) {
                let p = score / denom;
                let value = &value[head..head + 32];
                for c in 0..32 {
                    d[c] += value[c] * p;
                }
            }
        }
    }
}

// Abramowitz and Stegun 7.1.26 for erf in GELU.
pub(super) fn gelu(x: f32) -> f32 {
    let z = x * std::f32::consts::FRAC_1_SQRT_2;
    let t = 1. / (1. + 0.3275911 * z.abs());
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t
        + 0.254829592)
        * t;
    let erf = (1. - poly * (-z * z).exp()).copysign(z);
    0.5 * x * (1. + erf)
}
