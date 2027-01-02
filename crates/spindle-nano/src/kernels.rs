//! CPU kernels for Nano. The same implementation computes projections and attention.
use super::{H, TILE};

// LLVM can vectorize the 16 independent columns. Keep the row count constant
// inside the reduction so each loaded weight is shared across R accumulators.
#[inline(always)]
fn tile<const R: usize, const FUSED: bool>(
    input: &[f32],
    weights: &[[f32; TILE]],
    bias: &[f32; TILE],
    output: &mut [f32],
    cols: usize,
) {
    let mut sums = [*bias; R];
    let inner = weights.len();
    let rows: [&[f32]; R] = std::array::from_fn(|r| &input[r * inner..(r + 1) * inner]);
    for (j, w) in weights.iter().enumerate() {
        for r in 0..R {
            let x = rows[r][j];
            for c in 0..TILE {
                sums[r][c] = if FUSED {
                    x.mul_add(w[c], sums[r][c])
                } else {
                    x * w[c] + sums[r][c]
                };
            }
        }
    }
    for r in 0..R {
        output[r * cols..r * cols + TILE].copy_from_slice(&sums[r]);
    }
}

// Dispatch once per matrix. Preserve the generic binary for CPUs without FMA.
pub(super) fn linear(input: &[f32], params: &[f32], output: &mut [f32], inner: usize, cols: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // ThinLTO can scalarize auto-vectorized loops when the final app
        // optimizes for size. Express the two vector widths explicitly.
        macro_rules! vector_kernel {
            ($name:ident, $features:literal, $rows:literal, $width:literal, $load:ident,
             $store:ident, $splat:ident, $fma:ident) => {
                #[target_feature(enable = $features)]
                fn $name(
                    input: &[f32],
                    params: &[f32],
                    output: &mut [f32],
                    inner: usize,
                    cols: usize,
                ) {
                    let n = input.len() / inner;
                    let (matrix, bias) = params.split_at(inner * cols);
                    for (block, weights) in
                        matrix.as_chunks::<TILE>().0.chunks_exact(inner).enumerate()
                    {
                        let bias = &bias.as_chunks::<TILE>().0[block];
                        let mut row = 0;
                        macro_rules! run {
                            ($r:expr) => {
                                while row + $r <= n {
                                    // SAFETY: all loads/stores use complete 16-float
                                    // arrays. The two widths divide TILE exactly.
                                    let base = std::array::from_fn::<_, { TILE / $width }, _>(
                                        |i| unsafe { $load(bias.as_ptr().add(i * $width)) },
                                    );
                                    let mut sums = [base; $r];
                                    let rows: [&[f32]; $r] = std::array::from_fn(|r| {
                                        &input[(row + r) * inner..(row + r + 1) * inner]
                                    });
                                    for (j, w) in weights.iter().enumerate() {
                                        let vecs = std::array::from_fn::<_, { TILE / $width }, _>(
                                            |i| unsafe { $load(w.as_ptr().add(i * $width)) },
                                        );
                                        for r in 0..$r {
                                            let x = $splat(rows[r][j]);
                                            for i in 0..TILE / $width {
                                                sums[r][i] = $fma(x, vecs[i], sums[r][i]);
                                            }
                                        }
                                    }
                                    for r in 0..$r {
                                        let offset = (row + r) * cols + block * TILE;
                                        let dst = &mut output[offset..offset + TILE];
                                        for i in 0..TILE / $width {
                                            // SAFETY: dst has exactly TILE floats.
                                            unsafe {
                                                $store(
                                                    dst.as_mut_ptr().add(i * $width),
                                                    sums[r][i],
                                                );
                                            }
                                        }
                                    }
                                    row += $r;
                                }
                            };
                        }
                        run!($rows);
                        run!(4);
                        run!(2);
                        run!(1);
                    }
                }
            };
        }
        vector_kernel!(
            wide,
            "avx512f,fma",
            8,
            16,
            _mm512_loadu_ps,
            _mm512_storeu_ps,
            _mm512_set1_ps,
            _mm512_fmadd_ps
        );
        vector_kernel!(
            avx,
            "avx2,fma",
            6,
            8,
            _mm256_loadu_ps,
            _mm256_storeu_ps,
            _mm256_set1_ps,
            _mm256_fmadd_ps
        );
        // Test builds can cap the available feature set, never force unsupported instructions.
        if !cfg!(nano_portable) && is_x86_feature_detected!("fma") {
            if !cfg!(nano_avx2_only) && is_x86_feature_detected!("avx512f") {
                // SAFETY: both features are checked above, including OS support.
                return unsafe { wide(input, params, output, inner, cols) };
            }
            if is_x86_feature_detected!("avx2") {
                // SAFETY: both features are checked above.
                return unsafe { avx(input, params, output, inner, cols) };
            }
        }
    }
    matmul::<
        4,
        { !cfg!(nano_portable) && cfg!(any(target_arch = "aarch64", target_feature = "fma")) },
    >(input, params, output, inner, cols)
}

