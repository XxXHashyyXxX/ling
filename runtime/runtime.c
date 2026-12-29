// Ling's runtime: memory, texts, lists, maps, dynamic values and error messages.
// It is linked into `ling` for programs that run in memory, and into every program that is built.
#include <math.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef _WIN32
#include <unistd.h>
#else
#include <malloc.h>
#include <process.h>
#endif

typedef int64_t i64;
typedef uint64_t u64;
typedef struct { i64 len; char s[]; } Text;                 // UTF-8, len in bytes, ends with a zero
typedef struct { i64 len, cap; char *data; } List;
typedef struct { i64 tag, v; } Any;
typedef struct { Text *name; i64 offset; } Field;
typedef struct { Text *name; void *fn; i64 arity; } Method;
typedef struct Desc { Text *name; struct Desc *parent; i64 nfields; Field *fields; i64 nmethods; Method *methods; void *vtable[]; } Desc;
typedef struct { void *fn; i64 arity; } Closure;
enum { NIL, BOOL, INT, FLOAT, TEXT, LIST, MAP, FN, OBJECT, CHAR };

// ---------- errors ----------

void ling_flush(void) { fflush(stdout); }
_Noreturn static void stop(const char *at) {
  if (at && *at) fprintf(stderr, "\n  at %s", at);
  fputc('\n', stderr);
  fflush(stderr);
  _exit(101);
}
_Noreturn void ling_trap(const char *msg, const char *at) { ling_flush(); fprintf(stderr, "Error while running: %s", msg); stop(at); }
_Noreturn void ling_trap_text(Text *msg, const char *at) { ling_trap(msg->s, at); }
_Noreturn void ling_trap_index(i64 i, i64 len, const char *at) {
  ling_flush();
  fprintf(stderr, "Error while running: index %lld is outside a list of %lld item%s", (long long)i, (long long)len, len == 1 ? "" : "s");
  stop(at);
}

// ---------- memory: a mark and sweep collector ----------
// Small objects live in pages of equal cells, large ones on their own. The stack and all
// objects are searched for anything that looks like a pointer, so nothing ever moves.

#define PAGE 65536
typedef struct Page { u64 magic; i64 cell, count; int atomic; struct Page *next; char *first; unsigned char *marks; } Page;
typedef struct { char *p; i64 size; int mark, atomic; } Big;
typedef struct Free { struct Free *next; } Free;
static const int SIZES[] = {16, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768, 1024, 1536, 2048};
#define CLASSES 14
static Free *free_cells[2][CLASSES];
static Page *pages;
static Page **table;
static i64 table_cap, page_count;
static Big *bigs;
static i64 big_count, big_cap;
static i64 since, limit = 64 << 20, live;
static char *stack_base;
static struct { char *p; i64 size; } *roots;
static i64 root_count, root_cap;
static void **todo;
static i64 todo_len, todo_cap;

