/* SPDX-License-Identifier: Apache-2.0 */
/* Tindr syscall wrappers for the C library. */
#include <tindr.h>
#include <unistd.h>

long write(int fd, const void *buf, size_t len) {
    (void)fd;
    return tindr_syscall(SYS_WRITE, (unsigned long)buf, (unsigned long)len, 0, 0);
}

void exit(int status) {
    tindr_syscall(SYS_EXIT, (unsigned long)(long)status, 0, 0, 0);
    for (;;) {
        tindr_syscall(SYS_YIELD, 0, 0, 0, 0);
    }
}

void _exit(int status) {
    exit(status);
}
