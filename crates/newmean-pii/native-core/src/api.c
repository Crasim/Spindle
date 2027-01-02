// Public API: loading, detect (windows, best tag per token, BIO spans, merging; port of js/src/decode.ts and the
// combine step of js/src/redactor.ts), grapheme snapping, table mode and tokenize.
#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "internal.h"
#include "word_tables.h"
#include "edge_tables.h"

// Spindle extension. Only a stack copy has a callback, scoped to one detect call.
typedef int (*spindle_run)(void *, const int32_t *, size_t, float *);
struct pii_model {
  pii_engine eng;
  pii_tok *tok;
  spindle_run run;
  void *context;
};

#define N_TAGS (1 + 2 * PII_LABEL_COUNT)  // O, then B-/I- per label in label order
_Static_assert(PII_LABELS_ALL == (1u << PII_LABEL_COUNT) - 1, "PII_LABELS_ALL");
_Static_assert(PII_LABELS_LEVEL1 == (PII_LABELS_ALL & ~(PII_LABEL_BIT(PII_PERSON_L2) | PII_LABEL_BIT(PII_URL_L2))), "PII_LABELS_LEVEL1");

static const char *const LABEL_NAMES[PII_LABEL_COUNT] = {"PERSON", "PERSON_L2", "EMAIL", "PHONE", "ADDRESS", "ID_NUMBER", "FINANCIAL",
                                                   "ORG", "USERNAME", "URL", "URL_L2", "DATE_OF_BIRTH", "SECRET"};

const char *pii_version(void) { return PII_VERSION; }

const char *pii_strerror(int code) {
  switch (code) {
    case PII_OK: return "ok";
    case PII_ERR_ARG: return "invalid argument";
    case PII_ERR_NOMEM: return "out of memory";
    case PII_ERR_MODEL: return "model failed";
    default: return "unknown error";
  }
}

const char *pii_label_name(int label) { return label >= 0 && label < PII_LABEL_COUNT ? LABEL_NAMES[label] : NULL; }

int pii_label_from_name(const char *name) {
  if (!name) return -1;
  for (int i = 0; i < PII_LABEL_COUNT; i++)
    if (strcmp(name, LABEL_NAMES[i]) == 0) return i;
  return -1;
}

static int family(int label) { return label == PII_PERSON_L2 ? PII_PERSON : label == PII_URL_L2 ? PII_URL : label; }

void pii_options_init(pii_options *o) {
  if (!o) return;
  memset(o, 0, sizeof *o);
  o->struct_size = sizeof *o;
  o->labels = PII_LABELS_ALL;
  o->extra_unit = PII_UNIT_UTF8;
  o->whole_words = 1;
}

pii_model *pii_model_load(const uint8_t *onnx, size_t onnx_len, const uint8_t *tok_json, size_t tok_len, char *err, size_t errlen) {
  if (err && errlen) err[0] = 0;
  if (!onnx || !tok_json) {
    pii_set_err(err, errlen, "no model or tokenizer data");
    return NULL;
  }
  pii_model *m = calloc(1, sizeof *m);
  if (!m) {
    pii_set_err(err, errlen, "out of memory");
    return NULL;
  }
  uint8_t *image;
  size_t len;
  if (pii_onnx_to_piiw(onnx, onnx_len, &image, &len, err, errlen)) {
    free(m);
    return NULL;
  }
  int rc = pii_engine_load(&m->eng, image, len);
  if (rc) {
    pii_aligned_free(image);
    free(m);
    pii_set_err(err, errlen, "unsupported model file (code %d)", rc);
    return NULL;
  }
  if (m->eng.T != N_TAGS || pii_engine_max_len(&m->eng) < PII_WINDOW) {
    pii_set_err(err, errlen, "model has %d tags and %d positions, expected %d tags and at least %d", m->eng.T,
                pii_engine_max_len(&m->eng), N_TAGS, PII_WINDOW);
    pii_model_free(m);
    return NULL;
  }
  m->tok = pii_tok_load(tok_json, tok_len, err, errlen);
  if (!m->tok) {
    pii_model_free(m);
    return NULL;
  }
  return m;
}

void pii_model_free(pii_model *m) {
  if (!m) return;
  pii_engine_free(&m->eng);
  pii_tok_free(m->tok);
  free(m);
}

void pii_model_get_info(const pii_model *m, pii_model_info *info) {
  if (!m || !info) return;
  info->hidden = m->eng.H;
  info->layers = m->eng.NL;
  info->layer_applications = m->eng.NA;
  info->vocab = m->eng.V;
  info->max_tokens = pii_engine_max_len(&m->eng);
  info->tags = m->eng.T;
  info->embedding_kind = m->eng.kind;
}

// ---------------------------------------------------------------- spans
// Comparators get the text's UTF-16 offsets (or NULL: code points); only lengths depend on them.
static int cmp_start(const pii_cspan *a, const pii_cspan *b, const size_t *u16) {
  (void)u16;
  return a->start < b->start ? -1 : a->start > b->start;
}
static int cmp_start_end_desc(const pii_cspan *a, const pii_cspan *b, const size_t *u16) {
  (void)u16;
  if (a->start != b->start) return a->start < b->start ? -1 : 1;
  return a->end > b->end ? -1 : a->end < b->end;
}
// Longest first, in UTF-16 units like redactor.ts (an emoji counts 2).
static int cmp_len_desc(const pii_cspan *a, const pii_cspan *b, const size_t *u16) {
  size_t la = u16 ? u16[a->end] - u16[a->start] : a->end - a->start, lb = u16 ? u16[b->end] - u16[b->start] : b->end - b->start;
  return la > lb ? -1 : la < lb;
}

// Stable sort (Array.prototype.sort is stable): bottom-up merge sort, insertion sort for short lists (or without memory).
// Model spans plus many pattern spans of a long text would make insertion sort quadratic.
static void sort_spans(pii_cspan *s, size_t n, int (*cmp)(const pii_cspan *, const pii_cspan *, const size_t *),
                       const size_t *u16) {
  pii_cspan *tmp = n > 32 ? malloc(n * sizeof *tmp) : NULL;
  if (tmp) {
    for (size_t w = 1; w < n; w *= 2)
      for (size_t lo = 0; lo + w < n; lo += 2 * w) {
        const size_t mid = lo + w, hi = n - lo > 2 * w ? lo + 2 * w : n;
        memcpy(tmp, s + lo, w * sizeof *tmp);
        size_t a = 0, b = mid, o = lo;
        while (a < w && b < hi) s[o++] = cmp(&s[b], &tmp[a], u16) < 0 ? s[b++] : tmp[a++];
        while (a < w) s[o++] = tmp[a++];
      }
    free(tmp);
    return;
  }
  for (size_t i = 1; i < n; i++) {
    pii_cspan x = s[i];
    size_t j = i;
    for (; j > 0 && cmp(&x, &s[j - 1], u16) < 0; j--) s[j] = s[j - 1];
    s[j] = x;
  }
}

// text.slice(a, b).trim() === ""
static int blank(const pii_text *t, size_t a, size_t b) {
  for (size_t i = a; i < b && i < t->n; i++)
    if (!pii_is_js_space(t->cp[i])) return 0;
  return 1;
}

// Same-label spans separated only by whitespace (or overlapping) are merged (decode.ts mergeAdjacent).
static size_t merge_adjacent(pii_cspan *s, size_t n, const pii_text *t) {
  sort_spans(s, n, cmp_start, NULL);
  size_t k = 0;
  for (size_t i = 0; i < n; i++) {
    if (k && s[k - 1].label == s[i].label && blank(t, s[k - 1].end, s[i].start)) {
      if (s[i].end > s[k - 1].end) s[k - 1].end = s[i].end;
    } else s[k++] = s[i];
  }
  return k;
}

// Model and extra spans -> masking regions (redactor.ts combine). Writes into out (capacity n); returns the count.
size_t pii_combine(pii_cspan *all, size_t n, uint32_t enabled, const size_t *u16, pii_cspan *out) {
  sort_spans(all, n, cmp_start_end_desc, u16);
  size_t nout = 0;
  for (size_t g0 = 0; g0 < n;) {
    size_t g1 = g0 + 1, end = all[g0].end;
    while (g1 < n && all[g1].start < end) {
      if (all[g1].end > end) end = all[g1].end;
      g1++;
    }
    // model spans by length (longest first), then extra spans of families no model span has
    pii_cspan *g = all + g0;
    size_t gn = g1 - g0, nm = 0;
    for (size_t i = 0; i < gn; i++)
      if (g[i].source == PII_SOURCE_MODEL) {
        pii_cspan x = g[i];
        memmove(g + nm + 1, g + nm, (i - nm) * sizeof x);
        g[nm++] = x;
      }
    sort_spans(g, nm, cmp_len_desc, u16);
    uint32_t fam = 0;
    for (size_t i = 0; i < nm; i++) fam |= 1u << family(g[i].label);
    int first = -1, has_model = 0, has_extra = 0;
    size_t s = 0, e = 0;
    for (size_t i = 0; i < gn; i++) {
      const pii_cspan *x = &g[i];
      if (x->source != PII_SOURCE_MODEL && (fam >> x->label & 1)) continue;
      if (!(enabled >> x->label & 1)) continue;
      if (first < 0) {
        first = x->label;
        s = x->start;
        e = x->end;
      }
      if (x->start < s) s = x->start;
      if (x->end > e) e = x->end;
      if (x->source == PII_SOURCE_MODEL) has_model = 1;
      else has_extra = 1;
    }
    if (first >= 0) {  // key fields zero, as in every span that is not a block region
      out[nout++] = (pii_cspan){.start = s, .end = e, .label = first,
                                .source = (has_model ? PII_SOURCE_MODEL : 0) | (has_extra ? PII_SOURCE_REGEX : 0)};
    }
    g0 = g1;
  }
  return nout;
}