static i64 slot_of(void *p) { return (i64)(((u64)p >> 16) * 0x9E3779B97F4A7C15ull >> 20) & (table_cap - 1); }
static void table_add(Page *p) { i64 i = slot_of(p); while (table[i]) i = (i + 1) & (table_cap - 1); table[i] = p; }
static Page *page_of(void *p) {
  if (!table_cap) return 0;
  Page *b = (Page *)((u64)p & ~(u64)(PAGE - 1));
  for (i64 i = slot_of(b); table[i]; i = (i + 1) & (table_cap - 1)) if (table[i] == b) return b;
  return 0;
}
static void *need(void *p) { if (!p) ling_trap("the program ran out of memory", ""); return p; }
static void new_page(int cls, int atomic) {
  Page *p = 0;
#ifdef _WIN32
  p = _aligned_malloc(PAGE, PAGE);
#else
  if (posix_memalign((void **)&p, PAGE, PAGE)) p = 0;
#endif
  need(p);
  i64 cell = SIZES[cls], count = (PAGE - sizeof(Page) - 16) / (cell + 1);
  p->magic = 1; p->cell = cell; p->atomic = atomic; p->marks = (unsigned char *)(p + 1);
  p->first = (char *)(((u64)(p->marks + count) + 15) & ~15ull);
  while (p->first + cell * count > (char *)p + PAGE) count--;
  p->count = count;
  memset(p->marks, 0, count);
  p->next = pages; pages = p; page_count++;
  if (page_count * 2 > table_cap) {
    table_cap = table_cap ? table_cap * 2 : 256;
    free(table);
    table = need(calloc(table_cap, sizeof *table));
    for (Page *q = pages; q; q = q->next) table_add(q);
  } else table_add(p);
  for (i64 i = count - 1; i >= 0; i--) { Free *f = (Free *)(p->first + i * cell); f->next = free_cells[atomic][cls]; free_cells[atomic][cls] = f; }
}
static int by_address(const void *a, const void *b) { char *x = ((Big *)a)->p, *y = ((Big *)b)->p; return x < y ? -1 : x > y; }
static void push(void *p) { if (todo_len == todo_cap) { todo_cap = todo_cap ? todo_cap * 2 : 4096; todo = need(realloc(todo, todo_cap * sizeof *todo)); } todo[todo_len++] = p; }
static void mark(void *p) {
  Page *g = page_of(p);
  if (g) {
    if ((char *)p < g->first) return;
    i64 i = ((char *)p - g->first) / g->cell;
    if (i >= g->count || g->marks[i]) return;
    g->marks[i] = 1; live += g->cell;
    if (!g->atomic) { push(g->first + i * g->cell); push((void *)g->cell); }
    return;
  }
  i64 lo = 0, hi = big_count;
  while (lo < hi) { i64 m = (lo + hi) / 2; if (bigs[m].p + bigs[m].size <= (char *)p) lo = m + 1; else hi = m; }
  if (lo < big_count && (char *)p >= bigs[lo].p && !bigs[lo].mark) { bigs[lo].mark = 1; live += bigs[lo].size; if (!bigs[lo].atomic) { push(bigs[lo].p); push((void *)bigs[lo].size); } }
}
__attribute__((no_sanitize("address"))) static void scan(char *p, i64 size) { for (char **q = (char **)(((u64)p + 7) & ~7ull); (char *)(q + 1) <= p + size; q++) if (*q) mark(*q); }
static __attribute__((noinline)) void collect(void) {
  __builtin_unwind_init(); // puts the registers on the stack, where they are found
  char *volatile here = __builtin_alloca(16);
  live = 0;
  qsort(bigs, big_count, sizeof *bigs, by_address);
  if (stack_base) scan(here, stack_base - here);
  for (i64 i = 0; i < root_count; i++) scan(roots[i].p, roots[i].size);
  while (todo_len) { i64 n = (i64)todo[--todo_len]; char *p = todo[--todo_len]; scan(p, n); }
  memset(free_cells, 0, sizeof free_cells);
  for (Page *p = pages; p; p = p->next) {
    int cls = 0;
    while (SIZES[cls] != p->cell) cls++;
    for (i64 i = 0; i < p->count; i++) { if (p->marks[i]) { p->marks[i] = 0; continue; } Free *f = (Free *)(p->first + i * p->cell); f->next = free_cells[p->atomic][cls]; free_cells[p->atomic][cls] = f; }
  }
  i64 n = 0;
  for (i64 i = 0; i < big_count; i++) { if (bigs[i].mark) { bigs[i].mark = 0; bigs[n++] = bigs[i]; } else free(bigs[i].p); }
  big_count = n;
  since = 0;
  limit = live > (64 << 20) ? live : 64 << 20;
}
static void *alloc(i64 size, int atomic) {
  if (size < 0) ling_trap("the program ran out of memory", "");
  if (size == 0) size = 1;
  if (since > limit) collect();
  since += size;
  if (size <= 2048) {
    int c = 0;
    while (SIZES[c] < size) c++;
    if (!free_cells[atomic][c]) new_page(c, atomic);
    Free *f = free_cells[atomic][c];
    free_cells[atomic][c] = f->next;
    return memset(f, 0, SIZES[c]);
  }
  char *p = need(calloc(1, size));
  if (big_count == big_cap) { big_cap = big_cap ? big_cap * 2 : 64; bigs = need(realloc(bigs, big_cap * sizeof *bigs)); }
  bigs[big_count++] = (Big){p, size, 0, atomic};
  return p;
}
void *ling_alloc(i64 size) { return alloc(size, 0); }
void ling_root(void *p, i64 size) { if (root_count == root_cap) { root_cap = root_cap ? root_cap * 2 : 64; roots = need(realloc(roots, root_cap * sizeof *roots)); } roots[root_count].p = p; roots[root_count++].size = size; }

#ifndef _WIN32
static void on_segv(int sig, siginfo_t *info, void *ctx) {
  (void)ctx;
  char *a = info->si_addr;

  const char *m = "\nError while running: the program used up its stack; a function may call itself without end\n";
  if (sig == SIGSEGV && stack_base && a < stack_base && a > stack_base - (1ll << 33)) { fflush(stdout); if (write(2, m + 1, strlen(m) - 1)) {} }
  else { const char *n = "Error while running: the program used memory that does not belong to it\n"; if (write(2, n, strlen(n))) {} }
  _exit(101);
}
#endif
void ling_start(void *base) {
  stack_base = base;
#ifndef _WIN32
  static char alt[65536];
  stack_t st = {.ss_sp = alt, .ss_size = sizeof alt};
  sigaltstack(&st, 0);
  struct sigaction sa = {0};
  sa.sa_sigaction = on_segv;
  sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
  sigaction(SIGSEGV, &sa, 0);
  sigaction(SIGBUS, &sa, 0);
#endif
}

// ---------- texts ----------

