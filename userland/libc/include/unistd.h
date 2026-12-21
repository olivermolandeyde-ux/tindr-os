/* SPDX-License-Identifier: Apache-2.0 */
#ifndef ZELQA_UNISTD_H
#define ZELQA_UNISTD_H

#include <stddef.h>
#include <sys/types.h>

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#define F_OK 0
#define X_OK 1
#define W_OK 2
#define R_OK 4

ssize_t read(int fd, void *buf, size_t len);
ssize_t write(int fd, const void *buf, size_t len);
int close(int fd);
off_t lseek(int fd, off_t offset, int whence);
int pipe(int fds[2]);
int unlink(const char *path);
int rmdir(const char *path);
int access(const char *path, int mode);
int isatty(int fd);
char *getcwd(char *buf, size_t size);
int chdir(const char *path);
unsigned int sleep(unsigned int seconds);
int usleep(unsigned long usec);
pid_t getpid(void);
void _exit(int status) __attribute__((noreturn));
void exit(int status) __attribute__((noreturn));

#endif
