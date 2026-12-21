/* SPDX-License-Identifier: Apache-2.0 */
/* Stdio streams and the printf family. */
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct zelqa_file {
    int fd;
    int eof;
    int err;
    int ungot;
};

static struct zelqa_file std_files[3] = {
    {0, 0, 0, -1},
    {1, 0, 0, -1},
    {2, 0, 0, -1},
};

FILE *stdin = &std_files[0];
FILE *stdout = &std_files[1];
FILE *stderr = &std_files[2];

FILE *fopen(const char *path, const char *mode) {
    int flags;
    if (!mode || !*mode) {
        errno = EINVAL;
        return 0;
    }
    switch (mode[0]) {
    case 'r':
        flags = (mode[1] == '+') ? O_RDWR : O_RDONLY;
        break;
    case 'w':
        flags = (mode[1] == '+') ? (O_RDWR | O_CREAT | O_TRUNC)
                                 : (O_WRONLY | O_CREAT | O_TRUNC);
        break;
    case 'a':
        flags = (mode[1] == '+') ? (O_RDWR | O_CREAT | O_APPEND)
                                 : (O_WRONLY | O_CREAT | O_APPEND);
        break;
    default:
        errno = EINVAL;
        return 0;
    }
    int fd = open(path, flags, 0644);
    if (fd < 0) {
        return 0;
    }
    FILE *f = malloc(sizeof(*f));
    if (!f) {
        close(fd);
        return 0;
    }
    f->fd = fd;
    f->eof = 0;
    f->err = 0;
    f->ungot = -1;
    return f;
}

FILE *freopen(const char *path, const char *mode, FILE *stream) {
    if (stream) {
        fclose(stream);
    }
    return fopen(path, mode);
}

int fclose(FILE *stream) {
    if (!stream) {
        errno = EBADF;
        return -1;
    }
    int rc = close(stream->fd);
    if (stream != stdin && stream != stdout && stream != stderr) {
        free(stream);
    }
    return rc;
}

size_t fread(void *ptr, size_t size, size_t count, FILE *stream) {
    if (!stream || size == 0 || count == 0) {
        return 0;
    }
    unsigned char *out = ptr;
    size_t total = size * count;
    size_t got = 0;
    while (got < total) {
        ssize_t n = read(stream->fd, out + got, total - got);
        if (n < 0) {
            stream->err = 1;
            break;
        }
        if (n == 0) {
            stream->eof = 1;
            break;
        }
        got += (size_t)n;
    }
    return got / size;
}

size_t fwrite(const void *ptr, size_t size, size_t count, FILE *stream) {
    if (!stream || size == 0 || count == 0) {
        return 0;
    }
    const unsigned char *in = ptr;
    size_t total = size * count;
    size_t done = 0;
    while (done < total) {
        ssize_t n = write(stream->fd, in + done, total - done);
        if (n <= 0) {
            stream->err = 1;
            break;
        }
        done += (size_t)n;
    }
    return done / size;
}

int fgetc(FILE *stream) {
    if (!stream) {
        return EOF;
    }
    if (stream->ungot >= 0) {
        int c = stream->ungot;
        stream->ungot = -1;
        return c;
    }
    unsigned char c;
    ssize_t n = read(stream->fd, &c, 1);
    if (n <= 0) {
        if (n < 0) {
            stream->err = 1;
        } else {
            stream->eof = 1;
        }
        return EOF;
    }
    return c;
}

int getc(FILE *stream) {
    return fgetc(stream);
}

int getchar(void) {
    return fgetc(stdin);
}

int ungetc(int c, FILE *stream) {
    if (c == EOF || !stream) {
        return EOF;
    }
    stream->ungot = c;
    stream->eof = 0;
    return c;
}

char *fgets(char *buf, int size, FILE *stream) {
    if (!buf || size <= 0 || !stream) {
        return 0;
    }
    int i = 0;
    while (i < size - 1) {
        int c = fgetc(stream);
        if (c == EOF) {
            break;
        }
        buf[i++] = (char)c;
        if (c == '\n') {
            break;
        }
    }
    if (i == 0) {
        return 0;
    }
    buf[i] = 0;
    return buf;
}