Text *ling_text_new(const char *s, i64 len) { Text *t = alloc(sizeof(Text) + len + 1, 1); t->len = len; memcpy(t->s, s, len); t->s[len] = 0; return t; }
Text *ling_text_from_c(const char *s) { return ling_text_new(s ? s : "", s ? (i64)strlen(s) : 0); }
Text *ling_text_concat(Text *a, Text *b) { Text *t = alloc(sizeof(Text) + a->len + b->len + 1, 1); t->len = a->len + b->len; memcpy(t->s, a->s, a->len); memcpy(t->s + a->len, b->s, b->len); t->s[t->len] = 0; return t; }
i64 ling_text_eq(Text *a, Text *b) { return a == b || (a->len == b->len && !memcmp(a->s, b->s, a->len)); }
i64 ling_text_cmp(Text *a, Text *b) { i64 n = a->len < b->len ? a->len : b->len; int c = memcmp(a->s, b->s, n); return c ? (c < 0 ? -1 : 1) : (a->len > b->len) - (a->len < b->len); }
static i64 step(const char *p) { unsigned char c = *p; return c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4; }
static int ascii(Text *t) { for (i64 i = 0; i < t->len; i++) if (t->s[i] & 0x80) return 0; return 1; }
i64 ling_text_len(Text *t) { i64 n = 0; for (i64 i = 0; i < t->len; i++) n += (t->s[i] & 0xC0) != 0x80; return n; }
static i64 byte_at(Text *t, i64 chars) { if (ascii(t)) return chars < t->len ? chars : t->len; i64 i = 0; while (chars-- > 0 && i < t->len) i += step(t->s + i); return i; }
Text *ling_text_slice(Text *t, i64 a, i64 b) { i64 n = ling_text_len(t); if (a < 0) a += n; if (b < 0) b += n; if (a < 0) a = 0; if (b > n) b = n; if (a >= b) return ling_text_new("", 0); i64 x = byte_at(t, a), y = byte_at(t, b); return ling_text_new(t->s + x, y - x); }
Text *ling_text_at(Text *t, i64 i, const char *at) { i64 n = ling_text_len(t); if (i < 0 || i >= n) { ling_flush(); fprintf(stderr, "Error while running: position %lld is outside a text of %lld characters", (long long)i, (long long)n); stop(at); } return ling_text_slice(t, i, i + 1); }
// The character that starts at a byte position; the position moves on.
Text *ling_text_next(Text *t, i64 *pos) { i64 p = *pos, n = step(t->s + p); if (p + n > t->len) n = t->len - p; *pos = p + n; return ling_text_new(t->s + p, n); }
static i64 find(Text *t, Text *x, i64 from) { if (!x->len) return from; for (i64 i = from; i + x->len <= t->len; i++) if (!memcmp(t->s + i, x->s, x->len)) return i; return -1; }
i64 ling_text_contains(Text *t, Text *x) { return find(t, x, 0) >= 0; }
i64 ling_text_starts(Text *t, Text *x) { return t->len >= x->len && !memcmp(t->s, x->s, x->len); }
i64 ling_text_ends(Text *t, Text *x) { return t->len >= x->len && !memcmp(t->s + t->len - x->len, x->s, x->len); }
Text *ling_text_repeat(Text *t, i64 n) { if (n < 0) n = 0; Text *r = alloc(sizeof(Text) + t->len * n + 1, 1); r->len = t->len * n; for (i64 i = 0; i < n; i++) memcpy(r->s + i * t->len, t->s, t->len); r->s[r->len] = 0; return r; }
Text *ling_text_upper(Text *t) { Text *r = ling_text_new(t->s, t->len); for (i64 i = 0; i < r->len; i++) if (r->s[i] >= 'a' && r->s[i] <= 'z') r->s[i] -= 32; return r; }
Text *ling_text_lower(Text *t) { Text *r = ling_text_new(t->s, t->len); for (i64 i = 0; i < r->len; i++) if (r->s[i] >= 'A' && r->s[i] <= 'Z') r->s[i] += 32; return r; }
static int blank(char c) { return c == ' ' || (c >= 9 && c <= 13); }
Text *ling_text_trim(Text *t) { i64 a = 0, b = t->len; while (a < b && blank(t->s[a])) a++; while (b > a && blank(t->s[b - 1])) b--; return ling_text_new(t->s + a, b - a); }
Text *ling_text_replace(Text *t, Text *x, Text *y) {
  if (!x->len) return t;
  i64 n = 0, p = 0;
  while ((p = find(t, x, p)) >= 0) { n++; p += x->len; }
  Text *r = alloc(sizeof(Text) + t->len + n * (y->len - x->len) + 1, 1);
  char *o = r->s;
  i64 from = 0;
  while ((p = find(t, x, from)) >= 0) { memcpy(o, t->s + from, p - from); o += p - from; memcpy(o, y->s, y->len); o += y->len; from = p + x->len; }
  memcpy(o, t->s + from, t->len - from); o += t->len - from;
  *o = 0; r->len = o - r->s;
  return r;
}
i64 ling_text_to_int(Text *t, i64 *out) { char *e; Text *s = ling_text_trim(t); if (!s->len) return 0; *out = strtoll(s->s, &e, 10); return *e == 0; }
i64 ling_text_to_float(Text *t, double *out) { char *e; Text *s = ling_text_trim(t); if (!s->len) return 0; *out = strtod(s->s, &e); return *e == 0; }
Text *ling_char_text(int32_t c) { char b[4]; int n; if (c < 0x80) { b[0] = c; n = 1; } else if (c < 0x800) { b[0] = 0xC0 | c >> 6; b[1] = 0x80 | (c & 63); n = 2; } else if (c < 0x10000) { b[0] = 0xE0 | c >> 12; b[1] = 0x80 | (c >> 6 & 63); b[2] = 0x80 | (c & 63); n = 3; } else { b[0] = 0xF0 | c >> 18; b[1] = 0x80 | (c >> 12 & 63); b[2] = 0x80 | (c >> 6 & 63); b[3] = 0x80 | (c & 63); n = 4; } return ling_text_new(b, n); }
Text *ling_read_line(void) {
  ling_flush();
  char *b = 0; size_t n = 0;
  i64 len = 0; int c;
  while ((c = getchar()) != EOF && c != '\n') { if (len + 1 >= (i64)n) { n = n ? n * 2 : 128; b = need(realloc(b, n)); } b[len++] = c; }
  if (c == EOF && !len) { free(b); return 0; }
  if (len && b[len - 1] == '\r') len--;
  Text *t = ling_text_new(b ? b : "", len);
  free(b);
  return t;
}

