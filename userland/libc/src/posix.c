/* SPDX-License-Identifier: Apache-2.0 */
/* POSIX file descriptors, files, directories, pipes, time and errno. */
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include "internal.h"

int errno;

enum {
    FD_FREE = 0,
    FD_FILE = 1,
    FD_PIPE_READ = 2,
    FD_PIPE_WRITE = 3,
    FD_MAX = 32,
    ZELQA_KIND_FILE = 1,
    ZELQA_KIND_DIR = 2,
    ZELQA_MAX_IO = 256 * 1024,
};

struct fd_entry {
    int kind;
    unsigned long handle;
    long pipe_id;
};

static struct fd_entry fds[FD_MAX];

int zelqa_errno_from(unsigned long rc) {
    switch (rc) {
    case ERR_FAULT:
        return EFAULT;
    case ERR_DENIED:
        return EACCES;
    case ERR_BAD_HANDLE:
        return EBADF;
    case ERR_NOMEM:
        return ENOMEM;
    case ERR_BUSY:
        return EAGAIN;
    case ERR_NOT_FOUND:
        return ENOENT;
    case ERR_EXISTS:
        return EEXIST;
    case ERR_TOO_BIG:
        return ERANGE;
    case ERR_IO:
        return EIO;
    case ERR_AGAIN:
        return EAGAIN;
    case ERR_PIPE:
        return EPIPE;
    default:
        return ENOSYS;
    }
}

static long fail(unsigned long rc) {
    errno = zelqa_errno_from(rc);
    return -1;
}

static int alloc_fd(int kind, unsigned long handle, long pipe_id) {
    for (int i = 3; i < FD_MAX; i++) {
        if (fds[i].kind == FD_FREE) {
            fds[i].kind = kind;
            fds[i].handle = handle;
            fds[i].pipe_id = pipe_id;
            return i;
        }
    }
    errno = ENOMEM;
    return -1;
}

static struct fd_entry *lookup(int fd) {
    if (fd < 3 || fd >= FD_MAX || fds[fd].kind == FD_FREE) {
        errno = EBADF;
        return 0;
    }
    return &fds[fd];
}

static ssize_t read_console(int fd, void *buf, size_t len) {
    if (fd != 0) {
        errno = EBADF;
        return -1;
    }
    if (zelqa_stdin_pipe != 0) {
        for (;;) {
            long rc = zelqa_syscall(
                SYS_PIPE_READ,
                (unsigned long)zelqa_stdin_pipe,
                (unsigned long)buf,
                len,
                0
            );
            if (rc == (long)ERR_AGAIN) {
                zelqa_syscall(SYS_YIELD, 0, 0, 0, 0);
                continue;
            }
            if (rc < 0) {
                return fail((unsigned long)rc);
            }
            return (ssize_t)rc;
        }
    }
    long rc = zelqa_syscall(SYS_TTY_READ, (unsigned long)buf, len, 0, 0);
    if (rc < 0) {
        return fail((unsigned long)rc);
    }
    return (ssize_t)rc;
}

ssize_t write(int fd, const void *buf, size_t len) {
    if (len == 0) {
        return 0;
    }
    if (fd == 1) {
        if (zelqa_stdout_pipe != 0) {
            size_t off = 0;
            while (off < len) {
                size_t chunk = len - off;
                if (chunk > ZELQA_MAX_IO) {
                    chunk = ZELQA_MAX_IO;
                }
                long rc = zelqa_syscall(
                    SYS_PIPE_WRITE,
                    (unsigned long)zelqa_stdout_pipe,
                    (unsigned long)((const unsigned char *)buf + off),
                    chunk,
                    0
                );
                if (rc == (long)ERR_AGAIN || rc == 0) {
                    zelqa_syscall(SYS_YIELD, 0, 0, 0, 0);
                    continue;
                }
                if (rc < 0) {
                    return fail((unsigned long)rc);
                }
                off += (size_t)rc;
            }
            return (ssize_t)len;
        }
        size_t off = 0;
        while (off < len) {
            size_t chunk = len - off;
            if (chunk > 256) {
                chunk = 256;
            }
            long rc = zelqa_syscall(
                SYS_WRITE,
                (unsigned long)((const unsigned char *)buf + off),
                chunk,
                0,
                0
            );
            if (rc < 0) {
                return fail((unsigned long)rc);
            }
            off += (size_t)rc;
        }
        return (ssize_t)len;
    }
    if (fd == 2) {
        long rc = zelqa_syscall(SYS_WRITE, (unsigned long)buf, len, 0, 0);
        if (rc < 0) {
            return fail((unsigned long)rc);
        }
        return (ssize_t)rc;
    }
    struct fd_entry *e = lookup(fd);
    if (!e) {
        return -1;
    }
    if (e->kind == FD_FILE) {
        size_t done = 0;
        while (done < len) {
            size_t chunk = len - done;
            if (chunk > ZELQA_MAX_IO) {
                chunk = ZELQA_MAX_IO;
            }
            long rc = zelqa_syscall(
                SYS_FS_WRITE,
                e->handle,
                (unsigned long)((const unsigned char *)buf + done),
                chunk,
                0
            );
            if (rc < 0) {
                return done > 0 ? (ssize_t)done : fail((unsigned long)rc);
            }
            done += (size_t)rc;
            if (rc == 0) {
                break;
            }
        }
        return (ssize_t)done;
    }
    if (e->kind == FD_PIPE_WRITE) {
        size_t off = 0;
        while (off < len) {
            size_t chunk = len - off;
            if (chunk > ZELQA_MAX_IO) {
                chunk = ZELQA_MAX_IO;
            }
            long rc = zelqa_syscall(
                SYS_PIPE_WRITE,
                (unsigned long)e->pipe_id,
                (unsigned long)((const unsigned char *)buf + off),
                chunk,
                0
            );
            if (rc == (long)ERR_AGAIN || rc == 0) {
                zelqa_syscall(SYS_YIELD, 0, 0, 0, 0);
                continue;
            }
            if (rc < 0) {
                return off > 0 ? (ssize_t)off : fail((unsigned long)rc);
            }
            off += (size_t)rc;
        }
        return (ssize_t)len;
    }
    errno = EBADF;
    return -1;
}

