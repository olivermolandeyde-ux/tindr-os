/* SPDX-License-Identifier: Apache-2.0 */
/* ZELQA exit wrappers for the C library. */
#include <zelqa.h>
#include <unistd.h>

void exit(int status) {
    zelqa_syscall(SYS_EXIT, (unsigned long)(long)status, 0, 0, 0);
    for (;;) {
        zelqa_syscall(SYS_YIELD, 0, 0, 0, 0);
    }
}

void _exit(int status) {
    exit(status);
}

void _Exit(int status) {
    exit(status);
}
