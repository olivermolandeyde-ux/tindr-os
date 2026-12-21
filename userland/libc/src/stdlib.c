/* SPDX-License-Identifier: Apache-2.0 */
/* Conversion, sorting, searching, random numbers and assertion helpers. */
#include <ctype.h>
#include <errno.h>
#include <limits.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

long strtol(const char *s, char **end, int base) {
    return (long)strtoll(s, end, base);
}

unsigned long strtoul(const char *s, char **end, int base) {
    return (unsigned long)strtoull(s, end, base);
}

long long strtoll(const char *s, char **end, int base) {
    const char *p = s;
    while (isspace((unsigned char)*p)) {
        p++;
    }
    int neg = 0;
    if (*p == '+' || *p == '-') {
        neg = *p == '-';
        p++;
    }
    if (base == 0) {
        if (p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) {
            base = 16;
            p += 2;
        } else if (p[0] == '0') {
            base = 8;
            p++;
        } else {
            base = 10;
        }
    } else if (base == 16 && p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) {
        p += 2;
    }
    if (base < 2 || base > 36) {
        errno = EINVAL;
        if (end) {
            *end = (char *)s;
        }
        return 0;
    }
    unsigned long long acc = 0;
    int any = 0;
    int overflow = 0;
    for (;; p++) {
        int c = (unsigned char)*p;
        int digit;
        if (isdigit(c)) {
            digit = c - '0';
        } else if (c >= 'a' && c <= 'z') {
            digit = c - 'a' + 10;
        } else if (c >= 'A' && c <= 'Z') {
            digit = c - 'A' + 10;
        } else {
            break;
        }
        if (digit >= base) {
            break;
        }
        any = 1;
        if (acc > (ULLONG_MAX - (unsigned long long)digit) / (unsigned long long)base) {
            overflow = 1;
        } else {
            acc = acc * (unsigned long long)base + (unsigned long long)digit;
        }
    }
    if (end) {
        *end = (char *)(any ? p : s);
    }
    if (!any) {
        return 0;
    }
    if (neg) {
        if (overflow || acc > (unsigned long long)LLONG_MAX + 1ULL) {
            errno = ERANGE;
            return LLONG_MIN;
        }
        if (acc == (unsigned long long)LLONG_MAX + 1ULL) {
            return LLONG_MIN;
        }
        return -(long long)acc;
    }
    if (overflow || acc > (unsigned long long)LLONG_MAX) {
        errno = ERANGE;
        return LLONG_MAX;
    }
    return (long long)acc;
}

unsigned long long strtoull(const char *s, char **end, int base) {
    const char *p = s;
    while (isspace((unsigned char)*p)) {
        p++;
    }
    if (*p == '+') {
        p++;
    }
    if (base == 0) {
        if (p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) {
            base = 16;
            p += 2;
        } else if (p[0] == '0') {
            base = 8;
            p++;
        } else {
            base = 10;
        }
    } else if (base == 16 && p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) {
        p += 2;
    }
    if (base < 2 || base > 36) {
        errno = EINVAL;
        if (end) {
            *end = (char *)s;
        }
        return 0;
    }
    unsigned long long acc = 0;
    int any = 0;
    for (;; p++) {
        int c = (unsigned char)*p;
        int digit;
        if (isdigit(c)) {
            digit = c - '0';
        } else if (c >= 'a' && c <= 'z') {
            digit = c - 'a' + 10;
        } else if (c >= 'A' && c <= 'Z') {
            digit = c - 'A' + 10;
        } else {
            break;
        }
        if (digit >= base) {
            break;
        }
        any = 1;
        if (acc > (ULLONG_MAX - (unsigned long long)digit) / (unsigned long long)base) {
            errno = ERANGE;
            /* Keep consuming so end points past the number. */
            acc = ULLONG_MAX;
        } else {
            acc = acc * (unsigned long long)base + (unsigned long long)digit;
        }
    }
    if (end) {
        *end = (char *)(any ? p : s);
    }
    return any ? acc : 0;
}

int atoi(const char *s) {
    return (int)strtol(s, 0, 10);
}

long atol(const char *s) {
    return strtol(s, 0, 10);
}

long long atoll(const char *s) {
    return strtoll(s, 0, 10);
}

int abs(int v) {
    return v < 0 ? -v : v;
}

long labs(long v) {
    return v < 0 ? -v : v;
}

long long llabs(long long v) {
    return v < 0 ? -v : v;
}

static void swap_bytes(unsigned char *a, unsigned char *b, size_t size) {
    while (size--) {
        unsigned char t = *a;
        *a++ = *b;
        *b++ = t;
    }
}

/* Shell sort: in-place, bounded stack and no recursion. */
void qsort(void *base, size_t count, size_t size, int (*cmp)(const void *, const void *)) {
    if (!base || size == 0 || count < 2) {
        return;
    }
    unsigned char *bytes = base;
    for (size_t gap = count / 2; gap > 0; gap /= 2) {
        for (size_t i = gap; i < count; i++) {
            size_t j = i;
            while (j >= gap && cmp(bytes + (j - gap) * size, bytes + j * size) > 0) {
                swap_bytes(bytes + (j - gap) * size, bytes + j * size, size);
                j -= gap;
            }
        }
    }
}

void *bsearch(const void *key, const void *base, size_t count, size_t size,
              int (*cmp)(const void *, const void *)) {
    const unsigned char *bytes = base;
    size_t lo = 0;
    size_t hi = count;
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        int c = cmp(key, bytes + mid * size);
        if (c == 0) {
            return (void *)(bytes + mid * size);
        }
        if (c < 0) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    return 0;
}

char *getenv(const char *name) {
    (void)name;
    return 0;
}

int system(const char *cmd) {
    (void)cmd;
    errno = ENOSYS;
    return -1;
}

static unsigned int rand_state = 1;

int rand(void) {
    rand_state = rand_state * 1103515245U + 12345U;
    return (int)((rand_state >> 1) & 0x7fffffffU);
}

void srand(unsigned int seed) {
    rand_state = seed;
}

void abort(void) {
    static const char msg[] = "abort\n";
    (void)!write(2, msg, sizeof(msg) - 1);
    _exit(134);
}

void __zelqa_assert_fail(const char *expr, const char *file, int line) {
    static const char msg[] = "assertion failed\n";
    (void)expr;
    (void)file;
    (void)line;
    (void)!write(2, msg, sizeof(msg) - 1);
    abort();
}
