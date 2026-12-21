/* SPDX-License-Identifier: Apache-2.0 */
#ifndef ZELQA_INTTYPES_H
#define ZELQA_INTTYPES_H

#include <stdint.h>

typedef long long intmax_t;
typedef unsigned long long uintmax_t;

#define PRId8 "d"
#define PRId16 "d"
#define PRId32 "d"
#define PRId64 "ld"
#define PRIu8 "u"
#define PRIu16 "u"
#define PRIu32 "u"
#define PRIu64 "lu"
#define PRIx32 "x"
#define PRIx64 "lx"
#define PRIX64 "lX"
#define SCNu64 "lu"

#endif
