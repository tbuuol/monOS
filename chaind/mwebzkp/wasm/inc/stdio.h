#pragma once
typedef struct FILE FILE;
#define stderr ((FILE *)0)
int fprintf(FILE *f, const char *fmt, ...);
int fflush(FILE *f);
