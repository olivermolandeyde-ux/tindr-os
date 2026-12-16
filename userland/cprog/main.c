/* SPDX-License-Identifier: Apache-2.0 */
/* M6 C program: uses ZELQA's own libc and allocator, then exits with status 0. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void say(const char *s) {
    write(1, s, strlen(s));
}

static int check_allocator(void) {
    unsigned char *a = malloc(48);
    unsigned char *b = calloc(16, 8);
    if (a == 0 || b == 0) {
        return 0;
    }
    memset(a, 0xA5, 48);
    for (int i = 0; i < 16 * 8; i++) {
        if (b[i] != 0) {
            free(a);
            free(b);
            return 0;
        }
    }
    memcpy(b, a, 48);
    if (memcmp(b, a, 48) != 0) {
        free(a);
        free(b);
        return 0;
    }
    free(a);
    unsigned char *c = realloc(b, 128);
    if (c == 0) {
        return 0;
    }
    for (int i = 0; i < 48; i++) {
        if (c[i] != 0xA5) {
            free(c);
            return 0;
        }
    }
    memset(c + 48, 0x5A, 80);
    free(c);
    /* A larger allocation forces the heap to grow through SYS_HEAP_GROW. */
    unsigned char *big = malloc(200000);
    if (big == 0) {
        return 0;
    }
    big[0] = 1;
    big[199999] = 2;
    free(big);
    return 1;
}

int main(void) {
    if (!check_allocator()) {
        say("c-bad");
        return 1;
    }
    if (strcmp("alpha", "alpha") != 0 || strcmp("alpha", "beta") >= 0) {
        say("c-bad");
        return 1;
    }
    say("c-ok");
    return 0;
}
