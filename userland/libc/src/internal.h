/* SPDX-License-Identifier: Apache-2.0 */
/* Internal definitions shared by the C library sources. */
#ifndef ZELQA_LIBC_INTERNAL_H
#define ZELQA_LIBC_INTERNAL_H

#include <zelqa.h>

/* Pipe IDs inherited from SYS_SPAWN_CMD (0 means the console/TTY). */
extern int zelqa_stdin_pipe;
extern int zelqa_stdout_pipe;

/* Maps a ZELQA error return (~N) to a POSIX errno value. */
int zelqa_errno_from(unsigned long rc);

#endif