// Index of the code point that contains unit offset x (offsets[] has n + 1 increasing entries).
static size_t to_cp(const size_t *offsets, size_t n, size_t x) {
  size_t lo = 0, hi = n;
  while (lo < hi) {
    size_t mid = (lo + hi + 1) / 2;
    if (offsets[mid] <= x) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

// ---------------------------------------------------------------- merge winners
// Whether span x (original length xlen) replaces the winner w (original length wlen) of a merged group: a block span beats
// every other span and the smaller key wins among block spans (the precedence rule); otherwise the longer original span
// (ties keep the earlier one).
static int wins(const pii_cspan *x, size_t xlen, const pii_cspan *w, size_t wlen) {
  const int xb = x->source == PII_SOURCE_BLOCK, wb = w->source == PII_SOURCE_BLOCK;
  if (xb != wb) return xb;
  return xb ? pii_key_less(x, w) : xlen > wlen;
}
// The winner's label, source and key into a group's span.
static void take(pii_cspan *dst, const pii_cspan *src) {
  dst->label = src->label;
  dst->source = src->source;
  dst->key_start = src->key_start;
  dst->key_len = src->key_len;
  dst->key_index = src->key_index;
}

// ---------------------------------------------------------------- grapheme snapping
// One forward walk over the clusters (spans are sorted and non-overlapping, so starts and ends only move forward). Empty
// spans are kept as they are. With cells, a span inside a cell is clamped to its value range after widening, so a cell value
// that starts or ends inside a cluster (a leading U+0301, a trailing U+0600) never takes in a delimiter or quote.
size_t pii_snap_graphemes(pii_cspan *s, size_t n, const uint32_t *cp, size_t ncp, const pii_cell *cells, size_t ncells) {
  size_t cs = 0, ce = 0, k = 0, win = 0, j = 0;  // current cluster [cs, ce); win: original length of the last output's label span
  for (size_t i = 0; i < n; i++) {
    const pii_cspan x = s[i];
    const size_t len = x.end - x.start;
    size_t a = x.start, b = x.end;
    if (x.start < x.end) {
      while (ce <= x.start && ce < ncp) cs = ce, ce = pii_grapheme_end(cp, cs, ncp);
      if (x.start < ce) a = cs;  // the cluster that contains the start
      while (ce < x.end && ce < ncp) cs = ce, ce = pii_grapheme_end(cp, cs, ncp);
      if (ce > b) b = ce;  // the end of the cluster that contains x.end - 1
      if (cells) {
        while (j < ncells && cells[j].end <= x.start) j++;  // cells are in text order with increasing ends
        if (j < ncells && cells[j].start <= x.start && x.end <= cells[j].end) {
          if (a < cells[j].start) a = cells[j].start;
          if (b > cells[j].end) b = cells[j].end;
        }
      }
    }
    if (k && a < s[k - 1].end) {
      if (a < s[k - 1].start) s[k - 1].start = a;  // only an empty span before x in x's cluster starts later
      if (b > s[k - 1].end) s[k - 1].end = b;
      if (wins(&x, len, &s[k - 1], win)) {
        take(&s[k - 1], &x);
        win = len;
      }
    } else {
      s[k] = x;
      s[k].start = a;
      s[k].end = b;
      win = len;
      k++;
    }
  }
  return k;
}


// ---------------------------------------------------------------- span edges (valueEdges of js/src/vault.ts)
// The core masks nothing, but rule R2 of the span-edge note (issue #5) judges
// the value the vault would learn from a span, so the cleaner of the vault paths is ported here; the packages keep their own.
static int in_pairs(const uint32_t (*r)[2], size_t n, uint32_t c) {
  size_t lo = 0, hi = n;
  while (lo < hi) {
    const size_t mid = (lo + hi) / 2;
    if (c > r[mid][1]) lo = mid + 1;
    else if (c < r[mid][0]) hi = mid;
    else return 1;
  }
  return 0;
}
// Grapheme_Cluster_Break Extend, ZWJ or SpacingMark; the letters among them; Prepend (edge_tables.h, gen_edges.mjs).
static int edge_extend(uint32_t c) { return in_pairs(PII_EDGE_EXTEND, sizeof PII_EDGE_EXTEND / sizeof *PII_EDGE_EXTEND, c); }
static int edge_prepend(uint32_t c) { return in_pairs(PII_EDGE_PREPEND, sizeof PII_EDGE_PREPEND / sizeof *PII_EDGE_PREPEND, c); }
static int edge_letter(uint32_t c) {
  for (size_t i = 0; i < sizeof PII_EDGE_EXTEND_LETTERS / sizeof *PII_EDGE_EXTEND_LETTERS; i++)
    if (PII_EDGE_EXTEND_LETTERS[i] == c) return 1;
  return 0;
}
static int edge_space(uint32_t c) {
  return (c >= 0x9 && c <= 0xd) || c == 0x20 || c == 0x85 || c == 0xa0 || c == 0x1680 || (c >= 0x2000 && c <= 0x200a) ||
         c == 0x2028 || c == 0x2029 || c == 0x202f || c == 0x205f || c == 0x3000;
}
static int edge_control(uint32_t c) { return (c >= 0x9 && c <= 0xd) || c == 0x85 || c == 0x2028 || c == 0x2029; }
static int edge_stop(uint32_t c) {
  return c == '.' || c == ',' || c == ';' || c == ':' || c == '!' || c == '?' || c == 0x2026 || c == 0x3001 || c == 0x3002 ||
         c == 0xff01 || c == 0xff0c || c == 0xff0e || c == 0xff1a || c == 0xff1b || c == 0xff1f;
}
static int edge_quote(uint32_t c) { return c == '"' || c == '\'' || c == '`'; }
static const uint32_t EDGE_BRACKETS[][2] = {
    {0x28, 0x29},     {0x5b, 0x5d},     {0x7b, 0x7d},     {0x3c, 0x3e},     {0x201c, 0x201d}, {0x2018, 0x2019},
    {0xab, 0xbb},     {0x300c, 0x300d}, {0x300e, 0x300f}, {0xff08, 0xff09}, {0xff3b, 0xff3d}, {0xff5b, 0xff5d},
    {0x3008, 0x3009}, {0x300a, 0x300b}, {0x3010, 0x3011}, {0xff1c, 0xff1e}, {0x3014, 0x3015},
};
#define EDGE_KINDS (sizeof EDGE_BRACKETS / sizeof *EDGE_BRACKETS)
static int opens(uint32_t c) {  // the kind of an opening bracket, or -1
  for (size_t k = 0; k < EDGE_KINDS; k++)
    if (EDGE_BRACKETS[k][0] == c) return (int)k;
  return -1;
}
static int closes(uint32_t c) {  // the kind of a closing bracket, or -1
  for (size_t k = 0; k < EDGE_KINDS; k++)
    if (EDGE_BRACKETS[k][1] == c) return (int)k;
  return -1;
}
// Scripts written without spaces as the vault reads them (NO_SPACE of js/src/vault.ts; not those of word_tables.h).
static const uint32_t VAULT_NO_SPACE[][2] = {
    {0x0e01, 0x0e3a}, {0x0e40, 0x0e4e}, {0x0e81, 0x0ecf}, {0x1000, 0x103f}, {0x1050, 0x108f}, {0x109a, 0x109d},
    {0x1780, 0x17d3}, {0x17d7, 0x17d7}, {0x17dc, 0x17dd}, {0x19e0, 0x19ff}, {0x1a20, 0x1a5e}, {0x1a60, 0x1a7c},
    {0x1a7f, 0x1a7f}, {0x1aa7, 0x1aa7}, {0x1b00, 0x1b4c}, {0x2e80, 0x2fdf}, {0x3005, 0x3005}, {0x3007, 0x3007},
    {0x3021, 0x3029}, {0x3038, 0x303b}, {0x3041, 0x3096}, {0x309d, 0x309f}, {0x30a1, 0x30fa}, {0x30fd, 0x30ff},
    {0x31f0, 0x31ff}, {0x3400, 0x4dbf}, {0x4e00, 0x9fff}, {0xa980, 0xa9c0}, {0xa9cf, 0xa9cf}, {0xa9e0, 0xa9ef},
    {0xa9fa, 0xa9fe}, {0xaa60, 0xaa7f}, {0xf900, 0xfaff}, {0xff66, 0xff6f}, {0xff71, 0xff9d}, {0x1b000, 0x1b16f},
    {0x20000, 0x3347f},
};
static int vault_no_space(uint32_t c) { return in_pairs(VAULT_NO_SPACE, sizeof VAULT_NO_SPACE / sizeof *VAULT_NO_SPACE, c); }
static int syllable(uint32_t c) { return c >= 0xac00 && c <= 0xd7a3; }
// findable of js/src/vault.ts on n code points: 3 or more, or 2 when one is in a script written without spaces or both are
// Hangul syllables.
static int findable(const uint32_t *c, size_t n) {
  return n >= 3 || (n == 2 && (vault_no_space(c[0]) || vault_no_space(c[1]) || (syllable(c[0]) && syllable(c[1]))));
}
// isWord of js/src/vault.ts (Unicode L, N, M and "_"): the word characters, "_", and the scripts written without spaces.
// (the letters of those scripts are not word characters of whole_words; their ranges, NO_SPACE of gen_words.mjs, count as
// word characters here)
static const uint32_t WORD_NO_SPACE[][2] = {
    {0x0e00, 0x0eff}, {0x0f00, 0x0fff}, {0x1000, 0x109f}, {0x1780, 0x17ff}, {0x19e0, 0x19ff}, {0x2e80, 0x2fdf},
    {0x3000, 0x312f}, {0x3190, 0x31ff}, {0x3400, 0x4dbf}, {0x4e00, 0x9fff}, {0xa000, 0xa4cf}, {0xa9e0, 0xa9ff},
    {0xaa60, 0xaa7f}, {0xf900, 0xfaff}, {0xff66, 0xff9f}, {0x16fe0, 0x18cff}, {0x1aff0, 0x1b2ff}, {0x20000, 0x3ffff},
};
static int vault_word(uint32_t c) {
  return c == '_' || pii_word_cp(c) || in_pairs(WORD_NO_SPACE, sizeof WORD_NO_SPACE / sizeof *WORD_NO_SPACE, c);
}
// Rule R3: the end of the cluster at a (before b) when the cleaner may peel it whole (CR LF, or the rest of it Extend, ZWJ or
// SpacingMark characters none of which is a letter), else SIZE_MAX.
static size_t left_cluster(const uint32_t *cp, size_t a, size_t b) {
  if (cp[a] == 0xd && a + 1 < b && cp[a + 1] == 0xa) return a + 2;
  size_t e = a + 1;
  if (edge_control(cp[a])) return e;
  for (; e < b && edge_extend(cp[e]); e++)
    if (edge_letter(cp[e])) return SIZE_MAX;
  return e;
}
// The start of the cluster that ends at b (after a) when the cleaner may peel it whole, else SIZE_MAX; *stop: where the
// walk back over the cluster's marks stopped (the result does not depend on a while that place is after a).
static size_t right_cluster(const uint32_t *cp, size_t a, size_t b, size_t *stop) {
  size_t s = b - 1;
  if (cp[s] == 0xa && s > a && cp[s - 1] == 0xd) return *stop = s - 1;
  int letter = 0;
  while (s > a && edge_extend(cp[s])) letter |= edge_letter(cp[s]), s--;
  *stop = s;
  if (edge_extend(cp[s]) || letter) return SIZE_MAX;
  if (edge_control(cp[s]) && s + 1 < b) return SIZE_MAX;  // a control takes no mark: the cluster at the edge is the marks alone
  if (s > a && edge_prepend(cp[s - 1])) return SIZE_MAX;
  return s;
}

int pii_value_edges(const uint32_t *cp, size_t n, size_t start, size_t end, int label, size_t *oa, size_t *ob) {
  if (start >= end || end > n) return 0;
  const size_t len = end - start, none = SIZE_MAX;
  size_t *partner = malloc(len * sizeof *partner), *prev = malloc(len * sizeof *prev), top[EDGE_KINDS];
  if (!partner || !prev) {
    free(partner), free(prev);
    return -1;
  }
  size_t quotes[3] = {0, 0, 0};  // " ' `
#define QI(c) ((c) == '"' ? 0 : (c) == '\'' ? 1 : 2)
  for (size_t k = 0; k < EDGE_KINDS; k++) top[k] = none;
  for (size_t i = start; i < end; i++) {
    partner[i - start] = none;
    int k;
    if ((k = opens(cp[i])) >= 0) {
      prev[i - start] = top[k];
      top[k] = i;
    } else if ((k = closes(cp[i])) >= 0) {
      if (top[k] != none) {
        const size_t j = top[k];
        top[k] = prev[j - start];
        partner[i - start] = j;
        partner[j - start] = i;
      }
    } else if (edge_quote(cp[i])) quotes[QI(cp[i])]++;
  }
  size_t a = start, b = end, s, e;
  // (right_cluster kept for one b while its walk stopped after a: a long run of marks at the right edge is walked once,
  // however many characters the left edge loses)
  size_t memo_b = none, memo_r = none, memo_stop = 0;
#define RIGHT() (memo_b != b || memo_stop <= a ? (memo_b = b, memo_r = right_cluster(cp, a, b, &memo_stop)) : memo_r)
  while (a < b && (s = RIGHT()) != none && edge_space(cp[s])) b = s;
  while (a < b && (e = left_cluster(cp, a, b)) != none && edge_space(cp[a])) a = e;
  const size_t ws = a, we = b;
  while (a < b && label != PII_SECRET) {
    s = RIGHT();
    const uint32_t last = s != none ? cp[s] : 0xffffffffu;
    if (s != none &&
        (edge_space(last) || (edge_stop(last) && !(last == '.' && label == PII_ORG)) || opens(last) >= 0 ||
         (closes(last) >= 0 && (partner[s - start] == none || partner[s - start] < a)) ||
         (edge_quote(last) && quotes[QI(last)] == 1))) {
      if (edge_quote(last)) quotes[QI(last)] = 0;
      b = s;
      continue;
    }
    e = left_cluster(cp, a, b);
    const uint32_t first = e != none ? cp[a] : 0xffffffffu;
    if (e != none &&
        (edge_space(first) || (edge_stop(first) && first != '.') || closes(first) >= 0 ||
         (opens(first) >= 0 && !(partner[a - start] != none && partner[a - start] < b)) ||
         (edge_quote(first) && quotes[QI(first)] == 1))) {
      if (edge_quote(first)) quotes[QI(first)] = 0;
      a = e;
      continue;
    }
    if (s != none && e != none && e <= s &&
        ((opens(first) >= 0 && partner[a - start] == s) || (edge_quote(first) && last == first && quotes[QI(first)] == 2))) {
      if (edge_quote(first)) quotes[QI(first)] = 0;
      a = e;
      b = s;
      continue;
    }
    if (first == 'b' && b - a >= 2 && edge_quote(cp[a + 1]) && !(a > 0 && vault_word(cp[a - 1]))) {
      const size_t qe = left_cluster(cp, a + 1, b);
      if (qe != none) {
        if (quotes[QI(cp[a + 1])]) quotes[QI(cp[a + 1])]--;
        a = qe;
        continue;
      }
    }
    break;
  }
#undef QI
#undef RIGHT
  free(partner), free(prev);
  if (label == PII_DATE_OF_BIRTH && b - a > 11) {  // an ISO timestamp: cut at the date
    const uint32_t *t = cp + a;
    int stamp = 1;
    for (int i = 0; i < 10 && stamp; i++) stamp = i == 4 || i == 7 ? t[i] == '-' : t[i] >= '0' && t[i] <= '9';
    if (stamp && (t[10] == 'T' || t[10] == 't') && t[11] >= '0' && t[11] <= '9') b = a + 10;
  }
  if (a >= b) return 0;
  if (!(a == ws && b == we) && !findable(cp + a, b - a)) a = ws, b = we;
  *oa = a;
  *ob = b;
  return 1;
}

int pii_clitic_label(int label) { return label == PII_PERSON || label == PII_PERSON_L2 || label == PII_EMAIL || label == PII_PHONE; }

int pii_clitic_stem(const uint32_t *cp, size_t n, size_t start, size_t end, int label) {
  size_t a, b;
  if (pii_value_edges(cp, n, start, end, label, &a, &b) != 1) return 0;  // (without memory: no stop, as in 1.7.2)
  uint32_t base[3];
  size_t k = 0;
  for (size_t i = a; i < b && k < 3; i++)  // base characters: not Extend, ZWJ, SpacingMark or a conjoining vowel or final
    if (!edge_extend(cp[i]) && !(cp[i] >= 0x1160 && cp[i] <= 0x11ff) && !(cp[i] >= 0xd7b0 && cp[i] <= 0xd7ff)) base[k++] = cp[i];
  return findable(base, k);
}

// ---------------------------------------------------------------- whole words (isWordChar, wordStart, wordEnd of js/src/table.ts)
int pii_word_cp(uint32_t c) {
  size_t lo = 0, hi = sizeof PII_WORD_TABLE / sizeof PII_WORD_TABLE[0];
  while (lo < hi) {
    const size_t mid = (lo + hi) / 2;
    if (c > PII_WORD_TABLE[mid][1]) lo = mid + 1;
    else if (c < PII_WORD_TABLE[mid][0]) hi = mid;
    else return 1;
  }
  return 0;
}
int pii_joiner(uint32_t c) { return c == 0x27 || c == 0x2019 || c == 0x2d || c == 0x2010; }  // apostrophes, hyphens
// Hangul syllables and jamo (isHangul): a word ends where Hangul meets another word character ("010-1234-5678입니다"),
// and a Hangul end is not widened over particles only ("홍길동님께").
int pii_hangul(uint32_t c) {
  return (c >= 0x1100 && c <= 0x11ff) || (c >= 0x3130 && c <= 0x318f) || (c >= 0xa960 && c <= 0xa97f) ||
         (c >= 0xac00 && c <= 0xd7ff) || (c >= 0xffa0 && c <= 0xffdc);
}
int pii_same_word(uint32_t c, int h) { return pii_word_cp(c) && pii_hangul(c) == h; }

// Start of the word that cp[a] belongs to (a when cp[a] is not a word character); end of the word of cp[b - 1].
static size_t word_start(const uint32_t *cp, size_t n, size_t a) {
  if (a >= n || !pii_word_cp(cp[a])) return a;
  const int h = pii_hangul(cp[a]);
  while (a > 0) {
    if (pii_same_word(cp[a - 1], h)) a--;
    else if (pii_joiner(cp[a - 1]) && a >= 2 && pii_same_word(cp[a - 2], h)) a--;
    else break;
  }
  return a;
}
const size_t pii_max_particle_run = PII_MAX_PARTICLE_RUN;

// Whether cp[0, n) is a run of PII_KO_PARTICLES (particlesOnly).
int pii_particles_only(const uint32_t *cp, size_t n) {
  if (n == 0 || n > PII_MAX_PARTICLE_RUN) return 0;
  int ok[PII_MAX_PARTICLE_RUN + 1] = {1};
  for (size_t i = 1; i <= n; i++)
    for (size_t k = 1; k <= 3 && k <= i && !ok[i]; k++) {
      if (!ok[i - k]) continue;
      for (size_t p = 0; p < sizeof PII_KO_PARTICLES / sizeof PII_KO_PARTICLES[0] && !ok[i]; p++) {
        const uint32_t *w = PII_KO_PARTICLES[p];
        size_t len = 0;
        while (len < 3 && w[len]) len++;
        ok[i] = len == k && !memcmp(w, cp + i - k, k * sizeof *cp);
      }
    }
  return ok[n];
}
int pii_clitic_at(const uint32_t *cp, size_t e, size_t limit) {
  if (e + 1 >= limit || (cp[e] != 0x27 && cp[e] != 0x2019) || (cp[e + 1] != 's' && cp[e + 1] != 'S')) return 0;
  if (e + 2 >= limit) return 1;
  const uint32_t c = cp[e + 2];
  return !(pii_same_word(c, 0) || (pii_joiner(c) && e + 3 < limit && pii_same_word(cp[e + 3], 0)));
}
// Rule R2: what the end of a span may stop at (NULL: the 1.7.2 widening).
typedef struct {
  int label;
  size_t start;  // the span's start after its own widening, grapheme snapping and cell clamping
  size_t limit;  // the end of its cell, else the text's length
} clitic_t;
// End of the word of cp[b - 1]; with cl, the widening of a PERSON, PERSON_L2, EMAIL or PHONE span stops before an apostrophe
// and one "s" or "S" that ends the word when the value the vault would learn from the stopped span is findable.
static size_t word_end(const uint32_t *cp, size_t n, size_t b, const clitic_t *cl) {
  if (b == 0 || !pii_word_cp(cp[b - 1])) return b;
  const int h = pii_hangul(cp[b - 1]), stop = cl && !h && pii_clitic_label(cl->label);
  size_t e = b;
  while (e < n) {
    if (pii_same_word(cp[e], h)) e++;
    else if (pii_joiner(cp[e]) && e + 1 < n && pii_same_word(cp[e + 1], h)) {
      if (stop && pii_clitic_at(cp, e, cl->limit) && pii_clitic_stem(cp, n, cl->start, e < cl->limit ? e : cl->limit, cl->label)) break;
      e++;
    } else break;
  }
  return h && e > b && pii_particles_only(cp + b, e - b) ? b : e;
}

typedef struct {
  pii_cspan s;
  size_t len;  // original length in code points (the merge winner rule)
} pii_wspan;
static int cmp_wstart(const pii_wspan *a, const pii_wspan *b) { return a->s.start < b->s.start ? -1 : a->s.start > b->s.start; }

// snapGraphemes of js/src/table.ts with words: each span widened to its words, then to whole clusters, then clamped to its
// cell; then a stable sort by start (a span that starts at a hyphen or apostrophe inside a word keeps its start while a later
// span of the same word moves back, so the order can change) and the same merge as pii_snap_graphemes.
static size_t snap_words(pii_cspan *s, size_t n, const uint32_t *cp, size_t ncp, const pii_cell *cells, size_t ncells) {
  pii_wspan *w = malloc(n * sizeof *w), *tmp = malloc(n * sizeof *tmp);
  uint8_t *bound = malloc(ncp + 1);  // bound[i]: a cluster starts at i (and bound[ncp])
  if (!w || !tmp || !bound) {
    free(w), free(tmp), free(bound);
    return (size_t)-1;  // no memory: skipping the widening would change the result
  }
  memset(bound, 0, ncp + 1);
  for (size_t i = 0; i < ncp; i = pii_grapheme_end(cp, i, ncp)) bound[i] = 1;
  bound[ncp] = 1;
  size_t j = 0;
  for (size_t i = 0; i < n; i++) {
    const pii_cspan x = s[i];
    w[i].s = x;
    w[i].len = x.end - x.start;
    if (x.start >= x.end) continue;
    size_t a = word_start(cp, ncp, x.start);
    while (a > 0 && !bound[a]) a--;
    const pii_cell *cell = NULL;
    if (cells) {
      while (j < ncells && cells[j].end <= x.start) j++;
      if (j < ncells && cells[j].start <= x.start && x.end <= cells[j].end) {
        cell = &cells[j];
        if (a < cell->start) a = cell->start;
      }
    }
    // (the end, with the start the span has by now: rule R2 judges the value from that start)
    const clitic_t cl = {x.label, a, cell ? cell->end : ncp};
    size_t b = word_end(cp, ncp, x.end, x.keep ? NULL : &cl);
    while (b < ncp && !bound[b]) b++;
    if (cell && b > cell->end) b = cell->end;
    w[i].s.start = a;
    w[i].s.end = b;
  }
  for (size_t width = 1; width < n; width *= 2)  // stable bottom-up merge sort by start
    for (size_t lo = 0; lo + width < n; lo += 2 * width) {
      const size_t mid = lo + width, hi = n - lo > 2 * width ? lo + 2 * width : n;
      memcpy(tmp, w + lo, width * sizeof *tmp);
      size_t a = 0, b = mid, o = lo;
      while (a < width && b < hi) w[o++] = cmp_wstart(&w[b], &tmp[a]) < 0 ? w[b++] : tmp[a++];
      while (a < width) w[o++] = tmp[a++];
    }
  size_t k = 0, win = 0;
  for (size_t i = 0; i < n; i++) {
    const pii_wspan x = w[i];
    if (k && x.s.start < s[k - 1].end) {
      if (x.s.end > s[k - 1].end) s[k - 1].end = x.s.end;
      if (wins(&x.s, x.len, &s[k - 1], win)) {
        take(&s[k - 1], &x.s);
        win = x.len;
      }
    } else {
      s[k++] = x.s;
      win = x.len;
    }
  }
  free(w), free(tmp), free(bound);
  return k;
}

size_t pii_snap_spans(pii_cspan *s, size_t n, const uint32_t *cp, size_t ncp, const pii_cell *cells, size_t ncells, int words) {
  return words && n ? snap_words(s, n, cp, ncp, cells, ncells) : pii_snap_graphemes(s, n, cp, ncp, cells, ncells);
}

// ---------------------------------------------------------------- table mode
// Whitespace everywhere below is pii_is_js_space (the set of the spec). Positions are code points.
static void trim(const uint32_t *cp, size_t *a, size_t *b) {
  while (*a < *b && pii_is_js_space(cp[*a])) ++*a;
  while (*b > *a && pii_is_js_space(cp[*b - 1])) --*b;
}

static size_t non_space(const uint32_t *cp, size_t a, size_t b) {
  size_t k = 0;
  for (size_t i = a; i < b; i++) k += !pii_is_js_space(cp[i]);
  return k;
}

// Record terminator at j: "\n" or "\r\n" (a lone "\r" is an ordinary character).
static int is_term(const uint32_t *cp, size_t n, size_t j) { return cp[j] == '\n' || (cp[j] == '\r' && j + 1 < n && cp[j + 1] == '\n'); }

static int push_cell(pii_vec *cells, size_t start, size_t end, size_t row, uint32_t col) {
  pii_cell *c = pii_vec_push(cells);
  if (!c) return PII_ERR_NOMEM;
  c->start = start;
  c->end = end;
  c->row = (uint32_t)row;
  c->col = col;
  return PII_OK;
}

// RFC 4180 records with delimiter d -> cells of the rows; a record of one empty field is not a row. Stops after max_rows
// rows (0: no limit).
static int parse_csv(const pii_text *tx, uint32_t d, size_t max_rows, pii_vec *cells, size_t *rows) {
  const uint32_t *cp = tx->cp;
  const size_t n = tx->n;
  size_t i = 0, row = 0;
  while (i < n && (!max_rows || row < max_rows)) {
    const size_t first = cells->n;
    for (uint32_t col = 0;; col++) {
      size_t vs, ve, j;
      if (i < n && cp[i] == '"') {  // quoted: "" stays in the value; text after the closing quote is skipped
        vs = j = i + 1;
        while (j < n && !(cp[j] == '"' && !(j + 1 < n && cp[j + 1] == '"'))) j += cp[j] == '"' ? 2 : 1;
        ve = j;
        if (j < n) j++;
        while (j < n && cp[j] != d && !is_term(cp, n, j)) j++;
      } else {
        vs = j = i;
        while (j < n && cp[j] != d && !is_term(cp, n, j)) j++;
        ve = j;
      }
      if (push_cell(cells, vs, ve, row, col)) return PII_ERR_NOMEM;
      if (j < n && cp[j] == d) {
        i = j + 1;
        continue;
      }
      i = j < n ? j + (cp[j] == '\r' ? 2 : 1) : n;
      break;
    }
    const pii_cell *c = (const pii_cell *)cells->p + first;
    size_t a = c->start, b = c->end;
    trim(cp, &a, &b);
    if (cells->n - first == 1 && a == b) cells->n = first;  // blank record
    else row++;
  }
  *rows = row;
  return PII_OK;
}

// Next line [*a, *b) from *pos (split at "\n", one trailing "\r" dropped); 0 when the text is exhausted.
static int next_line(const pii_text *tx, size_t *pos, size_t *a, size_t *b) {
  if (*pos > tx->n) return 0;
  size_t e = *pos;
  while (e < tx->n && tx->cp[e] != '\n') e++;
  *a = *pos;
  *b = e > *pos && tx->cp[e - 1] == '\r' ? e - 1 : e;
  *pos = e + 1;
  return 1;
}

// Markdown pipe table: cells of the table lines that are not separator lines.
static int parse_markdown(const pii_text *tx, pii_vec *cells, size_t *rows) {
  const uint32_t *cp = tx->cp;
  size_t pos = 0, a, b, row = 0;
  while (next_line(tx, &pos, &a, &b)) {
    trim(cp, &a, &b);
    if (a == b || cp[a] != '|') continue;
    const size_t first = cells->n;
    int sep = 1;
    uint32_t col = 0;
    for (size_t p = a + 1, s = a + 1; p <= b; p++) {
      if (p < b && cp[p] != '|') continue;
      if (p == b && cp[b - 1] == '|') break;  // the segment after a final '|' is not a cell
      size_t vs = s, ve = p;
      trim(cp, &vs, &ve);
      if (vs == ve) vs = ve = s;  // an all-space segment: an empty cell at the segment's start
      // separator cell: ^:?-+:?$
      size_t x = vs, y = ve;
      if (x < y && cp[x] == ':') x++;
      if (y > x && cp[y - 1] == ':') y--;
      int dashes = x < y;
      for (size_t q = x; q < y; q++) dashes &= cp[q] == '-';
      sep &= dashes;
      if (push_cell(cells, vs, ve, row, col++)) return PII_ERR_NOMEM;
      s = p + 1;
    }
    if (sep) cells->n = first;  // a separator line (or a line of zero cells) is not a row
    else row++;
  }
  *rows = row;
  return PII_OK;
}

// Auto-detection: markdown when the first non-empty line and at least 2 of the first 5 start with '|'; else the best of
// ',', '\t', ';' by the number of the first 20 rows with as many fields (>= 2) as the first row (ties: earlier). 0: none.
static int auto_delimiter(const pii_text *tx, pii_vec *cells, int *delim) {
  size_t pos = 0, a, b, seen = 0, pipes = 0;
  int first_pipe = 0;
  while (seen < 5 && next_line(tx, &pos, &a, &b)) {
    trim(tx->cp, &a, &b);
    if (a == b) continue;
    const int pipe = tx->cp[a] == '|';
    if (!seen) first_pipe = pipe;
    pipes += pipe;
    seen++;
  }
  *delim = 0;
  if (first_pipe && pipes >= 2) {
    *delim = '|';
    return PII_OK;
  }
  static const uint32_t cand[] = {',', '\t', ';'};
  size_t best = 0;
  for (size_t k = 0; k < 3; k++) {
    size_t rows;
    cells->n = 0;
    if (parse_csv(tx, cand[k], 20, cells, &rows)) return PII_ERR_NOMEM;
    const pii_cell *c = cells->p;
    size_t score = 0, want = 0;
    for (size_t i = 0; i < cells->n;) {  // field count of each row
      size_t j = i;
      while (j < cells->n && c[j].row == c[i].row) j++;
      if (i == 0) want = j - i;
      score += want >= 2 && j - i == want;
      i = j;
    }
    if (score > best) best = score, *delim = (int)cand[k];
  }
  cells->n = 0;
  if (best < 2) *delim = 0;
  return PII_OK;
}

int pii_table_parse(const pii_text *tx, int delimiter, pii_vec *cells, size_t *rows, int *delim_used) {
  *rows = 0;
  *delim_used = 0;
  cells->n = 0;
  if (!delimiter && auto_delimiter(tx, cells, &delimiter)) return PII_ERR_NOMEM;
  if (!delimiter) return PII_OK;
  *delim_used = delimiter;
  return delimiter == '|' ? parse_markdown(tx, cells, rows) : parse_csv(tx, (uint32_t)delimiter, 0, cells, rows);
}

// Vote families in order; the label a voting column propagates.
#define N_FAM 4
static const int FAM_LABEL[N_FAM] = {PII_PERSON, PII_EMAIL, PII_PHONE, PII_USERNAME};
static int vote_family(int label) {
  return label == PII_PERSON || label == PII_PERSON_L2 ? 0 : label == PII_EMAIL ? 1 : label == PII_PHONE ? 2 : label == PII_USERNAME ? 3 : -1;
}

static int is_digit(uint32_t c) {
  static const uint32_t zero[] = {0x30,  0x660, 0x6f0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66,  0xbe6,  0xc66,
                                  0xce6, 0xd66, 0xe50, 0xed0, 0xf20, 0x1040, 0x17e0, 0x1810, 0xff10};
  for (size_t i = 0; i < sizeof zero / sizeof zero[0]; i++)
    if (c >= zero[i] && c <= zero[i] + 9) return 1;
  return 0;
}

// The trimmed value cp[a, b), lowercased in ASCII, is a placeholder ("n/a", "-", "없음", ...).
static int placeholder(const uint32_t *cp, size_t a, size_t b) {
  static const uint32_t words[][5] = {{'n', '/', 'a'}, {'n', 'a'}, {'-'}, {'-', '-'}, {0x2014}, {0x2013},
                                      {'n', 'o', 'n', 'e'}, {'n', 'u', 'l', 'l'}, {0xc5c6, 0xc74c}};
  for (size_t w = 0; w < sizeof words / sizeof words[0]; w++) {
    size_t k = 0;
    while (k < 5 && words[w][k]) k++;
    if (k != b - a) continue;
    size_t i = 0;
    for (; i < k; i++) {
      uint32_t c = cp[a + i];
      if (c >= 'A' && c <= 'Z') c += 'a' - 'A';
      if (c != words[w][i]) break;
    }
    if (i == k) return 1;
  }
  return 0;
}

static int cmp_size(const void *a, const void *b) {
  const size_t x = *(const size_t *)a, y = *(const size_t *)b;
  return x < y ? -1 : x > y;
}

// Column vote (Step 5): appends TABLE spans to prop. clip/clip_cell: the clipped spans and their cells.
static int column_vote(const pii_text *tx, const pii_cell *c, size_t nc, const pii_cspan *clip, const size_t *clip_cell,
                       size_t nclip, int header, uint32_t labels, pii_vec *prop) {
  const uint32_t *cp = tx->cp;
  const uint32_t first_row = header ? 1 : 0;
  uint32_t ncol = 0;
  for (size_t i = 0; i < nc; i++)
    if (c[i].col + 1 > ncol) ncol = c[i].col + 1;
  uint32_t *cov = calloc(nc * N_FAM, sizeof *cov);
  size_t *start = calloc((size_t)ncol + 2, sizeof *start), *idx = malloc(nc * sizeof *idx), *len = malloc(nc * sizeof *len),
         *words = malloc(nc * sizeof *words);
  int rc = cov && start && idx && len && words ? PII_OK : PII_ERR_NOMEM;
  if (rc) goto done;
  for (size_t k = 0; k < nclip; k++) {
    const int f = vote_family(clip[k].label);
    if (f >= 0) cov[clip_cell[k] * N_FAM + (size_t)f] += (uint32_t)non_space(cp, clip[k].start, clip[k].end);
  }
  // non-empty data cells grouped by column (counting sort, row order kept)
  for (size_t i = 0; i < nc; i++) {
    size_t a = c[i].start, b = c[i].end;
    trim(cp, &a, &b);
    if (c[i].row >= first_row && a < b) start[c[i].col + 2]++;
  }
  for (uint32_t k = 0; k < ncol; k++) start[k + 2] += start[k + 1];
  for (size_t i = 0; i < nc; i++) {
    size_t a = c[i].start, b = c[i].end;
    trim(cp, &a, &b);
    if (c[i].row >= first_row && a < b) idx[start[c[i].col + 1]++] = i;
  }
  for (uint32_t col = 0; col < ncol; col++) {
    const size_t *cells = idx + start[col], m = start[col + 1] - start[col];
    if (m < 5) continue;
    size_t support[N_FAM] = {0};
    for (size_t q = 0; q < m; q++) {
      size_t a = c[cells[q]].start, b = c[cells[q]].end;
      trim(cp, &a, &b);
      len[q] = b - a;
      words[q] = 0;
      for (size_t i = a; i < b; i++) words[q] += !pii_is_js_space(cp[i]) && (i == a || pii_is_js_space(cp[i - 1]));
      const uint32_t *cv = cov + cells[q] * N_FAM;
      int best = 0;
      for (int f = 1; f < N_FAM; f++)
        if (cv[f] > cv[best]) best = f;
      if (cv[best] && 5 * (size_t)cv[best] >= 4 * non_space(cp, a, b)) support[best]++;
    }
    qsort(len, m, sizeof *len, cmp_size);
    qsort(words, m, sizeof *words, cmp_size);
    // median <= 40 and <= 4: the sum of the two middle values <= 80 and <= 8 (free-text columns never vote)
    if (len[(m - 1) / 2] + len[m / 2] > 80 || words[(m - 1) / 2] + words[m / 2] > 8) continue;
    int fam = 0;
    for (int f = 1; f < N_FAM; f++)
      if (support[f] > support[fam]) fam = f;
    if (support[fam] < 4 || 5 * support[fam] < 4 * m || !(labels >> FAM_LABEL[fam] & 1)) continue;
    for (size_t q = 0; q < m; q++) {
      size_t a = c[cells[q]].start, b = c[cells[q]].end;
      trim(cp, &a, &b);
      if (placeholder(cp, a, b)) continue;
      if (FAM_LABEL[fam] == PII_EMAIL) {
        int at = 0;
        for (size_t i = a; i < b; i++) at |= cp[i] == '@' || cp[i] == 0xff20;
        if (!at) continue;
      }
      if (FAM_LABEL[fam] == PII_PHONE) {
        size_t digits = 0;
        for (size_t i = a; i < b; i++) digits += is_digit(cp[i]);
        if (digits < 6) continue;
      }
      pii_cspan *x = pii_vec_push(prop);
      if (!x) {
        rc = PII_ERR_NOMEM;
        goto done;
      }
      x->start = a;
      x->end = b;
      x->label = FAM_LABEL[fam];
      x->source = PII_SOURCE_TABLE;
    }
  }
done:
  free(cov);
  free(start);
  free(idx);
  free(len);
  free(words);
  return rc;
}

int pii_table_apply(const pii_text *tx, const pii_cspan *spans, size_t n, int delimiter, int header, int vote, uint32_t labels,
                    pii_cspan **out, size_t *n_out) {
  return pii_table_apply_lists(tx, spans, n, NULL, 0, delimiter, header, vote, labels, 0, NULL, out, n_out);
}

int pii_table_apply_ext(const pii_text *tx, const pii_cspan *spans, size_t n, const pii_cspan *extra, size_t n_extra, int delimiter,
                        int header, int vote, uint32_t labels, int words, pii_cspan **out, size_t *n_out) {
  return pii_table_apply_lists(tx, spans, n, extra, n_extra, delimiter, header, vote, labels, words, NULL, out, n_out);
}

// ---------------------------------------------------------------- user lists in the pipeline
// The allow filter: spans without a block match whose whole text is an allow entry of their label's family are dropped.
static size_t allow_filter(const pii_text *tx, pii_cspan *s, size_t n, const pii_lists *l) {
  if (!pii_lists_has_allow(l)) return n;
  size_t k = 0;
  for (size_t i = 0; i < n; i++)
    if (s[i].source == PII_SOURCE_BLOCK || !pii_lists_allowed(l, tx->cp, s[i].start, s[i].end, s[i].label)) s[k++] = s[i];
  return k;
}

// A span whose characters overlap resolution keeps covered as in 1.7.2 (pii_cspan.keep).
static int guarded(const pii_cspan *s) { return s->label == PII_SECRET || s->keep; }

// Sorted, non-overlapping spans a and block regions b -> *out (malloc'ed, capacity na + nb): overlapping spans become one,
// with the label, source and key of its block region of the smallest key (5.3).
static int merge_blocks(const pii_cspan *a, size_t na, const pii_cspan *b, size_t nb, pii_cspan **out, size_t *n) {
  *n = 0;
  if (!(*out = malloc((na + nb ? na + nb : 1) * sizeof **out))) return PII_ERR_NOMEM;
  pii_cspan *o = *out;
  size_t i = 0, j = 0, k = 0;
  while (i < na || j < nb) {
    const pii_cspan x = j >= nb || (i < na && a[i].start < b[j].start) ? a[i++] : b[j++];
    if (k && x.start < o[k - 1].end) {
      const uint8_t keep = guarded(&o[k - 1]) || guarded(&x);
      if (x.end > o[k - 1].end) o[k - 1].end = x.end;
      if (wins(&x, 0, &o[k - 1], 0)) take(&o[k - 1], &x);
      o[k - 1].keep = keep;
    } else o[k++] = x;
  }
  *n = k;
  return PII_OK;
}

int pii_detect_finish(const pii_text *tx, const pii_cspan *spans, size_t n, const pii_lists *lists, int words, pii_cspan **out,
                      size_t *n_out) {
  *out = NULL;
  *n_out = 0;
  pii_vec blk;
  pii_vec_init(&blk, sizeof(pii_cspan));
  pii_cspan *res = NULL;
  size_t nres = 0;
  int rc = pii_lists_block(lists, tx->cp, 0, tx->n, &blk);
  if (!rc) rc = merge_blocks(spans, n, blk.p, blk.n, &res, &nres);
  if (!rc && (nres = pii_snap_spans(res, nres, tx->cp, tx->n, NULL, 0, words)) == (size_t)-1) rc = PII_ERR_NOMEM;
  if (!rc) nres = allow_filter(tx, res, nres, lists);
  pii_vec_free(&blk);
  if (rc || !nres) {
    free(res);
    return rc;
  }
  *out = res;
  *n_out = nres;
  return PII_OK;
}

// Cluster starts of cp[0, n) (and n): bound[i] = 1.
static uint8_t *cluster_bounds(const uint32_t *cp, size_t n) {
  uint8_t *bound = malloc(n + 1);
  if (!bound) return NULL;
  memset(bound, 0, n + 1);
  for (size_t i = 0; i < n; i = pii_grapheme_end(cp, i, n)) bound[i] = 1;
  bound[n] = 1;
  return bound;
}

int pii_table_apply_lists(const pii_text *tx, const pii_cspan *spans, size_t n, const pii_cspan *extra, size_t n_extra,
                          int delimiter, int header, int vote, uint32_t labels, int words, const pii_lists *lists,
                          pii_cspan **out, size_t *n_out) {
  *out = NULL;
  *n_out = 0;
  pii_vec cells, all, clip_cell;
  pii_vec_init(&cells, sizeof(pii_cell));
  pii_vec_init(&all, sizeof(pii_cspan));
  pii_vec_init(&clip_cell, sizeof(size_t));
  size_t rows = 0, nres = 0;
  int used;
  pii_cspan *res = NULL;
  int rc = pii_table_parse(tx, delimiter, &cells, &rows, &used);
  if (rc) goto done;
  if (rows < 2) {  // not a table: the steps of pii_detect
    rc = pii_detect_finish(tx, spans, n, lists, words, &res, &nres);
    if (!rc) *out = res, *n_out = nres;
    res = NULL;
    goto done;
  }
  // Step 4: spans clipped to cell values (cells are in text order and do not overlap, so their ends increase too)
  const pii_cell *c = cells.p;
  const size_t nc = cells.n;
  for (size_t i = 0, j0 = 0; i < n; i++) {
    while (j0 < nc && c[j0].end <= spans[i].start) j0++;
    for (size_t j = j0; j < nc && c[j].start < spans[i].end; j++) {
      const size_t a = spans[i].start > c[j].start ? spans[i].start : c[j].start, b = spans[i].end < c[j].end ? spans[i].end : c[j].end;
      if (a >= b || !non_space(tx->cp, a, b)) continue;
      pii_cspan *x = pii_vec_push(&all);
      size_t *xc = pii_vec_push(&clip_cell);
      if (!x || !xc) {
        rc = PII_ERR_NOMEM;
        goto done;
      }
      *x = spans[i];
      x->start = a;
      x->end = b;
      *xc = j;
    }
  }
  // Pre-vote allow filter: a clipped span whose candidate (the span alone, widened to its words and clusters and clamped to
  // its cell, as the final snapping would) is allowed leaves before the vote
  if (pii_lists_has_allow(lists) && all.n) {
    uint8_t *bound = cluster_bounds(tx->cp, tx->n);
    if (!bound) {
      rc = PII_ERR_NOMEM;
      goto done;
    }
    pii_cspan *x = all.p;
    size_t *xc = clip_cell.p, k = 0;
    for (size_t i = 0; i < all.n; i++) {
      size_t a = words ? word_start(tx->cp, tx->n, x[i].start) : x[i].start, b = words ? word_end(tx->cp, tx->n, x[i].end, NULL) : x[i].end;
      while (a > 0 && !bound[a]) a--;
      while (b < tx->n && !bound[b]) b++;
      const pii_cell *cell = &c[xc[i]];
      if (a < cell->start) a = cell->start;
      if (b > cell->end) b = cell->end;
      if (pii_lists_allowed(lists, tx->cp, a, b, x[i].label)) continue;
      x[k] = x[i];
      xc[k++] = xc[i];
    }
    all.n = clip_cell.n = k;
    free(bound);
  }
  // Step 5: column vote; the vote counts only the clipped spans (appending may move all.p, so vote on a copy)
  const size_t nclip = all.n;
  if (vote && nclip) {
    pii_cspan *clip = malloc(nclip * sizeof *clip);
    if (!clip) {
      rc = PII_ERR_NOMEM;
      goto done;
    }
    memcpy(clip, all.p, nclip * sizeof *clip);
    rc = column_vote(tx, c, nc, clip, clip_cell.p, nclip, header, labels, &all);
    free(clip);
    if (rc) goto done;
  }
  // Block regions per cell, inside each cell's value range (they never vote)
  for (size_t j = 0; j < nc && !rc; j++) rc = pii_lists_block(lists, tx->cp, c[j].start, c[j].end, &all);
  if (rc) goto done;
  for (size_t i = 0; i < n_extra; i++) {  // header context (pii_detect_table), after the vote so it never votes
    pii_cspan *x = pii_vec_push(&all);
    if (!x) {
      rc = PII_ERR_NOMEM;
      goto done;
    }
    *x = extra[i];
  }
  // Step 6: overlapping spans -> one; the block span of the smallest key if any, else a TABLE span's label (the first by
  // start), else the longest (code points)
  pii_cspan *s = all.p;
  sort_spans(s, all.n, cmp_start, NULL);  // stable: clipped spans before propagated ones at the same start
  if (all.n && !(res = malloc(all.n * sizeof *res))) {
    rc = PII_ERR_NOMEM;
    goto done;
  }
  for (size_t g0 = 0; g0 < all.n;) {
    size_t g1 = g0 + 1, end = s[g0].end, pick = g0;
    uint8_t keep = guarded(&s[g0]);
    for (; g1 < all.n && s[g1].start < end; g1++) {
      if (s[g1].end > end) end = s[g1].end;
      keep |= guarded(&s[g1]);
      const pii_cspan *x = &s[g1], *p = &s[pick];
      if (x->source == PII_SOURCE_BLOCK) {
        if (p->source != PII_SOURCE_BLOCK || pii_key_less(x, p)) pick = g1;
      } else if (p->source == PII_SOURCE_BLOCK || p->source == PII_SOURCE_TABLE) continue;
      else if (x->source == PII_SOURCE_TABLE || x->end - x->start > p->end - p->start) pick = g1;
    }
    res[nres] = s[pick];
    res[nres].start = s[g0].start;
    res[nres].end = end;
    res[nres].keep = g1 - g0 > 1 && keep;
    nres++;
    g0 = g1;
  }
  // Step 7, inside each cell; then the final allow filter
  if ((nres = pii_snap_spans(res, nres, tx->cp, tx->n, cells.p, cells.n, words)) == (size_t)-1) {
    rc = PII_ERR_NOMEM;
    goto done;
  }
  nres = allow_filter(tx, res, nres, lists);
  if (nres) *out = res;
  else free(res);
  *n_out = nres;
  res = NULL;
done:
  free(res);
  pii_vec_free(&cells);
  pii_vec_free(&all);
  pii_vec_free(&clip_cell);
  return rc;
}

// ---------------------------------------------------------------- detect
typedef struct {
  pii_vec ids, st, en;  // int32_t
} tok_list;

static void tok_list_free(tok_list *t) {
  pii_vec_free(&t->ids);
  pii_vec_free(&t->st);
  pii_vec_free(&t->en);
}

static int tokenize(const pii_model *m, const pii_text *tx, tok_list *tk) {
  pii_vec_init(&tk->ids, sizeof(int32_t));
  pii_vec_init(&tk->st, sizeof(int32_t));
  pii_vec_init(&tk->en, sizeof(int32_t));
  return pii_tok_encode(m->tok, tx->cp, tx->n, &tk->ids, &tk->st, &tk->en) ? PII_ERR_NOMEM : PII_OK;
}

// Model spans (decode.ts: makeWindows, bestTags, decodeSpans) in code points; appended to spans. strict:
// pii_options.strict_short_names.
static int model_spans(const pii_model *m, const pii_text *tx, double o_bias, int strict, pii_vec *spans) {
  tok_list tk;
  int rc = tokenize(m, tx, &tk);
  const size_t n = tk.ids.n;
  if (rc || !n) {
    tok_list_free(&tk);
    return rc;
  }
  const int32_t *ids = tk.ids.p, *st = tk.st.p, *en = tk.en.p;
  const double person_bias = strict && n <= PII_SHORT_TOKENS ? PII_SHORT_PERSON_BIAS : 0;
  // windows of PII_WINDOW tokens (with <s> and </s>) overlapping by PII_STRIDE
  const size_t win = PII_WINDOW - 2;
  int32_t *tag = calloc(n, sizeof *tag), *dist = malloc(n * sizeof *dist), *wids = malloc((win + 2) * sizeof *wids);
  pii_ws ws = {0};
  if (!tag || !dist || !wids ||
      (m->run ? !(ws.block = calloc(win + 2, N_TAGS * sizeof(float)))
              : pii_ws_init(&ws, &m->eng, (int)((n < win ? n : win) + 2)))) {
    rc = PII_ERR_NOMEM;
    goto done;
  }
  for (size_t i = 0; i < n; i++) dist[i] = -1;
  const size_t limit = n > PII_STRIDE + 1 ? n - PII_STRIDE : 1;
  for (size_t s = 0; s == 0 || (n > win && s < limit); s += win - PII_STRIDE) {
    const size_t wn = n - s < win ? n - s : win;
    wids[0] = pii_tok_bos(m->tok);
    memcpy(wids + 1, ids + s, wn * sizeof *wids);
    wids[wn + 1] = pii_tok_eos(m->tok);
    const float *lg = m->run
      ? (m->run(m->context, wids, wn + 2, (float *)ws.block) ? (float *)ws.block : NULL)
      : pii_engine_run(&m->eng, &ws, wids, (int)wn + 2);
    if (!lg) {
      rc = PII_ERR_MODEL;
      goto done;
    }
    // per token: best tag; where windows overlap, the window in which the token sits farther from the edge wins
    for (size_t j = 0; j < wn; j++) {
      const float *row = lg + (j + 1) * N_TAGS;
      int best = 0;
      double best_v = (double)row[0] + o_bias;
      for (int t = 1; t < N_TAGS; t++) {
        const double v = (double)row[t] + (t <= 4 ? person_bias : 0);  // tags 1-4: B/I-PERSON, B/I-PERSON_L2
        if (v > best_v) {
          best_v = v;
          best = t;
        }
      }
      const int32_t c = (int32_t)(j < wn - 1 - j ? j : wn - 1 - j);
      if (c > dist[s + j]) {
        dist[s + j] = c;
        tag[s + j] = best;
      }
    }
    if (n <= win) break;
  }
  // BIO tags -> spans
  const size_t first = spans->n;
  pii_cspan *cur = NULL;
  for (size_t j = 0; j < n; j++) {
    if (st[j] == en[j]) continue;
    const int t = tag[j];
    if (t == 0) {
      cur = NULL;
      continue;
    }
    const int label = (t - 1) / 2, is_b = (t - 1) % 2 == 0;
    if (cur && cur->label == label && !is_b) cur->end = (size_t)en[j];
    else {
      cur = pii_vec_push(spans);
      if (!cur) {
        rc = PII_ERR_NOMEM;
        goto done;
      }
      cur->start = (size_t)st[j];
      cur->end = (size_t)en[j];
      cur->label = label;
      cur->source = PII_SOURCE_MODEL;
    }
  }
  spans->n = first + merge_adjacent((pii_cspan *)spans->p + first, spans->n - first, tx);
done:
  if (m->run) free(ws.block);
  else pii_ws_free(&ws);
  free(tag);
  free(dist);
  free(wids);
  tok_list_free(&tk);
  return rc;
}

// struct_size must be this library's: the struct comes from the same release's header (size alone cannot tell older layouts
// apart, so they are not decoded). A NaN sensitivity would let the O tag win every token (no model spans) and an infinite
// one would mask everything or nothing, so both are rejected (1.4.1).
int pii_read_options(const pii_options *opt, pii_options *o) {
  pii_options_init(o);
  if (opt) {
    if (opt->struct_size != sizeof *o) return PII_ERR_ARG;
    *o = *opt;
  }
  if (!isfinite(o->sensitivity) || (o->n_extra && !o->extra)) return PII_ERR_ARG;
  return PII_OK;
}

// Emoji runs: an Extended_Pictographic or Regional_Indicator code point and the emoji code points after it (pictographs,
// regional indicators, ZWJ, variation selectors, skin tones, tag characters, the keycap mark). A keycap (a digit, '#' or '*',
// an optional U+FE0F, U+20E3) is read as its bare character: the marks are taken out and given back to any span that covers
// the character. Same rule as stripEmoji / restoreSpans in js/src/emoji.ts.
static int emoji_base(uint32_t c) { return (c >= 0x1f1e6 && c <= 0x1f1ff) || pii_is_pictographic(c); }
static int keycap_base(uint32_t c) { return (c >= '0' && c <= '9') || c == '#' || c == '*'; }
static int keycap_mark(uint32_t c) { return c == 0xfe0f || c == 0x20e3; }
static int emoji_part(uint32_t c) {
  return emoji_base(c) || c == 0x200d || c == 0xfe0e || c == 0xfe0f || c == 0x20e3 || (c >= 0x1f3fb && c <= 0x1f3ff) ||
         (c >= 0xe0020 && c <= 0xe007f);
}

// model_spans on tx without its emoji runs and keycap marks. Spans come back in tx's offsets, split where a run fell inside one
// (keycap marks never split: a span over a keycap's character covers its marks too); at a split the pieces lose the
// JavaScript white space next to the run, and a piece left empty is dropped. Text without emoji or keycaps: model_spans.
static int marks_only(const uint32_t *cp, size_t a, size_t b) {
  for (size_t i = a; i < b; i++)
    if (!keycap_mark(cp[i])) return 0;
  return 1;
}

static int model_spans_no_emoji(const pii_model *m, const pii_text *tx, double o_bias, int strict, pii_vec *spans) {
  size_t *keep = malloc((tx->n + 1) * sizeof *keep);
  uint32_t *cp = malloc((tx->n + 1) * sizeof *cp);
  if (!keep || !cp) {
    free(keep);
    free(cp);
    return PII_ERR_NOMEM;
  }
  size_t nk = 0;
  for (size_t i = 0; i < tx->n;) {
    if (emoji_base(tx->cp[i])) {
      for (i++; i < tx->n && emoji_part(tx->cp[i]); i++) {}
      continue;
    }
    size_t j = i + 1;
    if (keycap_base(tx->cp[i]) && j < tx->n && tx->cp[j] == 0xfe0f) j++;
    if (keycap_base(tx->cp[i]) && j < tx->n && tx->cp[j] == 0x20e3) {
      keep[nk] = i;
      cp[nk++] = tx->cp[i];
      i = j + 1;
      continue;
    }
    keep[nk] = i;
    cp[nk++] = tx->cp[i++];
  }
  int rc;
  if (nk == tx->n) rc = model_spans(m, tx, o_bias, strict, spans);
  else {
    const pii_text sub = {cp, nk, NULL, NULL};
    pii_vec raw;
    pii_vec_init(&raw, sizeof(pii_cspan));
    rc = model_spans(m, &sub, o_bias, strict, &raw);
    const pii_cspan *r = raw.p;
    for (size_t i = 0; !rc && i < raw.n; i++) {
      for (size_t k = r[i].start; k < r[i].end;) {
        size_t e = k + 1;
        while (e < r[i].end && marks_only(tx->cp, keep[e - 1] + 1, keep[e])) e++;
        size_t a = keep[k], b = keep[e - 1] + 1;
        const size_t next = e < nk ? keep[e] : tx->n;  // keycap marks after the piece's last character belong to it
        while (b < next && keycap_mark(tx->cp[b])) b++;
        if (k > r[i].start)
          while (a < b && pii_is_js_space(tx->cp[a])) a++;
        if (e < r[i].end)
          while (b > a && pii_is_js_space(tx->cp[b - 1])) b--;
        if (a < b) {
          pii_cspan *c = pii_vec_push(spans);
          if (!c) {
            rc = PII_ERR_NOMEM;
            break;
          }
          *c = r[i];
          c->start = a;
          c->end = b;
        }
        k = e;
      }
    }
    pii_vec_free(&raw);
  }
  free(keep);
  free(cp);
  return rc;
}

// Model and extra spans of tx, combined (sorted, non-overlapping, before grapheme snapping) into *comb (malloc'ed, *n).
static int detect_spans(const pii_model *m, const pii_text *tx, const pii_options *o, pii_cspan **comb, size_t *n) {
  *comb = NULL;
  *n = 0;
  pii_vec spans;
  pii_vec_init(&spans, sizeof(pii_cspan));
  const int strict = o->strict_short_names != 0;
  int rc = o->keep_emoji ? model_spans(m, tx, -o->sensitivity, strict, &spans)
                         : model_spans_no_emoji(m, tx, -o->sensitivity, strict, &spans);
  for (size_t i = 0; !rc && i < o->n_extra; i++) {
    const pii_extra_span *x = &o->extra[i];
    const size_t *units = o->extra_unit == PII_UNIT_UTF8 ? tx->u8 : o->extra_unit == PII_UNIT_UTF16 ? tx->u16 : NULL;
    if ((o->extra_unit != PII_UNIT_UTF8 && o->extra_unit != PII_UNIT_CODEPOINT && o->extra_unit != PII_UNIT_UTF16) ||
        x->label < 0 || x->label >= PII_LABEL_COUNT || x->start > x->end || x->end > (units ? units[tx->n] : tx->n)) {
      rc = PII_ERR_ARG;
      break;
    }
    pii_cspan *c = pii_vec_push(&spans);
    if (!c) {
      rc = PII_ERR_NOMEM;
      break;
    }
    c->start = units ? to_cp(units, tx->n, x->start) : x->start;
    c->end = units ? to_cp(units, tx->n, x->end) : x->end;
    if (units && units[c->end] < x->end) c->end++;  // an end inside a code point covers it
    c->label = x->label;
    c->source = PII_SOURCE_REGEX;
  }
  if (!rc && spans.n) {
    *comb = malloc(spans.n * sizeof **comb);
    if (!*comb) rc = PII_ERR_NOMEM;
    else *n = pii_combine(spans.p, spans.n, o->labels, tx->u16, *comb);
  }
  pii_vec_free(&spans);
  return rc;
}

// Code point spans -> public spans with all three offsets.
static int emit(const pii_text *tx, const pii_cspan *s, size_t n, pii_span **out, size_t *n_out) {
  if (!n) return PII_OK;
  pii_span *res = calloc(n, sizeof *res);
  if (!res) return PII_ERR_NOMEM;
  for (size_t i = 0; i < n; i++) {
    const size_t a = s[i].start, b = s[i].end;
    res[i].cp_start = a;
    res[i].cp_end = b;
    res[i].byte_start = tx->u8[a];
    res[i].byte_end = tx->u8[b];
    res[i].u16_start = tx->u16[a];
    res[i].u16_end = tx->u16[b];
    res[i].label = s[i].label;
    res[i].label_name = LABEL_NAMES[s[i].label];
    res[i].source = s[i].source;
  }
  *out = res;
  *n_out = n;
  return PII_OK;
}

int pii_spindle_detect(const pii_model *m, const char *utf8, size_t len, const pii_options *opt,
                       pii_span **out, size_t *n_out, spindle_run run, void *context) {
  if (!run || m->eng.T != 27 || N_TAGS != 27 || PII_WINDOW != 256) return PII_ERR_MODEL;
  pii_model copy = *m;
  copy.run = run;
  copy.context = context;
  return pii_detect(&copy, utf8, len, opt, out, n_out);
}

int pii_spindle_pack(const pii_model *m, float *dst, size_t count) {
  extern int spindle_pack_engine(const pii_engine *, float *, size_t);
  return spindle_pack_engine(&m->eng, dst, count);
}

int pii_detect(const pii_model *m, const char *utf8, size_t len, const pii_options *opt, pii_span **out, size_t *n_out) {
  if (!m || !out || !n_out || (!utf8 && len)) return PII_ERR_ARG;
  *out = NULL;
  *n_out = 0;
  pii_options o;
  if (pii_read_options(opt, &o) || len > (size_t)INT32_MAX) return PII_ERR_ARG;
  pii_text tx;
  if (pii_text_init(&tx, utf8 ? utf8 : "", len)) return PII_ERR_NOMEM;
  pii_cspan *comb, *res = NULL;
  size_t n, nres = 0;
  int rc = detect_spans(m, &tx, &o, &comb, &n);
  if (!rc) rc = pii_detect_finish(&tx, comb, n, o.lists, o.whole_words != 0, &res, &nres);
  if (!rc) rc = emit(&tx, res, nres, out, n_out);
  free(res);
  free(comb);
  pii_text_free(&tx);
  return rc;
}

// Header context (pii_table_options.context): the spans of "<header>: <value>" for each non-empty data cell of a column whose
// non-empty values are at least 80% distinct (values compared trimmed, ASCII letters folded), moved into tx's offsets and
// clipped to the cell; appended to out. Same as headerContextSpans in js/src/redactor.ts.
static uint64_t value_key(const uint32_t *cp, size_t a, size_t b) {
  uint64_t h = 1469598103934665603ull;  // FNV-1a over code points
  for (size_t i = a; i < b; i++) {
    uint32_t c = cp[i];
    if (c >= 'A' && c <= 'Z') c += 32;
    for (int k = 0; k < 4; k++) h = (h ^ ((c >> (8 * k)) & 0xff)) * 1099511628211ull;
  }
  return h;
}

static int cmp_u64(const void *x, const void *y) {
  const uint64_t a = *(const uint64_t *)x, b = *(const uint64_t *)y;
  return a < b ? -1 : a > b;
}

static int header_context_spans(const pii_model *m, const pii_text *tx, const char *utf8, const pii_options *o, int delimiter,
                                pii_vec *out) {
  pii_vec cells;
  pii_vec_init(&cells, sizeof(pii_cell));
  size_t rows = 0;
  int used;
  int rc = pii_table_parse(tx, delimiter, &cells, &rows, &used);
  const pii_cell *c = cells.p;
  uint32_t ncol = 0;
  for (size_t i = 0; i < cells.n; i++)
    if (c[i].col + 1 > ncol) ncol = c[i].col + 1;
  size_t *hdr = NULL;
  uint64_t *keys = NULL;
  unsigned char *ok = NULL;
  char *buf = NULL;
  if (rc || rows < 2 || !ncol) goto done;
  hdr = malloc(ncol * sizeof *hdr);
  keys = malloc(cells.n * sizeof *keys);
  ok = calloc(ncol, 1);
  buf = malloc(tx->u8[tx->n] + 3);
  if (!hdr || !keys || !ok || !buf) {
    rc = PII_ERR_NOMEM;
    goto done;
  }
  for (uint32_t col = 0; col < ncol; col++) hdr[col] = SIZE_MAX;
  for (size_t i = 0; i < cells.n; i++)
    if (c[i].row == 0) hdr[c[i].col] = i;
  for (uint32_t col = 0; col < ncol; col++) {
    size_t k = 0;
    for (size_t i = 0; i < cells.n; i++) {
      if (c[i].row == 0 || c[i].col != col) continue;
      size_t a = c[i].start, b = c[i].end;
      trim(tx->cp, &a, &b);
      if (a < b) keys[k++] = value_key(tx->cp, a, b);
    }
    if (!k) continue;
    qsort(keys, k, sizeof *keys, cmp_u64);
    size_t distinct = 1;
    for (size_t i = 1; i < k; i++) distinct += keys[i] != keys[i - 1];
    ok[col] = 5 * distinct >= 4 * k;
  }
  pii_options o2 = *o;
  o2.extra = NULL;
  o2.n_extra = 0;
  o2.lists = NULL;  // lists apply once, to the table
  for (size_t i = 0; !rc && i < cells.n; i++) {
    if (c[i].row == 0 || !ok[c[i].col]) continue;
    size_t va = c[i].start, vb = c[i].end;
    trim(tx->cp, &va, &vb);
    if (va == vb) continue;
    size_t ha = 0, hb = 0, len = 0, plen = 0;
    if (hdr[c[i].col] != SIZE_MAX) {
      ha = c[hdr[c[i].col]].start;
      hb = c[hdr[c[i].col]].end;
      trim(tx->cp, &ha, &hb);
    }
    if (ha < hb) {
      memcpy(buf, utf8 + tx->u8[ha], tx->u8[hb] - tx->u8[ha]);
      len = tx->u8[hb] - tx->u8[ha];
      memcpy(buf + len, ": ", 2);
      len += 2;
      plen = hb - ha + 2;
    }
    const size_t ca = c[i].start, cb = c[i].end;
    memcpy(buf + len, utf8 + tx->u8[ca], tx->u8[cb] - tx->u8[ca]);
    len += tx->u8[cb] - tx->u8[ca];
    pii_text sub;
    if (pii_text_init(&sub, buf, len)) {
      rc = PII_ERR_NOMEM;
      break;
    }
    pii_cspan *sp;
    size_t ns;
    rc = detect_spans(m, &sub, &o2, &sp, &ns);
    for (size_t j = 0; !rc && j < ns; j++) {
      if (sp[j].end <= plen) continue;
      const size_t a = ca + (sp[j].start > plen ? sp[j].start - plen : 0), e = ca + sp[j].end - plen, b = e < cb ? e : cb;
      if (a >= b) continue;
      pii_cspan *x = pii_vec_push(out);
      if (!x) {
        rc = PII_ERR_NOMEM;
        break;
      }
      *x = sp[j];
      x->start = a;
      x->end = b;
    }
    free(sp);
    pii_text_free(&sub);
  }
done:
  free(hdr);
  free(keys);
  free(ok);
  free(buf);
  pii_vec_free(&cells);
  return rc;
}

void pii_table_options_init(pii_table_options *t) {
  if (!t) return;
  memset(t, 0, sizeof *t);
  t->struct_size = sizeof *t;
  t->header = 1;
  t->vote = 1;
}

int pii_detect_table(const pii_model *m, const char *utf8, size_t len, const pii_options *opt, const pii_table_options *table,
                     pii_span **out, size_t *n_out) {
  if (!m || !out || !n_out || (!utf8 && len)) return PII_ERR_ARG;
  *out = NULL;
  *n_out = 0;
  pii_options o;
  if (pii_read_options(opt, &o) || len > (size_t)INT32_MAX) return PII_ERR_ARG;
  pii_table_options t;
  pii_table_options_init(&t);
  if (table) {
    if (table->struct_size != sizeof t) return PII_ERR_ARG;
    t = *table;
  }
  if (t.delimiter != 0 && t.delimiter != ',' && t.delimiter != '\t' && t.delimiter != ';' && t.delimiter != '|') return PII_ERR_ARG;
  if (t.context != PII_TABLE_CONTEXT_NONE && t.context != PII_TABLE_CONTEXT_HEADER) return PII_ERR_ARG;
  pii_text tx;
  if (pii_text_init(&tx, utf8 ? utf8 : "", len)) return PII_ERR_NOMEM;
  pii_cspan *comb, *res = NULL;
  size_t n, nres = 0;
  pii_vec ctx;
  pii_vec_init(&ctx, sizeof(pii_cspan));
  int rc = detect_spans(m, &tx, &o, &comb, &n);
  if (!rc && t.context == PII_TABLE_CONTEXT_HEADER && t.header) rc = header_context_spans(m, &tx, utf8 ? utf8 : "", &o, t.delimiter, &ctx);
  if (!rc)
    rc = pii_table_apply_lists(&tx, comb, n, ctx.p, ctx.n, t.delimiter, t.header != 0, t.vote != 0, o.labels,
                               o.whole_words != 0, o.lists, &res, &nres);
  pii_vec_free(&ctx);
  if (!rc) rc = emit(&tx, res, nres, out, n_out);
  free(res);
  free(comb);
  pii_text_free(&tx);
  return rc;
}

void pii_spans_free(pii_span *spans) { free(spans); }

int pii_tokenize(const pii_model *m, const char *utf8, size_t len, pii_token **out, size_t *n_out) {
  if (!m || !out || !n_out || (!utf8 && len)) return PII_ERR_ARG;
  *out = NULL;
  *n_out = 0;
  if (len > (size_t)INT32_MAX) return PII_ERR_ARG;
  pii_text tx;
  if (pii_text_init(&tx, utf8 ? utf8 : "", len)) return PII_ERR_NOMEM;
  tok_list tk;
  int rc = tokenize(m, &tx, &tk);
  if (!rc && tk.ids.n) {
    pii_token *res = calloc(tk.ids.n, sizeof *res);
    if (!res) rc = PII_ERR_NOMEM;
    else {
      const int32_t *ids = tk.ids.p, *st = tk.st.p, *en = tk.en.p;
      for (size_t i = 0; i < tk.ids.n; i++) {
        res[i].id = ids[i];
        res[i].cp_start = (size_t)st[i];
        res[i].cp_end = (size_t)en[i];
        res[i].byte_start = tx.u8[st[i]];
        res[i].byte_end = tx.u8[en[i]];
        res[i].u16_start = tx.u16[st[i]];
        res[i].u16_end = tx.u16[en[i]];
      }
      *out = res;
      *n_out = tk.ids.n;
    }
  }
  tok_list_free(&tk);
  pii_text_free(&tx);
  return rc;
}

void pii_tokens_free(pii_token *tokens) { free(tokens); }

// internal.h. The windows of model_spans, each run as model_spans runs it.
int pii_model_logits(const pii_model *m, const char *utf8, size_t len, float **out, size_t *n_out) {
  if (!m || !out || !n_out || (!utf8 && len) || len > (size_t)INT32_MAX) return PII_ERR_ARG;
  *out = NULL;
  *n_out = 0;
  pii_text tx;
  if (pii_text_init(&tx, utf8 ? utf8 : "", len)) return PII_ERR_NOMEM;
  tok_list tk;
  int rc = tokenize(m, &tx, &tk);
  const size_t n = tk.ids.n, win = PII_WINDOW - 2;
  int32_t *wids = NULL;
  pii_vec res;
  pii_vec_init(&res, sizeof(float));
  pii_ws ws = {0};
  if (rc || !n) goto done;
  wids = malloc((win + 2) * sizeof *wids);
  if (!wids || pii_ws_init(&ws, &m->eng, (int)((n < win ? n : win) + 2))) {
    rc = PII_ERR_NOMEM;
    goto done;
  }
  const size_t limit = n > PII_STRIDE + 1 ? n - PII_STRIDE : 1;
  for (size_t s = 0; s == 0 || (n > win && s < limit); s += win - PII_STRIDE) {  // the windows of model_spans
    const size_t wn = n - s < win ? n - s : win, rows = (wn + 2) * N_TAGS;
    wids[0] = pii_tok_bos(m->tok);
    memcpy(wids + 1, (const int32_t *)tk.ids.p + s, wn * sizeof *wids);
    wids[wn + 1] = pii_tok_eos(m->tok);
    const float *lg = pii_engine_run(&m->eng, &ws, wids, (int)wn + 2);
    if (!lg) {
      rc = PII_ERR_MODEL;
      goto done;
    }
    if (pii_vec_reserve(&res, res.n + rows)) {
      rc = PII_ERR_NOMEM;
      goto done;
    }
    memcpy((float *)res.p + res.n, lg, rows * sizeof(float));
    res.n += rows;
    if (n <= win) break;
  }
  *out = res.p;
  *n_out = res.n;
  res.p = NULL;
done:
  pii_vec_free(&res);
  pii_ws_free(&ws);
  free(wids);
  tok_list_free(&tk);
  pii_text_free(&tx);
  return rc;
}
