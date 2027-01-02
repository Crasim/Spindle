use kernels::{attend, gelu, linear};
const H: usize = 384;
const TILE: usize = 16;

fn norm(x: &mut [f32], params: &[f32]) {
    let (gamma, beta) = params.split_at(H);
    for row in x.chunks_exact_mut(H) {
        let mean = row.iter().sum::<f32>() / H as f32;
        let variance = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / H as f32;
        let scale = 1.0 / (variance + 1e-5).sqrt();
        for ((v, g), b) in row.iter_mut().zip(gamma).zip(beta) {
            *v = (*v - mean) * scale * g + b;
        }
    }
}

// The laboratory ABI and the embedded scanner call this same implementation.
#[allow(clippy::too_many_arguments)]
fn forward(
    ids: &[u64],
    sequences: &[usize],
    w: &[f32],
    offsets: &[u64],
    x: &mut [f32],
    tmp: &mut [f32],
    q: &mut [f32],
    k: &mut [f32],
    v: &mut [f32],
    ctx: &mut [f32],
    ff: &mut [f32],
    logits: &mut [f32],
) -> bool {
    let n = ids.len();
    let nw = w.len();
    if !valid_batch(sequences, n) || offsets.len() != 13 {
        return false;
    }
    let lengths = [
        35298 * 32,
        33 * H,
        (n + 2) * H,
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
    if offsets
        .iter()
        .zip(lengths)
        .any(|(&o, len)| (o as usize).saturating_add(len) > nw)
    {
        return false;
    }
    let p = |i: usize| &w[offsets[i] as usize..];
    for (row, &id) in ids.iter().enumerate() {
        if id == 1 || id >= 35298 {
            return false;
        }
        let start = id as usize * 32;
        tmp[row * 32..row * 32 + 32].copy_from_slice(&p(0)[start..start + 32]);
    }
    linear(&tmp[..n * 32], p(1), x, 32, H);
    // Projection and normalization are independent per row. Position
    // embeddings and attention must restart at every sequence boundary.
    let mut start = 0;
    for &len in sequences {
        let end = start + len * H;
        for (a, b) in x[start..end].iter_mut().zip(&p(2)[2 * H..]) {
            *a += b;
        }
        start = end;
    }
    norm(x, p(3));
    for _ in 0..4 {
        linear(x, p(4), q, H, H);
        linear(x, p(5), k, H, H);
        linear(x, p(6), v, H, H);
        let mut start = 0;
        for &len in sequences {
            let end = start + len * H;
            attend(
                &q[start..end],
                &k[start..end],
                &v[start..end],
                &mut ctx[start..end],
                &mut ff[..len * 1536],
            );
            start = end;
        }
        linear(ctx, p(7), tmp, H, H);
        for (a, b) in x.iter_mut().zip(tmp.iter()) {
            *a += b;
        }
        norm(x, p(8));
        linear(x, p(9), ff, H, 1536);
        for y in ff.iter_mut() {
            *y = gelu(*y);
        }
        linear(ff, p(10), tmp, 1536, H);
        for (a, b) in x.iter_mut().zip(tmp.iter()) {
            *a += b;
        }
        norm(x, p(11));
    }
    linear(x, p(12), logits, H, 32);
    true
}

fn valid_batch(sizes: &[usize], n: usize) -> bool {
    (1..=256).contains(&n)
        && sizes.len() <= n
        && sizes.iter().all(|s| (1..=n).contains(s))
        && sizes.iter().sum::<usize>() == n
}

#[test]
fn batch_lengths_must_partition_the_input() {
    assert!(valid_batch(&[7, 1, 248], 256));
    assert!(!valid_batch(&[1, 0, 7], 8));
    assert!(!valid_batch(&[1, usize::MAX], 8));
    assert!(!valid_batch(&[3, 6], 8));
    assert!(!valid_batch(&[6], 8));
    assert!(!valid_batch(&[257], 257));
}
