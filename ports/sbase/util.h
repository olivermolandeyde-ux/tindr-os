/* SPDX-License-Identifier: MIT */
/* Trimmed from sbase util.h (commit c546c3a5) for the ZELQA ports. Only the
 * declarations used by cat, head and rev are kept; regex, compat and the
 * other libutil helpers are not part of this port. */
#include <sys/types.h>

#include <limits.h>
#include <stddef.h>
#include <stdio.h>
#include <stdarg.h>

#include "arg.h"

#define UTF8_POINT(c) (((c) & 0xc0) != 0x80)

#undef MIN
#define MIN(x,y)  ((x) < (y) ? (x) : (y))

extern char *argv0;

void *ecalloc(size_t, size_t);
void *emalloc(size_t);
void *erealloc(void *, size_t);
char *estrdup(const char *);
char *estrndup(const char *, size_t);
void *encalloc(int, size_t, size_t);
void *enmalloc(int, size_t);
void *enrealloc(int, void *, size_t);
char *enstrdup(int, const char *);
char *enstrndup(int, const char *, size_t);

int  fshut(FILE *, const char *);
void enfshut(int, FILE *, const char *);
void efshut(FILE *, const char *);

void enprintf(int, const char *, ...);
void eprintf(const char *, ...);
void weprintf(const char *, ...);
void xvprintf(const char *, va_list);

/* io */
ssize_t writeall(int, const void *, size_t);
int concat(int, const char *, int, const char *);

#undef strtonum
#define strtonum xstrtonum
long long strtonum(const char *, long long, long long, const char **);
long long enstrtonum(int, const char *, long long, long long);
long long estrtonum(const char *, long long, long long);
