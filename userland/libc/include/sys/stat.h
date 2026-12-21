/* SPDX-License-Identifier: Apache-2.0 */
#ifndef ZELQA_SYS_STAT_H
#define ZELQA_SYS_STAT_H

#include <sys/types.h>

#define S_IFMT 0170000
#define S_IFDIR 0040000
#define S_IFREG 0100000
#define S_IFCHR 0020000
#define S_ISDIR(m) (((m) & S_IFMT) == S_IFDIR)
#define S_ISREG(m) (((m) & S_IFMT) == S_IFREG)

struct stat {
    mode_t st_mode;
    unsigned long st_size;
    time_t st_mtime;
    unsigned long st_ino;
    unsigned long st_nlink;
};

int stat(const char *path, struct stat *st);
int mkdir(const char *path, mode_t mode);
int chmod(const char *path, mode_t mode);
int fstat(int fd, struct stat *st);

#endif