ssize_t getline(char **lineptr, size_t *n, FILE *stream) {
    if (!lineptr || !n || !stream) {
        errno = EINVAL;
        return -1;
    }
    if (!*lineptr || *n == 0) {
        *n = 128;
        *lineptr = malloc(*n);
        if (!*lineptr) {
            *n = 0;
            errno = ENOMEM;
            return -1;
        }
    }
    size_t len = 0;
    for (;;) {
        int c = fgetc(stream);
        if (c == EOF) {
            if (ferror(stream)) {
                return -1;
            }
            if (len == 0) {
                return -1;
            }
            break;
        }
        if (len + 2 > *n) {
            size_t cap = *n * 2;
            if (cap < len + 2) {
                cap = len + 2;
            }
            char *grown = realloc(*lineptr, cap);
            if (!grown) {
                errno = ENOMEM;
                return -1;
            }
            *lineptr = grown;
            *n = cap;
        }
        (*lineptr)[len++] = (char)c;
        if (c == '\n') {
            break;
        }
    }
    (*lineptr)[len] = 0;
    return (ssize_t)len;
}

int fputc(int c, FILE *stream) {
    unsigned char ch = (unsigned char)c;
    if (fwrite(&ch, 1, 1, stream) != 1) {
        return EOF;
    }
    return ch;
}

int putc(int c, FILE *stream) {
    return fputc(c, stream);
}

int putchar(int c) {
    return fputc(c, stdout);
}

int fputs(const char *s, FILE *stream) {
    size_t n = strlen(s);
    if (fwrite(s, 1, n, stream) != n) {
        return EOF;
    }
    return 0;
}

int puts(const char *s) {
    if (fputs(s, stdout) == EOF) {
        return EOF;
    }
    return fputc('\n', stdout) == EOF ? EOF : 0;
}

int fflush(FILE *stream) {
    (void)stream;
    return 0;
}

int feof(FILE *stream) {
    return stream ? stream->eof : 0;
}

int ferror(FILE *stream) {
    return stream ? stream->err : 0;
}

void clearerr(FILE *stream) {
    if (stream) {
        stream->eof = 0;
        stream->err = 0;
    }
}

int fileno(FILE *stream) {
    return stream ? stream->fd : -1;
}

int fseek(FILE *stream, long offset, int whence) {
    if (!stream) {
        errno = EBADF;
        return -1;
    }
    if (lseek(stream->fd, offset, whence) < 0) {
        return -1;
    }
    stream->eof = 0;
    stream->ungot = -1;
    return 0;
}

long ftell(FILE *stream) {
    if (!stream) {
        errno = EBADF;
        return -1;
    }
    return (long)lseek(stream->fd, 0, SEEK_CUR);
}

void rewind(FILE *stream) {
    if (stream) {
        (void)fseek(stream, 0, SEEK_SET);
        clearerr(stream);
    }
}

int remove(const char *path) {
    return unlink(path);
}

void perror(const char *s) {
    if (s && *s) {
        fprintf(stderr, "%s: %s\n", s, strerror(errno));
    } else {
        fprintf(stderr, "%s\n", strerror(errno));
    }
}

struct sink {
    char *buf;
    size_t cap;
    size_t len;
    int fd;
    char chunk[200];
    int n;
};

static void sink_flush(struct sink *s) {
    int off = 0;
    while (off < s->n) {
        ssize_t rc = write(s->fd, s->chunk + off, (size_t)(s->n - off));
        if (rc <= 0) {
            break;
        }
        off += (int)rc;
    }
    s->n = 0;
}

static void sink_put(struct sink *s, char c) {
    if (s->buf) {
        if (s->len + 1 < s->cap) {
            s->buf[s->len] = c;
        }
        s->len++;
        return;
    }
    s->chunk[s->n++] = c;
    s->len++;
    if (s->n == (int)sizeof(s->chunk)) {
        sink_flush(s);
    }
}

static void sink_str(struct sink *s, const char *text, size_t n) {
    for (size_t i = 0; i < n; i++) {
        sink_put(s, text[i]);
    }
}