// ---------- building texts ----------

typedef struct { char *p; i64 len, cap; } Sb;
void *ling_sb_new(void) { Sb *s = need(malloc(sizeof *s)); s->len = 0; s->cap = 64; s->p = need(malloc(64)); return s; }
static void add(Sb *s, const char *p, i64 n) { if (s->len + n > s->cap) { while (s->len + n > s->cap) s->cap *= 2; s->p = need(realloc(s->p, s->cap)); } memcpy(s->p + s->len, p, n); s->len += n; }
void ling_sb_c(Sb *s, const char *p) { add(s, p, strlen(p)); }
void ling_sb_text(Sb *s, Text *t) { add(s, t->s, t->len); }
void ling_sb_quoted(Sb *s, Text *t) { add(s, "\"", 1); for (i64 i = 0; i < t->len; i++) { char c = t->s[i]; if (c == '"' || c == '\\') { add(s, "\\", 1); add(s, &c, 1); } else if (c == '\n') add(s, "\\n", 2); else add(s, &c, 1); } add(s, "\"", 1); }
void ling_sb_int(Sb *s, i64 v) { char b[32]; add(s, b, snprintf(b, sizeof b, "%lld", (long long)v)); }
void ling_sb_uint(Sb *s, u64 v) { char b[32]; add(s, b, snprintf(b, sizeof b, "%llu", (unsigned long long)v)); }
// The shortest number that is read back as the same value.
static void put_float(Sb *s, double v, int single) {
  char b[40];
  int n = 0;
  if (isnan(v)) n = snprintf(b, sizeof b, "nan");
  else if (isinf(v)) n = snprintf(b, sizeof b, v < 0 ? "-inf" : "inf");
  else { for (int d = single ? 6 : 15; d <= 17; d++) { n = snprintf(b, sizeof b, "%.*g", d, v); if (single ? strtof(b, 0) == (float)v : strtod(b, 0) == v) break; } if (fabs(v) >= 1e6 && fabs(v) < 1e16 && strchr(b, 'e')) n = snprintf(b, sizeof b, "%.0f", v); if (!strpbrk(b, ".e")) { b[n++] = '.'; b[n++] = '0'; } }
  add(s, b, n);
}
void ling_sb_float(Sb *s, double v) { put_float(s, v, 0); }
void ling_sb_single(Sb *s, double v) { put_float(s, v, 1); }
void ling_sb_char(Sb *s, int32_t c) { ling_sb_text(s, ling_char_text(c)); }
Text *ling_sb_done(Sb *s) { Text *t = ling_text_new(s->p, s->len); free(s->p); free(s); return t; }
void ling_sb_print(Sb *s, i64 nl) { fwrite(s->p, 1, s->len, stdout); if (nl) fputc('\n', stdout); free(s->p); free(s); }

// ---------- lists ----------

List *ling_list_new(i64 size, i64 len) { List *l = alloc(sizeof(List), 0); l->len = l->cap = len; l->data = len ? alloc(len * size, 0) : 0; return l; }
char *ling_list_push(List *l, i64 size) {
  if (l->len == l->cap) { i64 c = l->cap ? l->cap * 2 : 4; char *d = alloc(c * size, 0); if (l->len) memcpy(d, l->data, l->len * size); l->data = d; l->cap = c; }
  return l->data + l->len++ * size;
}
void ling_list_extend(List *l, List *m, i64 size) { i64 n = m->len; for (i64 i = 0; i < n; i++) { char *p = ling_list_push(l, size); memcpy(p, m->data + i * size, size); } }
List *ling_list_concat(List *a, List *b, i64 size) { List *l = ling_list_new(size, a->len + b->len); if (a->len) memcpy(l->data, a->data, a->len * size); if (b->len) memcpy(l->data + a->len * size, b->data, b->len * size); return l; }
List *ling_list_slice(List *l, i64 a, i64 b, i64 size) { if (a < 0) a += l->len; if (b < 0) b += l->len; if (a < 0) a = 0; if (b > l->len) b = l->len; if (a > b) a = b; List *r = ling_list_new(size, b - a); if (b > a) memcpy(r->data, l->data + a * size, (b - a) * size); return r; }
List *ling_list_reverse(List *l, i64 size) { List *r = ling_list_new(size, l->len); for (i64 i = 0; i < l->len; i++) memcpy(r->data + i * size, l->data + (l->len - 1 - i) * size, size); return r; }
static int compare(const char *a, const char *b, i64 kind, i64 size);
static void sort(char *a, char *tmp, i64 n, i64 size, i64 kind) {
  if (n < 2) return;
  i64 m = n / 2;
  sort(a, tmp, m, size, kind);
  sort(a + m * size, tmp, n - m, size, kind);
  memcpy(tmp, a, m * size);
  i64 i = 0, j = m, k = 0;
  while (i < m) { if (j < n && compare(a + j * size, tmp + i * size, kind, size) < 0) { memmove(a + k * size, a + j * size, size); j++; } else { memcpy(a + k * size, tmp + i * size, size); i++; } k++; }
}
List *ling_list_sort(List *l, i64 size, i64 kind) { List *r = ling_list_slice(l, 0, l->len, size); if (r->len > 1) { char *t = alloc(r->len * size, 0); sort(r->data, t, r->len, size, kind); } return r; }
List *ling_text_split(Text *t, Text *x) {
  List *l = ling_list_new(8, 0);
  i64 from = 0, p;
  if (!x->len) { while (from < t->len) { Text *c = ling_text_next(t, &from); *(Text **)ling_list_push(l, 8) = c; } return l; }
  while ((p = find(t, x, from)) >= 0) { Text *c = ling_text_new(t->s + from, p - from); *(Text **)ling_list_push(l, 8) = c; from = p + x->len; }
  Text *c = ling_text_new(t->s + from, t->len - from);
  *(Text **)ling_list_push(l, 8) = c;
  return l;
}
Text *ling_text_join(List *l, Text *x) { Sb *s = ling_sb_new(); for (i64 i = 0; i < l->len; i++) { if (i) ling_sb_text(s, x); ling_sb_text(s, ((Text **)l->data)[i]); } return ling_sb_done(s); }