ssize_t read(int fd, void *buf, size_t len) {
    if (fd <= 2) {
        return read_console(fd, buf, len);
    }
    struct fd_entry *e = lookup(fd);
    if (!e) {
        return -1;
    }
    if (e->kind == FD_FILE) {
        if (len > ZELQA_MAX_IO) {
            len = ZELQA_MAX_IO;
        }
        long rc = zelqa_syscall(SYS_FS_READ, e->handle, (unsigned long)buf, len, 0);
        if (rc < 0) {
            return fail((unsigned long)rc);
        }
        return (ssize_t)rc;
    }
    if (e->kind == FD_PIPE_READ) {
        if (len > ZELQA_MAX_IO) {
            len = ZELQA_MAX_IO;
        }
        for (;;) {
            long rc = zelqa_syscall(
                SYS_PIPE_READ,
                (unsigned long)e->pipe_id,
                (unsigned long)buf,
                len,
                0
            );
            if (rc == (long)ERR_AGAIN) {
                zelqa_syscall(SYS_YIELD, 0, 0, 0, 0);
                continue;
            }
            if (rc < 0) {
                return fail((unsigned long)rc);
            }
            return (ssize_t)rc;
        }
    }
    errno = EBADF;
    return -1;
}

int close(int fd) {
    if (fd >= 0 && fd <= 2) {
        return 0;
    }
    struct fd_entry *e = lookup(fd);
    if (!e) {
        return -1;
    }
    int kind = e->kind;
    unsigned long handle = e->handle;
    long pipe_id = e->pipe_id;
    e->kind = FD_FREE;
    if (kind == FD_FILE) {
        long rc = zelqa_syscall(SYS_FS_CLOSE, handle, 0, 0, 0);
        if (rc < 0) {
            return fail((unsigned long)rc);
        }
    } else if (kind == FD_PIPE_READ) {
        zelqa_syscall(SYS_PIPE_CLOSE, (unsigned long)pipe_id, 0, 0, 0);
    } else if (kind == FD_PIPE_WRITE) {
        zelqa_syscall(SYS_PIPE_CLOSE, (unsigned long)pipe_id, 1, 0, 0);
    }
    return 0;
}

int open(const char *path, int flags, ...) {
    int mode = flags & O_ACCMODE;
    unsigned long zflags;
    if (mode == O_RDONLY) {
        zflags = 0;
    } else if ((flags & O_TRUNC) != 0) {
        zflags = 1;
    } else if ((flags & O_APPEND) != 0) {
        zflags = 2;
    } else if ((flags & O_CREAT) != 0) {
        zflags = 4;
    } else {
        zflags = 3;
    }
    long rc = zelqa_syscall(
        SYS_FS_OPEN,
        (unsigned long)path,
        strlen(path),
        zflags,
        0
    );
    if (rc < 0) {
        return (int)fail((unsigned long)rc);
    }
    return alloc_fd(FD_FILE, (unsigned long)rc, 0);
}

int creat(const char *path, mode_t mode) {
    (void)mode;
    return open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
}