static void sink_repeat(struct sink *s, char c, int count) {
    for (int i = 0; i < count; i++) {
        sink_put(s, c);
    }
}

static int format_core(struct sink *out, const char *fmt, va_list ap) {
    const char *p = fmt;
    while (*p != 0) {
        if (*p != '%') {
            sink_put(out, *p++);
            continue;
        }
        p++;
        int left = 0;
        int zero = 0;
        int plus = 0;
        int space = 0;
        int alt = 0;
        for (;; p++) {
            if (*p == '-') {
                left = 1;
            } else if (*p == '0') {
                zero = 1;
            } else if (*p == '+') {
                plus = 1;
            } else if (*p == ' ') {
                space = 1;
            } else if (*p == '#') {
                alt = 1;
            } else {
                break;
            }
        }
        int width = 0;
        if (*p == '*') {
            width = va_arg(ap, int);
            if (width < 0) {
                left = 1;
                width = -width;
            }
            p++;
        } else {
            while (*p >= '0' && *p <= '9') {
                width = width * 10 + (*p - '0');
                p++;
            }
        }
        int prec = -1;
        if (*p == '.') {
            p++;
            prec = 0;
            if (*p == '*') {
                prec = va_arg(ap, int);
                if (prec < 0) {
                    prec = -1;
                }
                p++;
            } else {
                while (*p >= '0' && *p <= '9') {
                    prec = prec * 10 + (*p - '0');
                    p++;
                }
            }
        }
        int length = 0;
        if (*p == 'l') {
            length = 1;
            p++;
            if (*p == 'l') {
                length = 2;
                p++;
            }
        } else if (*p == 'z' || *p == 't' || *p == 'j') {
            length = 2;
            p++;
        } else if (*p == 'h') {
            length = -1;
            p++;
            if (*p == 'h') {
                length = -2;
                p++;
            }
        }
        char spec = *p;
        if (spec == 0) {
            break;
        }
        p++;
        if (spec == '%') {
            sink_put(out, '%');
            continue;
        }
        if (spec == 'c') {
            char c = (char)va_arg(ap, int);
            int pad = width > 1 ? width - 1 : 0;
            if (!left) {
                sink_repeat(out, ' ', pad);
            }
            sink_put(out, c);
            if (left) {
                sink_repeat(out, ' ', pad);
            }
            continue;
        }
        if (spec == 's') {
            const char *str = va_arg(ap, const char *);
            if (!str) {
                str = "(null)";
            }
            size_t len = strlen(str);
            if (prec >= 0 && (size_t)prec < len) {
                len = (size_t)prec;
            }
            int pad = width > (int)len ? width - (int)len : 0;
            if (!left) {
                sink_repeat(out, ' ', pad);
            }
            sink_str(out, str, len);
            if (left) {
                sink_repeat(out, ' ', pad);
            }
            continue;
        }
        if (spec == 'd' || spec == 'i' || spec == 'u' || spec == 'x' || spec == 'X' ||
            spec == 'o' || spec == 'p') {
            unsigned long long uval = 0;
            int neg = 0;
            if (spec == 'p') {
                uval = (unsigned long long)(unsigned long)va_arg(ap, void *);
                alt = 1;
                zero = 0;
            } else if (spec == 'd' || spec == 'i') {
                long long v;
                if (length >= 2) {
                    v = va_arg(ap, long long);
                } else if (length == 1) {
                    v = va_arg(ap, long);
                } else {
                    v = va_arg(ap, int);
                    if (length == -1) {
                        v = (short)v;
                    } else if (length == -2) {
                        v = (signed char)v;
                    }
                }
                if (v < 0) {
                    neg = 1;
                    uval = (unsigned long long)(-(v + 1)) + 1ULL;
                } else {
                    uval = (unsigned long long)v;
                }
            } else {
                if (length >= 2) {
                    uval = va_arg(ap, unsigned long long);
                } else if (length == 1) {
                    uval = va_arg(ap, unsigned long);
                } else {
                    uval = va_arg(ap, unsigned int);
                    if (length == -1) {
                        uval &= 0xffffU;
                    } else if (length == -2) {
                        uval &= 0xffU;
                    }
                }
            }
            unsigned base = 10;
            const char *digits = "0123456789abcdef";
            if (spec == 'x' || spec == 'X' || spec == 'p') {
                base = 16;
                if (spec == 'X') {
                    digits = "0123456789ABCDEF";
                }
            } else if (spec == 'o') {
                base = 8;
            }
            char num[32];
            int nd = 0;
            if (uval == 0) {
                if (prec != 0) {
                    num[nd++] = '0';
                }
            } else {
                while (uval != 0) {
                    num[nd++] = digits[uval % base];
                    uval /= base;
                }
            }
            while (nd < prec) {
                num[nd++] = '0';
            }
            const char *prefix = "";
            int plen = 0;
            if (spec == 'p') {
                prefix = "0x";
                plen = 2;
            } else if (alt && spec == 'x' && nd > 0 && !(nd == 1 && num[0] == '0')) {
                prefix = "0x";
                plen = 2;
            } else if (alt && spec == 'X' && nd > 0 && !(nd == 1 && num[0] == '0')) {
                prefix = "0X";
                plen = 2;
            } else if (alt && spec == 'o' && nd > 0 && num[nd - 1] != '0') {
                prefix = "0";
                plen = 1;
            }
            char sign = 0;
            if (neg) {
                sign = '-';
            } else if (plus && (spec == 'd' || spec == 'i')) {
                sign = '+';
            } else if (space && (spec == 'd' || spec == 'i')) {
                sign = ' ';
            }
            int total = nd + plen + (sign ? 1 : 0);
            char padc = (zero && !left && prec < 0) ? '0' : ' ';
            int pad = width > total ? width - total : 0;
            if (!left && padc == ' ') {
                sink_repeat(out, ' ', pad);
            }
            if (sign) {
                sink_put(out, sign);
            }
            sink_str(out, prefix, (size_t)plen);
            if (!left && padc == '0') {
                sink_repeat(out, '0', pad);
            }
            for (int i = nd - 1; i >= 0; i--) {
                sink_put(out, num[i]);
            }
            if (left) {
                sink_repeat(out, ' ', pad);
            }
            continue;
        }
        /* Unsupported conversions are emitted literally so callers see them. */
        sink_put(out, '%');
        sink_put(out, spec);
    }
    return (int)out->len;
}