// ---------- dynamic values ----------

static const char *TAGS[] = {"nothing", "a truth value", "a whole number", "a number", "a text", "a list", "a map", "a function", "an object", "a character"};
static double num(Any *a) { double d; if (a->tag == INT) return (double)a->v; memcpy(&d, &a->v, 8); return d; }
static void set_float(Any *o, double d) { o->tag = FLOAT; memcpy(&o->v, &d, 8); }
i64 ling_any_eq(Any *a, Any *b) {
  if ((a->tag == INT || a->tag == FLOAT) && (b->tag == INT || b->tag == FLOAT)) return a->tag == INT && b->tag == INT ? a->v == b->v : num(a) == num(b);
  if (a->tag != b->tag) return 0;
  if (a->tag == TEXT) return ling_text_eq((Text *)a->v, (Text *)b->v);
  if (a->tag == LIST) { List *x = (List *)a->v, *y = (List *)b->v; if (x->len != y->len) return 0; for (i64 i = 0; i < x->len; i++) if (!ling_any_eq((Any *)x->data + i, (Any *)y->data + i)) return 0; return 1; }
  return a->tag == NIL || a->v == b->v;
}
_Noreturn static void wrong(const char *what, Any *a, Any *b, const char *at) { ling_flush(); fprintf(stderr, "Error while running: cannot %s %s", what, TAGS[a->tag]); if (b) fprintf(stderr, " and %s", TAGS[b->tag]); stop(at); }
static int any_cmp(Any *a, Any *b, const char *at) {
  if (a->tag == INT && b->tag == INT) return (a->v > b->v) - (a->v < b->v);
  if ((a->tag == INT || a->tag == FLOAT) && (b->tag == INT || b->tag == FLOAT)) { double x = num(a), y = num(b); return x < y ? -1 : x > y ? 1 : x == y ? 0 : 2; }
  if (a->tag == TEXT && b->tag == TEXT) return (int)ling_text_cmp((Text *)a->v, (Text *)b->v);
  wrong("compare", a, b, at);
}
i64 ling_ipow(i64 a, i64 b, const char *at) { if (b < 0) ling_trap("a whole number cannot be raised to a negative power", at); i64 r = 1; while (b) { if (b & 1 && __builtin_mul_overflow(r, a, &r)) ling_trap("the result of a calculation is too large", at); b >>= 1; if (b && __builtin_mul_overflow(a, a, &a)) ling_trap("the result of a calculation is too large", at); } return r; }
enum { ADD, SUB, MUL, DIV, FLOORDIV, REM, MOD, POW, LT, LE, GT, GE, BAND, BOR, BXOR, SHL, SHR };
// flags: 1 = division rounds down, 2 = numbers wrap around
void ling_any_op(i64 op, Any *a, Any *b, Any *o, i64 flags, const char *at) {
  if (op >= LT && op <= GE) { int c = any_cmp(a, b, at); o->tag = BOOL; o->v = c == 2 ? 0 : op == LT ? c < 0 : op == LE ? c <= 0 : op == GT ? c > 0 : c >= 0; return; }
  if (a->tag == INT && b->tag == INT) {
    i64 x = a->v, y = b->v, r = 0; int over = 0;
    switch (op) {
      case ADD: over = __builtin_add_overflow(x, y, &r); break;
      case SUB: over = __builtin_sub_overflow(x, y, &r); break;
      case MUL: over = __builtin_mul_overflow(x, y, &r); break;
      case BAND: r = x & y; break; case BOR: r = x | y; break; case BXOR: r = x ^ y; break; case SHL: r = (i64)((u64)x << (y & 63)); break; case SHR: r = x >> (y & 63); break;
      case POW: if (y < 0) { set_float(o, pow((double)x, (double)y)); return; } r = ling_ipow(x, y, at); break;
      default:
        if (!y) ling_trap("division by zero", at);
        if (y == -1) { r = op == DIV || op == FLOORDIV ? (i64)(0 - (u64)x) : 0; break; }
        if (op == REM) r = x % y; else if (op == MOD) r = (x % y + y) % y; else { r = x / y; if ((op == FLOORDIV || flags & 1) && x % y && (x < 0) != (y < 0)) r--; }
    }
    if (over && !(flags & 2)) ling_trap("the result of a calculation is too large", at);
    o->tag = INT; o->v = r;
    return;
  }
  if ((a->tag == INT || a->tag == FLOAT) && (b->tag == INT || b->tag == FLOAT) && op <= POW) {
    double x = num(a), y = num(b);
    set_float(o, op == ADD ? x + y : op == SUB ? x - y : op == MUL ? x * y : op == DIV ? x / y : op == FLOORDIV ? floor(x / y) : op == REM ? fmod(x, y) : op == MOD ? x - y * floor(x / y) : pow(x, y));
    return;
  }
  if (op == ADD && a->tag == TEXT && b->tag == TEXT) { Text *t = ling_text_concat((Text *)a->v, (Text *)b->v); o->tag = TEXT; o->v = (i64)t; return; }
  if (op == ADD && a->tag == LIST && b->tag == LIST) { List *l = ling_list_concat((List *)a->v, (List *)b->v, 16); o->tag = LIST; o->v = (i64)l; return; }
  if (op == MUL && a->tag == TEXT && b->tag == INT) { Text *t = ling_text_repeat((Text *)a->v, b->v); o->tag = TEXT; o->v = (i64)t; return; }
  static const char *NAMES[] = {"add", "subtract", "multiply", "divide", "divide", "divide", "divide", "calculate a power of"};
  wrong(op <= POW ? NAMES[op] : "combine the bits of", a, b, at);
}
void ling_any_neg(Any *a, Any *o, const char *at) { if (a->tag == INT) { o->tag = INT; o->v = (i64)(0 - (u64)a->v); } else if (a->tag == FLOAT) set_float(o, -num(a)); else wrong("negate", a, 0, at); }
void *ling_map_new(i64 ks, i64 vs, i64 kind);
typedef struct { i64 len, cap, ks, vs, kind, used; i64 *index; char *data; } Map; // an entry: alive (8 bytes), key, value
// mode: 0 = only true and false, 1 = C, 2 = Python, 3 = JavaScript
i64 ling_any_truthy(Any *a, i64 mode, const char *at) {
  if (a->tag == BOOL) return a->v;
  if (mode == 0) { ling_flush(); fprintf(stderr, "Error while running: a condition has to be true or false, but this is %s", TAGS[a->tag]); stop(at); }
  switch (a->tag) { case NIL: return 0; case INT: return a->v != 0; case FLOAT: { double d = num(a); return d != 0 && !isnan(d); } case TEXT: return mode == 1 || ((Text *)a->v)->len != 0; case LIST: return mode != 2 || ((List *)a->v)->len != 0; case MAP: return mode != 2 || ((Map *)a->v)->len != 0; }
  return 1;
}
void ling_any_show(Sb *s, Any *a, i64 inside) {
  switch (a->tag) {
    case NIL: ling_sb_c(s, "nothing"); break;
    case BOOL: ling_sb_c(s, a->v ? "true" : "false"); break;
    case INT: ling_sb_int(s, a->v); break;
    case FLOAT: ling_sb_float(s, num(a)); break;
    case TEXT: if (inside) ling_sb_quoted(s, (Text *)a->v); else ling_sb_text(s, (Text *)a->v); break;
    case CHAR: ling_sb_char(s, (int32_t)a->v); break;
    case LIST: { List *l = (List *)a->v; ling_sb_c(s, "["); for (i64 i = 0; i < l->len; i++) { if (i) ling_sb_c(s, ", "); ling_any_show(s, (Any *)l->data + i, 1); } ling_sb_c(s, "]"); break; }
    case MAP: { Map *m = (Map *)a->v; ling_sb_c(s, "{"); int first = 1; for (i64 i = 0; i < m->used; i++) { char *e = m->data + i * 40; if (!*(i64 *)e) continue; if (!first) ling_sb_c(s, ", "); first = 0; ling_any_show(s, (Any *)(e + 8), 1); ling_sb_c(s, ": "); ling_any_show(s, (Any *)(e + 24), 1); } ling_sb_c(s, "}"); break; }
    case FN: ling_sb_c(s, "<function>"); break;
    default: ling_sb_c(s, "<"); ling_sb_text(s, (*(Desc **)a->v)->name); ling_sb_c(s, ">");
  }
}
i64 ling_any_as(Any *a, i64 tag, const char *at) {
  if (a->tag == tag) return a->v;
  if (tag == FLOAT && a->tag == INT) { Any o; set_float(&o, (double)a->v); return o.v; }
  ling_flush(); fprintf(stderr, "Error while running: %s is needed here, but this is %s", TAGS[tag], TAGS[a->tag]); stop(at);
}
void *ling_any_fn(Any *a, i64 n, const char *at) {
  if (a->tag != FN) { ling_flush(); fprintf(stderr, "Error while running: this is %s, not a function, so it cannot be called", TAGS[a->tag]); stop(at); }
  Closure *c = (Closure *)a->v;
  if (c->arity != n) { ling_flush(); fprintf(stderr, "Error while running: this function takes %lld argument%s, but this call has %lld", (long long)c->arity, c->arity == 1 ? "" : "s", (long long)n); stop(at); }
  return c;
}
i64 ling_is_a(Desc *d, Desc *want) { for (; d; d = d->parent) if (d == want) return 1; return 0; }
void *ling_method(Desc *d, Text *name) { for (; d; d = d->parent) for (i64 i = 0; i < d->nmethods; i++) if (d->methods[i].name == name || ling_text_eq(d->methods[i].name, name)) return d->methods[i].fn; return 0; }
static Any *object_field(Any *a, Text *name) { char *o = (char *)a->v; Desc *d = *(Desc **)o; for (i64 i = 0; i < d->nfields; i++) if (ling_text_eq(d->fields[i].name, name)) return (Any *)(o + d->fields[i].offset); return 0; }

