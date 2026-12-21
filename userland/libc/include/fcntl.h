/* SPDX-License-Identifier: Apache-2.0 */
#ifndef ZELQA_FCNTL_H
#define ZELQA_FCNTL_H

#include <sys/types.h>

#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2
#define O_ACCMODE 3
#define O_CREAT 0100
#define O_EXCL 0200
#define O_TRUNC 01000
#define O_APPEND 02000

int open(const char *path, int flags, ...);
int creat(const char *path, mode_t mode);

#endif