off_t lseek(int fd, off_t offset, int whence) {
    if (fd <= 2) {
        errno = ESPIPE;
        return -1;
    }
    struct fd_entry *e = lookup(fd);
    if (!e) {
        return -1;
    }
    if (e->kind != FD_FILE) {
        errno = ESPIPE;
        return -1;
    }
    long rc = zelqa_syscall(
        SYS_FS_SEEK,
        e->handle,
        (unsigned long)offset,
        (unsigned long)whence,
        0
    );
    if (rc < 0) {
        return (off_t)fail((unsigned long)rc);
    }
    return (off_t)rc;
}

int pipe(int out[2]) {
    if (!out) {
        errno = EFAULT;
        return -1;
    }
    long id = zelqa_syscall(SYS_PIPE_CREATE, 0, 0, 0, 0);
    if (id < 0) {
        return (int)fail((unsigned long)id);
    }
    int rd = alloc_fd(FD_PIPE_READ, 0, id);
    if (rd < 0) {
        zelqa_syscall(SYS_PIPE_CLOSE, (unsigned long)id, 0, 0, 0);
        zelqa_syscall(SYS_PIPE_CLOSE, (unsigned long)id, 1, 0, 0);
        return -1;
    }
    int wr = alloc_fd(FD_PIPE_WRITE, 0, id);
    if (wr < 0) {
        fds[rd].kind = FD_FREE;
        zelqa_syscall(SYS_PIPE_CLOSE, (unsigned long)id, 0, 0, 0);
        zelqa_syscall(SYS_PIPE_CLOSE, (unsigned long)id, 1, 0, 0);
        return -1;
    }
    out[0] = rd;
    out[1] = wr;
    return 0;
}

static unsigned long read_le64(const unsigned char *p) {
    unsigned long v = 0;
    for (int i = 7; i >= 0; i--) {
        v = (v << 8) | p[i];
    }
    return v;
}

int stat(const char *path, struct stat *st) {
    if (!st) {
        errno = EFAULT;
        return -1;
    }
    unsigned char raw[16];
    memset(raw, 0, sizeof(raw));
    long rc = zelqa_syscall(
        SYS_FS_STAT,
        (unsigned long)path,
        strlen(path),
        (unsigned long)raw,
        0
    );
    if (rc < 0) {
        return (int)fail((unsigned long)rc);
    }
    memset(st, 0, sizeof(*st));
    st->st_mode = raw[0] == ZELQA_KIND_DIR ? (S_IFDIR | 0755) : (S_IFREG | 0644);
    st->st_size = read_le64(raw + 8);
    st->st_nlink = 1;
    return 0;
}

int fstat(int fd, struct stat *st) {
    if (fd <= 2) {
        if (!st) {
            errno = EFAULT;
            return -1;
        }
        memset(st, 0, sizeof(*st));
        st->st_mode = S_IFCHR | 0600;
        return 0;
    }
    struct fd_entry *e = lookup(fd);
    if (!e) {
        return -1;
    }
    if (e->kind != FD_FILE) {
        errno = ESPIPE;
        return -1;
    }
    if (!st) {
        errno = EFAULT;
        return -1;
    }
    off_t cur = lseek(fd, 0, SEEK_CUR);
    if (cur < 0) {
        return -1;
    }
    off_t end = lseek(fd, 0, SEEK_END);
    if (end < 0) {
        return -1;
    }
    (void)lseek(fd, cur, SEEK_SET);
    memset(st, 0, sizeof(*st));
    st->st_mode = S_IFREG | 0644;
    st->st_size = (unsigned long)end;
    st->st_nlink = 1;
    return 0;
}

int mkdir(const char *path, mode_t mode) {
    (void)mode;
    long rc = zelqa_syscall(SYS_FS_MKDIR, (unsigned long)path, strlen(path), 0, 0);
    if (rc < 0) {
        return (int)fail((unsigned long)rc);
    }
    return 0;
}

int chmod(const char *path, mode_t mode) {
    (void)mode;
    struct stat st;
    return stat(path, &st);
}

int unlink(const char *path) {
    long rc = zelqa_syscall(SYS_FS_REMOVE, (unsigned long)path, strlen(path), 0, 0);
    if (rc < 0) {
        return (int)fail((unsigned long)rc);
    }
    return 0;
}

int rmdir(const char *path) {
    struct stat st;
    if (stat(path, &st) < 0) {
        return -1;
    }
    if (!S_ISDIR(st.st_mode)) {
        errno = ENOTDIR;
        return -1;
    }
    return unlink(path);
}

