//! Rust CPU inference on packed Nano tensors. Build with --cfg nano_reference
//! to compare the original arithmetic using exactly the same host and buffers.
//! Standalone benchmark library only. No ONNX engine, network or model downloads.
use std::slice::{from_raw_parts, from_raw_parts_mut};

include!("../../crates/spindle-nano/src/forward.rs");

#[cfg_attr(nano_reference, path = "baseline/rust_cpu.rs")]
#[cfg_attr(not(nano_reference), path = "../../crates/spindle-nano/src/kernels.rs")]
mod kernels;

#[cfg(all(test, not(nano_reference)))]
#[path = "baseline/rust_cpu.rs"]
mod reference;

/// # Safety
/// The evaluation host supplies valid, aligned, nonoverlapping arrays of the
/// declared lengths. The read-only arrays stay alive through the call.
/// With --cfg nano_batch, provide one length per independent sequence.
/// The separate symbol prevents single-message hosts from using this ABI.
#[cfg_attr(not(nano_batch), unsafe(no_mangle))]
#[cfg_attr(nano_batch, unsafe(export_name = "spindle_nano_batch"))]
pub unsafe extern "C" fn spindle_nano(
    token: *const u64,
    n: usize,
    pack: *const f32,
    nw: usize,
    index: *const u64,
    ni: usize,
    x: *mut f32,
    nx: usize,
    tmp: *mut f32,
    nt: usize,
    q: *mut f32,
    nq: usize,
    k: *mut f32,
    nk: usize,
    v: *mut f32,
    nv: usize,
    ctx: *mut f32,
    nc: usize,
    ff: *mut f32,
    nf: usize,
    logits: *mut f32,
    nl: usize,
    #[cfg(nano_batch)] sizes: *const usize,
    #[cfg(nano_batch)] count: usize,
) -> i32 {
    if !(1..=256).contains(&n)
        || ni != 13
        || [nx, nt, nq, nk, nv, nc] != [n * H; 6]
        || nf != n * 1536
        || nl != n * 32
    {
        return 0;
    }
    #[cfg(nano_batch)]
    let sequences = {
        if count == 0 || count > n || sizes.is_null() {
            return 0;
        }
        let sizes = unsafe { from_raw_parts(sizes, count) };
        if !valid_batch(sizes, n) {
            return 0;
        }
        sizes
    };
    #[cfg(not(nano_batch))]
    let sequences = &[n];
    let (ids, w, offsets, x, tmp, q, k, v, ctx, ff, logits) = unsafe {
        (
            from_raw_parts(token, n),
            from_raw_parts(pack, nw),
            from_raw_parts(index, ni),
            from_raw_parts_mut(x, nx),
            from_raw_parts_mut(tmp, nt),
            from_raw_parts_mut(q, nq),
            from_raw_parts_mut(k, nk),
            from_raw_parts_mut(v, nv),
            from_raw_parts_mut(ctx, nc),
            from_raw_parts_mut(ff, nf),
            from_raw_parts_mut(logits, nl),
        )
    };
    forward(ids, sequences, w, offsets, x, tmp, q, k, v, ctx, ff, logits) as i32
}
