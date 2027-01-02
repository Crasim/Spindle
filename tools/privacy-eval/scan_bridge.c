// Lab-only adapter for newmean-pii 1.7.4. Compile this file instead of api.c.
// Both paths share the same tokenizer, window overlap, decoding and byte ranges.
// Only the forward pass changes. Never install this DLL in Spindle.
#include <string.h>
#include "internal.h"

typedef int32_t (*forward_fn)(
    const uint64_t *, size_t, const float *, size_t, const uint64_t *, size_t,
    float *, size_t, float *, size_t, float *, size_t, float *, size_t,
    float *, size_t, float *, size_t, float *, size_t, float *, size_t);

typedef struct {
    forward_fn forward;
    const float *weights;
    size_t count;
    const uint64_t *offsets;
    size_t windows;
} scan_state;

// Synchronous calls only. No application globals or edits to the SDK checkout.
static _Thread_local scan_state *current;

static const float *scan_window(const pii_engine *m, pii_ws *w, const int32_t *ids, int n) {
    if (!current) return NULL;
    ++current->windows;
    if (!current->forward) return pii_engine_run(m, w, ids, n);
    if (n < 1 || n > PII_WINDOW || n > w->cap || m->H != 384 || m->I != 1536 ||
        m->T != 27 || m->cls.Np < 32 || m->V != 35298) return NULL;
    uint64_t tokens[PII_WINDOW];
    for (int i = 0; i < n; ++i) tokens[i] = (uint64_t)ids[i];
    size_t width = (size_t)n * 384;
    if (current->forward(tokens, n, current->weights, current->count, current->offsets, 13,
                         w->x, width, w->x2, width, w->q, width, w->k, width, w->v, width,
                         w->ctx, width, w->ff, n * 1536, w->logits, n * 32) != 1) return NULL;
    // Rust pads the final projection to 32. Newmean consumes 27 real labels.
    for (int i = 1; i < n; ++i)
        memmove(w->logits + i * 27, w->logits + i * 32, 27 * sizeof(float));
    return w->logits;
}

#define pii_engine_run scan_window
#include "api.c"
#undef pii_engine_run

PII_API int lab_detect(const pii_model *model, const char *text, size_t len, scan_state *state,
                       pii_span **spans, size_t *count) {
    if (current || !state || !state->weights || !state->offsets) return PII_ERR_ARG;
    state->windows = 0;
    current = state;
    int status = pii_detect(model, text, len, NULL, spans, count);
    current = NULL;
    return status;
}