int rename(const char *old_path, const char *new_path) {
    long rc = zelqa_syscall(
        SYS_FS_RENAME,
        (unsigned long)old_path,
        strlen(old_path),
        (unsigned long)new_path,
        strlen(new_path)
    );
    if (rc < 0) {
        return (int)fail((unsigned long)rc);
    }
    return 0;
}

int access(const char *path, int mode) {
    (void)mode;
    struct stat st;
    return stat(path, &st);
}

int isatty(int fd) {
    return fd >= 0 && fd <= 2;
}

char *getcwd(char *buf, size_t size) {
    if (!buf || size < 2) {
        errno = ERANGE;
        return 0;
    }
    buf[0] = '/';
    buf[1] = 0;
    return buf;
}

int chdir(const char *path) {
    (void)path;
    errno = ENOSYS;
    return -1;
}

pid_t getpid(void) {
    return 1;
}

struct zelqa_dir {
    char *data;
    long len;
    long pos;
    struct dirent ent;
};

DIR *opendir(const char *path) {
    DIR *dir = malloc(sizeof(*dir) + 4096);
    if (!dir) {
        return 0;
    }
    dir->data = (char *)(dir + 1);
    dir->pos = 0;
    long rc = zelqa_syscall(
        SYS_FS_LIST,
        (unsigned long)path,
        strlen(path),
        (unsigned long)dir->data,
        4096
    );
    if (rc < 0) {
        free(dir);
        errno = zelqa_errno_from((unsigned long)rc);
        return 0;
    }
    dir->len = rc;
    return dir;
}

struct dirent *readdir(DIR *dir) {
    if (!dir) {
        errno = EBADF;
        return 0;
    }
    if (dir->pos >= dir->len) {
        return 0;
    }
    long n = 0;
    while (dir->pos < dir->len && dir->data[dir->pos] != '\n') {
        if (n < 255) {
            dir->ent.d_name[n++] = dir->data[dir->pos];
        }
        dir->pos++;
    }
    if (dir->pos < dir->len && dir->data[dir->pos] == '\n') {
        dir->pos++;
    }
    dir->ent.d_name[n] = 0;
    dir->ent.d_type = DT_REG;
    if (n > 0 && dir->ent.d_name[n - 1] == '/') {
        dir->ent.d_name[n - 1] = 0;
        dir->ent.d_type = DT_DIR;
    }
    dir->ent.d_ino = 0;
    return &dir->ent;
}

int closedir(DIR *dir) {
    if (!dir) {
        errno = EBADF;
        return -1;
    }
    free(dir);
    return 0;
}

int clock_gettime(int clock_id, struct timespec *ts) {
    (void)clock_id;
    if (!ts) {
        errno = EFAULT;
        return -1;
    }
    long rc = zelqa_syscall(SYS_TIME, 0, 0, 0, 0);
    if (rc < 0) {
        return (int)fail((unsigned long)rc);
    }
    unsigned long ns = (unsigned long)rc;
    ts->tv_sec = (time_t)(ns / 1000000000UL);
    ts->tv_nsec = (long)(ns % 1000000000UL);
    return 0;
}

time_t time(time_t *out) {
    struct timespec ts;
    if (clock_gettime(CLOCK_REALTIME, &ts) < 0) {
        return (time_t)-1;
    }
    if (out) {
        *out = ts.tv_sec;
    }
    return ts.tv_sec;
}

static unsigned long long now_ns(void) {
    long rc = zelqa_syscall(SYS_TIME, 0, 0, 0, 0);
    return rc < 0 ? 0 : (unsigned long long)(unsigned long)rc;
}

int nanosleep(const struct timespec *req, struct timespec *rem) {
    if (!req) {
        errno = EFAULT;
        return -1;
    }
    if (req->tv_sec < 0 || req->tv_nsec < 0 || req->tv_nsec >= 1000000000L) {
        errno = EINVAL;
        return -1;
    }
    unsigned long long delta =
        (unsigned long long)req->tv_sec * 1000000000ULL + (unsigned long long)req->tv_nsec;
    unsigned long long target = now_ns() + delta;
    while (now_ns() < target) {
        zelqa_syscall(SYS_YIELD, 0, 0, 0, 0);
    }
    if (rem) {
        rem->tv_sec = 0;
        rem->tv_nsec = 0;
    }
    return 0;
}

unsigned int sleep(unsigned int seconds) {
    struct timespec req;
    req.tv_sec = (time_t)seconds;
    req.tv_nsec = 0;
    (void)nanosleep(&req, 0);
    return 0;
}

int usleep(unsigned long usec) {
    struct timespec req;
    req.tv_sec = (time_t)(usec / 1000000UL);
    req.tv_nsec = (long)((usec % 1000000UL) * 1000UL);
    return nanosleep(&req, 0);
}
