/* SPDX-License-Identifier: Apache-2.0 */
#ifndef TINDR_UNISTD_H
#define TINDR_UNISTD_H

#include <stddef.h>

long write(int fd, const void *buf, size_t len);
void _exit(int status) __attribute__((noreturn));
void exit(int status) __attribute__((noreturn));

#endif