int vsnprintf(char *buf, size_t cap, const char *fmt, va_list ap) {
    struct sink out;
    out.buf = buf;
    out.cap = cap;
    out.len = 0;
    out.fd = -1;
    out.n = 0;
    int rc = format_core(&out, fmt, ap);
    if (cap > 0) {
        size_t end = out.len < cap - 1 ? out.len : cap - 1;
        buf[end] = 0;
    }
    return rc;
}

int vsprintf(char *buf, const char *fmt, va_list ap) {
    return vsnprintf(buf, (size_t)INT_MAX, fmt, ap);
}

static int vwrite_fd(int fd, const char *fmt, va_list ap) {
    struct sink out;
    out.buf = 0;
    out.cap = 0;
    out.len = 0;
    out.fd = fd;
    out.n = 0;
    int rc = format_core(&out, fmt, ap);
    if (out.n > 0) {
        sink_flush(&out);
    }
    return rc;
}

int vfprintf(FILE *stream, const char *fmt, va_list ap) {
    if (!stream) {
        errno = EBADF;
        return -1;
    }
    return vwrite_fd(stream->fd, fmt, ap);
}

int vprintf(const char *fmt, va_list ap) {
    return vwrite_fd(1, fmt, ap);
}

int snprintf(char *buf, size_t cap, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int rc = vsnprintf(buf, cap, fmt, ap);
    va_end(ap);
    return rc;
}

int sprintf(char *buf, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int rc = vsprintf(buf, fmt, ap);
    va_end(ap);
    return rc;
}

int fprintf(FILE *stream, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int rc = vfprintf(stream, fmt, ap);
    va_end(ap);
    return rc;
}

int printf(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int rc = vprintf(fmt, ap);
    va_end(ap);
    return rc;
}
