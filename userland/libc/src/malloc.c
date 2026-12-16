/* SPDX-License-Identifier: Apache-2.0 */
/* malloc/free/calloc/realloc. The heap itself is tindr-alloc (host-tested)
   behind a small Rust static library; these are the C entry points. */
#include <stdlib.h>
#include <string.h>

extern void *tindr_malloc(size_t size);
extern void tindr_free(void *ptr);
extern void *tindr_realloc(void *ptr, size_t size);

void *malloc(size_t size) {
    return tindr_malloc(size);
}

void free(void *ptr) {
    tindr_free(ptr);
}

void *realloc(void *ptr, size_t size) {
    return tindr_realloc(ptr, size);
}

void *calloc(size_t count, size_t size) {
    if (size != 0 && count > (~(size_t)0) / size) {
        return 0;
    }
    size_t total = count * size;
    void *p = tindr_malloc(total);
    if (p != 0) {
        memset(p, 0, total);
    }
    return p;
}
