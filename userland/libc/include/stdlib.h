/* SPDX-License-Identifier: Apache-2.0 */
#ifndef ZELQA_STDLIB_H
#define ZELQA_STDLIB_H

#include <stddef.h>

void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *ptr, size_t size);
void free(void *ptr);
void exit(int status) __attribute__((noreturn));

#endif