// ---------- maps: in the order in which keys were added ----------
// kind: 0 = bits, 1 = text, 2 = dynamic, 3 = float

static u64 mix(u64 x) { x ^= x >> 32; x *= 0xd6e8feb86659fd93ull; x ^= x >> 32; return x; }
static u64 hash_text(Text *t) { u64 h = 1469598103934665603ull; for (i64 i = 0; i < t->len; i++) h = (h ^ (unsigned char)t->s[i]) * 1099511628211ull; return mix(h); }
static u64 bits(const char *k, i64 size) { u64 x = 0; memcpy(&x, k, size > 8 ? 8 : size); return x; }
static u64 hash(const char *k, i64 kind, i64 size) {
  if (kind == 1) return hash_text(*(Text **)k);
  if (kind == 2) { Any *a = (Any *)k; if (a->tag == TEXT) return hash_text((Text *)a->v); if (a->tag == FLOAT && num(a) == (double)(i64)num(a)) return mix((u64)(i64)num(a)); return mix((u64)a->v); }
  return mix(bits(k, size));
}
static int same_key(const char *a, const char *b, i64 kind, i64 size) { return kind == 1 ? (int)ling_text_eq(*(Text **)a, *(Text **)b) : kind == 2 ? (int)ling_any_eq((Any *)a, (Any *)b) : kind == 3 ? *(double *)a == *(double *)b : !memcmp(a, b, size); }
static int compare(const char *a, const char *b, i64 kind, i64 size) {
  if (kind == 1) return (int)ling_text_cmp(*(Text **)a, *(Text **)b);
  if (kind == 2) return any_cmp((Any *)a, (Any *)b, "");
  if (kind == 3) { double x = *(double *)a, y = *(double *)b; return (x > y) - (x < y); }
  u64 x = bits(a, size), y = bits(b, size);
  if (kind == 4) return (x > y) - (x < y); // without a sign
  i64 s = 64 - (size > 8 ? 8 : size) * 8, p = (i64)(x << s) >> s, q = (i64)(y << s) >> s;
  return (p > q) - (p < q);
}
#define ENTRY(m, i) ((m)->data + (i) * (8 + (m)->ks + (m)->vs))
void *ling_map_new(i64 ks, i64 vs, i64 kind) { Map *m = alloc(sizeof(Map), 0); m->ks = ks; m->vs = vs; m->kind = kind; return m; }
static i64 lookup(Map *m, const char *k, i64 *slot) {
  if (!m->cap) return -1;
  for (i64 i = hash(k, m->kind, m->ks) & (m->cap - 1);; i = (i + 1) & (m->cap - 1)) { i64 e = m->index[i]; if (!e) { if (slot) *slot = i; return -1; } if (*(i64 *)ENTRY(m, e - 1) && same_key(ENTRY(m, e - 1) + 8, k, m->kind, m->ks)) { if (slot) *slot = i; return e - 1; } }
}
char *ling_map_get(Map *m, const char *k) { i64 e = lookup(m, k, 0); return e < 0 ? 0 : ENTRY(m, e) + 8 + m->ks; }
char *ling_map_set(Map *m, const char *k) {
  i64 slot = 0, e = lookup(m, k, &slot);
  if (e >= 0) return ENTRY(m, e) + 8 + m->ks;
  if ((m->used + 1) * 2 > m->cap) {
    i64 cap = m->cap ? (m->len * 4 > m->cap ? m->cap * 2 : m->cap) : 8;
    i64 *index = alloc(cap * 8, 1);
    char *old = m->data, *data = alloc((cap / 2) * (8 + m->ks + m->vs), 0);
    i64 n = 0, size = 8 + m->ks + m->vs;
    for (i64 i = 0; i < m->used; i++) if (*(i64 *)(old + i * size)) memcpy(data + n++ * size, old + i * size, size);
    m->data = data; m->index = index; m->cap = cap; m->used = m->len = n;
    for (i64 i = 0; i < n; i++) { i64 s = hash(ENTRY(m, i) + 8, m->kind, m->ks) & (cap - 1); while (index[s]) s = (s + 1) & (cap - 1); index[s] = i + 1; }
    lookup(m, k, &slot);
  }
  m->index[slot] = ++m->used; m->len++;
  char *p = ENTRY(m, m->used - 1);
  *(i64 *)p = 1;
  memcpy(p + 8, k, m->ks);
  return p + 8 + m->ks;
}
void ling_map_delete(Map *m, const char *k) { i64 e = lookup(m, k, 0); if (e >= 0) { memset(ENTRY(m, e), 0, 8); m->len--; } }
// The next entry at or after *pos: a pointer to its key, or null at the end.
char *ling_map_next(Map *m, i64 *pos) { while (*pos < m->used) { char *e = ENTRY(m, *pos); ++*pos; if (*(i64 *)e) return e + 8; } return 0; }
_Noreturn void ling_trap_key(Map *m, const char *k, const char *at) {
  Sb *s = ling_sb_new();
  if (m->kind == 1) ling_sb_quoted(s, *(Text **)k); else if (m->kind == 2) ling_any_show(s, (Any *)k, 1); else if (m->kind == 3) ling_sb_float(s, *(double *)k); else ling_sb_int(s, (i64)bits(k, m->ks));
  ling_flush(); fprintf(stderr, "Error while running: the map has no key %s", ling_sb_done(s)->s); stop(at);
}

