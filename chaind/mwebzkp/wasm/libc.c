/* Kleinstes libc fuer secp256k1-zkp in WebAssembly: Speicher waechst nur (Bump), free gibt einen ganzen Block zurueck,
   wenn er der letzte war; reset() setzt alles zurueck (nach jedem Aufruf von JavaScript aus). */
#include <stddef.h>
#include <stdint.h>
extern unsigned char __heap_base;
static uintptr_t top = 0, mark = 0;
__attribute__((import_module("env"), import_name("fail"))) _Noreturn void js_fail(int code);
static void grow(uintptr_t need) {
  uintptr_t have = __builtin_wasm_memory_size(0) * 65536u;
  if (need > have && __builtin_wasm_memory_grow(0, (need - have + 65535u) / 65536u) == (size_t)-1) js_fail(1);
}
void *malloc(size_t n) {
  if (!top) top = ((uintptr_t)&__heap_base + 15) & ~(uintptr_t)15;
  uintptr_t p = (top + 15) & ~(uintptr_t)15;
  grow(p + n + 16);
  top = p + n;
  return (void *)p;
}
void free(void *p) { (void)p; }
void *calloc(size_t a, size_t b) { unsigned char *p = malloc(a * b); for (size_t i = 0; i < a * b; i++) p[i] = 0; return p; }
void *memcpy(void *d, const void *s, size_t n) { unsigned char *x = d; const unsigned char *y = s; while (n--) *x++ = *y++; return d; }
void *memmove(void *d, const void *s, size_t n) { unsigned char *x = d; const unsigned char *y = s; if (x < y) while (n--) *x++ = *y++; else { x += n; y += n; while (n--) *--x = *--y; } return d; }
void *memset(void *d, int c, size_t n) { unsigned char *x = d; while (n--) *x++ = (unsigned char)c; return d; }
int memcmp(const void *a, const void *b, size_t n) { const unsigned char *x = a, *y = b; for (; n; n--, x++, y++) if (*x != *y) return *x - *y; return 0; }
size_t strlen(const char *s) { size_t n = 0; while (s[n]) n++; return n; }
_Noreturn void abort(void) { js_fail(2); }
/* Speicherstand merken / zuruecksetzen: was JavaScript pro Aufruf anlegt, wird danach wieder frei */
uintptr_t mw_mark(void) { if (!top) malloc(0); mark = top; return mark; }
void mw_reset(void) { if (mark) top = mark; }
/* nur in Fehlerpfaden von secp256k1 (ohne Ausgabe hier) */
typedef struct FILE FILE;
int fprintf(FILE *f, const char *fmt, ...) { (void)f; (void)fmt; return 0; }
int fflush(FILE *f) { (void)f; return 0; }
