//! Spindle-specific bindings. The SDK retains ownership of token boundaries,
//! emoji handling, overlap selection, BIO decoding and UTF-8 offset mapping.
use super::*;
use std::ffi::c_void;

type Run = unsafe extern "C" fn(*mut c_void, *const i32, usize, *mut f32) -> c_int;
extern "C" {
    fn pii_spindle_pack(model: *const ffi::pii_model, dst: *mut f32, count: usize) -> c_int;
    fn pii_spindle_detect(
        model: *const ffi::pii_model,
        text: *const c_char,
        len: usize,
        options: *const ffi::pii_options,
        out: *mut *mut ffi::pii_span,
        count: *mut usize,
        run: Run,
        context: *mut c_void,
    ) -> c_int;
}

unsafe extern "C" fn invoke<F: FnMut(&[i32], &mut [f32]) -> bool>(
    context: *mut c_void,
    ids: *const i32,
    n: usize,
    logits: *mut f32,
) -> c_int {
    if !(1..=256).contains(&n) {
        return 0;
    }
    // SAFETY: C calls us synchronously and serially on this thread with one
    // complete window and an initialized, disjoint 256 x 27 output buffer.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let run = &mut *context.cast::<F>();
        run(
            std::slice::from_raw_parts(ids, n),
            std::slice::from_raw_parts_mut(logits, n * 27),
        )
    }))
    .unwrap_or(false) as c_int
}

impl Redactor {
    /// Fill a caller-owned pack only if the model and tensor layout match.
    pub fn pack_nano(&self, dst: &mut [f32]) -> bool {
        // SAFETY: the core checks the exact writable float count before packing.
        unsafe { pii_spindle_pack(self.model, dst.as_mut_ptr(), dst.len()) == 1 }
    }

    /// Run the ordinary SDK pipeline with a per-call window evaluator.
    /// Returning false from the evaluator aborts the complete detection.
    pub fn detect_with_inference<F>(&self, text: &str, mut run: F) -> Result<Vec<Span>>
    where
        F: FnMut(&[i32], &mut [f32]) -> bool,
    {
        let options = self.options();
        let (mut out, mut n) = (ptr::null_mut(), 0usize);
        // SAFETY: all pointers remain live until return, including the exclusive
        // borrow of run. No callback pointer or context is retained by C.
        let code = unsafe {
            pii_spindle_detect(
                self.model,
                text.as_ptr().cast(),
                text.len(),
                &options,
                &mut out,
                &mut n,
                invoke::<F>,
                (&mut run as *mut F).cast(),
            )
        };
        Self::take(code, out, n)
    }
}