// ---------- items of dynamic values ----------

i64 ling_any_len(Any *a, const char *at) { if (a->tag == LIST) return ((List *)a->v)->len; if (a->tag == MAP) return ((Map *)a->v)->len; if (a->tag == TEXT) return ling_text_len((Text *)a->v); wrong("take the length of", a, 0, at); }
// Where an item is; with `make`, a missing key of a map is added.
Any *ling_any_item(Any *a, Any *i, i64 make, const char *at) {
  if (a->tag == LIST) { List *l = (List *)a->v; i64 k = ling_any_as(i, INT, at); if (k < 0 || k >= l->len) ling_trap_index(k, l->len, at); return (Any *)l->data + k; }
  if (a->tag == MAP) { Map *m = (Map *)a->v; char *p = make ? ling_map_set(m, (char *)i) : ling_map_get(m, (char *)i); if (!p) ling_trap_key(m, (char *)i, at); return (Any *)p; }
  if (a->tag == TEXT && !make) { Text *t = ling_text_at((Text *)a->v, ling_any_as(i, INT, at), at); Any *r = alloc(16, 0); r->tag = TEXT; r->v = (i64)t; return r; }
  wrong("find an item in", a, 0, at);
}
Any *ling_any_field(Any *a, Text *name, i64 make, const char *at) {
  if (a->tag == OBJECT) { Any *f = object_field(a, name); if (f) return f; }
  if (a->tag == MAP) { Any k = {TEXT, (i64)name}; Map *m = (Map *)a->v; char *p = make ? ling_map_set(m, (char *)&k) : ling_map_get(m, (char *)&k); if (p) return (Any *)p; }
  ling_flush(); fprintf(stderr, "Error while running: %s has no `%s`", a->tag == OBJECT ? (*(Desc **)a->v)->name->s : TAGS[a->tag], name->s); stop(at);
}
// The function behind `object.name(…)`. `self` is null if it is not a method but a stored function.
void *ling_any_method(Any *a, Text *name, i64 n, void **self, const char *at) {
  if (a->tag == OBJECT) {
    for (Desc *d = *(Desc **)a->v; d; d = d->parent) for (i64 i = 0; i < d->nmethods; i++) if (ling_text_eq(d->methods[i].name, name)) {
      if (d->methods[i].arity != n) { ling_flush(); fprintf(stderr, "Error while running: `%s` takes %lld arguments, but this call has %lld", name->s, (long long)d->methods[i].arity, (long long)n); stop(at); }
      *self = (void *)a->v;
      return d->methods[i].fn;
    }
  }
  Any *f = ling_any_field(a, name, 0, at);
  Closure *c = ling_any_fn(f, n, at);
  *self = c;
  return c->fn;
}
void ling_any_push(Any *a, Any *x, const char *at) { if (a->tag != LIST) wrong("add an item to", a, 0, at); Any v = *x; *(Any *)ling_list_push((List *)a->v, 16) = v; }
i64 ling_any_contains(Any *a, Any *x, const char *at) {
  if (a->tag == LIST) { List *l = (List *)a->v; for (i64 i = 0; i < l->len; i++) if (ling_any_eq((Any *)l->data + i, x)) return 1; return 0; }
  if (a->tag == MAP) return ling_map_get((Map *)a->v, (char *)x) != 0;
  if (a->tag == TEXT && x->tag == TEXT) return ling_text_contains((Text *)a->v, (Text *)x->v);
  wrong("search in", a, 0, at);
}
void ling_any_delete(Any *a, Any *k, const char *at) { if (a->tag != MAP) wrong("delete from", a, 0, at); ling_map_delete((Map *)a->v, (char *)k); }
// One step of a loop: 1 while there is another item.
i64 ling_any_next(Any *a, i64 *pos, Any *o, const char *at) {
  if (a->tag == LIST) { List *l = (List *)a->v; if (*pos >= l->len) return 0; *o = ((Any *)l->data)[(*pos)++]; return 1; }
  if (a->tag == MAP) { char *k = ling_map_next((Map *)a->v, pos); if (!k) return 0; *o = *(Any *)k; return 1; }
  if (a->tag == TEXT) { Text *t = (Text *)a->v; if (*pos >= t->len) return 0; Text *c = ling_text_next(t, pos); o->tag = TEXT; o->v = (i64)c; return 1; }
  wrong("loop over", a, 0, at);
}
void ling_any_slice(Any *a, i64 x, i64 y, Any *o, const char *at) { i64 r; if (a->tag == LIST) r = (i64)ling_list_slice((List *)a->v, x, y, 16); else if (a->tag == TEXT) r = (i64)ling_text_slice((Text *)a->v, x, y); else wrong("take a part of", a, 0, at); o->tag = a->tag; o->v = r; }

// ---------- exceptions ----------
// A thrown value waits here until a handler takes it. Compiled code looks at the flag after calls.

i64 ling_exc_flag;
Any ling_exc_value;
void ling_throw(Any *a) { ling_exc_value = *a; ling_exc_flag = 1; }
void ling_exc_check(const char *at) {
  if (!ling_exc_flag) return;
  Sb *s = ling_sb_new();
  ling_any_show(s, &ling_exc_value, 0);
  Text *t = ling_sb_done(s);
  ling_flush();
  fprintf(stderr, "Error while running: nothing handled this error: %s", t->s);
  stop(at);
}