#[inline(always)]
fn matmul<const BLOCK: usize, const FUSED: bool>(
    input: &[f32],
    params: &[f32],
    output: &mut [f32],
    inner: usize,
    cols: usize,
) {
    debug_assert_eq!(cols % TILE, 0);
    debug_assert_eq!(input.len() % inner, 0);
    debug_assert_eq!(output.len(), input.len() / inner * cols);
    let (matrix, bias) = params.split_at(inner * cols);
    let n = input.len() / inner;
    for (block, weights) in matrix.as_chunks::<TILE>().0.chunks_exact(inner).enumerate() {
        let bias = &bias.as_chunks::<TILE>().0[block];
        let mut row = 0;
        macro_rules! run {
            ($r:expr) => {
                while row + $r <= n {
                    tile::<$r, FUSED>(
                        &input[row * inner..],
                        weights,
                        bias,
                        &mut output[row * cols + block * TILE..],
                        cols,
                    );
                    row += $r;
                }
            };
        }
        // Handle partial tiles with real rows only. AVX2 has fewer registers.
        run!(BLOCK);
        if BLOCK > 4 {
            run!(4);
        }
        run!(2);
        run!(1);
    }
}

// Process one head at a time. q*k^T and softmax(scores)*v are both
// matrix products. Repack the head into the feed-forward buffer, which
// is idle here. Even with padding, the scratch fits for 1..=256 tokens.
pub(super) fn attend(q: &[f32], k: &[f32], v: &[f32], out: &mut [f32], scratch: &mut [f32]) {
    let n = q.len() / H;
    let width = n.next_multiple_of(TILE);
    let (query, scratch) = scratch.split_at_mut(n * 32);
    let (keys, scratch) = scratch.split_at_mut(width * 32 + width);
    let (values, scratch) = scratch.split_at_mut(width * 32 + 32);
    let (scores, scratch) = scratch.split_at_mut(n * width);
    let dst = &mut scratch[..n * 32];
    // Constant zero bias and zero padding. Real positions are overwritten
    // for each head. Exclude padded positions from the softmax entirely.
    keys.fill(0.);
    values.fill(0.);
    for head in (0..H).step_by(32) {
        for r in 0..n {
            let src = r * H + head;
            query[r * 32..][..32].copy_from_slice(&q[src..][..32]);
            let offset = r / TILE * 32 * TILE + r % TILE;
            for c in 0..32 {
                keys[offset + c * TILE] = k[src + c];
            }
            for half in 0..2 {
                values[(half * width + r) * TILE..][..TILE]
                    .copy_from_slice(&v[src + half * TILE..][..TILE]);
            }
        }
        linear(query, keys, scores, 32, width);
        for row in scores.chunks_exact_mut(width) {
            // Apply the scale after subtracting the maximum to keep
            // exponentiation stable without writing a second score matrix.
            let peak = row[..n].iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let mut denom = 0.;
            for s in &mut row[..n] {
                *s = ((*s - peak) * 0.1767767).exp();
                denom += *s;
            }
            let inv = 1. / denom;
            for s in &mut row[..n] {
                *s *= inv;
            }
            row[n..].fill(0.);
        }
        linear(scores, values, dst, width, 32);
        for (y, x) in out.chunks_exact_mut(H).zip(dst.chunks_exact(32)) {
            y[head..head + 32].copy_from_slice(x);
        }
    }
}

// Evaluate GELU using the complementary form of A&S 7.1.28, as in
// the Blood implementation. Avoid the scalar exp call for every activation.
#[inline(always)]
pub(super) fn gelu(x: f32) -> f32 {
    let t = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
    let mut p = 0.0000430638f32;
    for c in [
        0.0002765672,
        0.0001520143,
        0.0092705272,
        0.0422820123,
        0.0705230784,
        1.,
    ] {
        p = p * t + c;
    }
    // Four squarings raise the polynomial to the sixteenth power.
    for _ in 0..4 {
        p *= p;
    }
    x.max(0.) - 0.5 * x.abs() / p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference;

    fn samples(n: usize, seed: usize) -> Vec<f32> {
        (0..n)
            .map(|i| ((i * seed % 257) as f32 - 128.) / 128.)
            .collect()
    }

    fn check(actual: &[f32], expected: &[f32], limit: f32) {
        assert_eq!(actual.len(), expected.len());
        for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
            assert!((a - b).abs() < limit, "difference at {i}: {a} vs {b}");
        }
    }

    #[test]
    fn all_row_counts_and_tails_match_original() {
        let params = samples(33 * 48, 71);
        for n in 1..=25 {
            let input = samples(n * 32, 13);
            let mut expected = vec![0.; n * 48];
            reference::linear(&input, &params, &mut expected, 32, 48);
            for apply in [
                linear,
                matmul::<4, false>,
                matmul::<4, true>,
                matmul::<6, true>,
                matmul::<8, true>,
            ] {
                let mut actual = vec![f32::NAN; n * 48];
                apply(&input, &params, &mut actual, 32, 48);
                check(&actual, &expected, 1e-5);
            }
        }
    }

    #[test]
    fn head_padding_and_reused_scratch_do_not_change_attention() {
        for n in [1, 5, 15, 16, 17, 31, 32, 33, 127, 255, 256] {
            let q = samples(n * H, 37);
            let k = samples(n * H, 13);
            let v = samples(n * H, 101);
            let mut expected = vec![0.; n * H];
            let mut actual = vec![f32::NAN; n * H];
            let mut scratch = vec![f32::NAN; n * 1536];
            for (a, b) in [(&q, &k), (&k, &q)] {
                reference::attend(a, b, &v, &mut expected, &mut vec![0.; n]);
                attend(a, b, &v, &mut actual, &mut scratch);
                check(&actual, &expected, 1e-5);
            }
        }
    }

    #[test]
    fn gelu_tracks_original_on_positive_and_negative_inputs() {
        for i in -16000..=16000 {
            let x = i as f32 / 1000.;
            assert!((gelu(x) - reference::gelu(x)).abs() < 3e-6, "GELU at {x}");
        }
    }
}
