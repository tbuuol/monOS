#pragma once
#include <stddef.h>
void *malloc(size_t n);
void free(void *p);
void *calloc(size_t a, size_t b);
void *realloc(void *p, size_t n);
_Noreturn void abort(void);
