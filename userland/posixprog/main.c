/* SPDX-License-Identifier: Apache-2.0 */
/* M19 T1/T2: exercises the POSIX C library inside ZELQA. */
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

static void fail(const char *stage) {
    static const char bad[] = "posix-bad";
    char buf[64];
    size_t n = strlen(stage);
    if (n > sizeof(buf) - 10) {
        n = sizeof(buf) - 10;
    }
    memcpy(buf, "fail: ", 6);
    memcpy(buf + 6, stage, n);
    buf[6 + n] = 0;
    (void)!write(1, buf, 6 + n);
    (void)!write(1, bad, sizeof(bad) - 1);
    exit(1);
}

static int cmp_int(const void *a, const void *b) {
    int x = *(const int *)a;
    int y = *(const int *)b;
    return (x > y) - (x < y);
}

static void check_args(int argc, char **argv) {
    if (argc != 2 || strcmp(argv[0], "posixprog") != 0 ||
        strcmp(argv[1], "--check") != 0) {
        fail("argv");
    }
}

static void check_format(void) {
    char buf[96];
    int n = snprintf(buf, sizeof(buf), "%d %u %x %s %c %05d %.3s %ld", -42, 42u,
                     0xbeefu, "zel", '!', 7, "abcdef", -123456789L);
    if (strcmp(buf, "-42 42 beef zel ! 00007 abc -123456789") != 0) {
        fail("snprintf");
    }
    if (n != (int)strlen(buf)) {
        fail("snprintf-len");
    }
    n = snprintf(buf, 5, "abcdefgh");
    if (n != 8 || strcmp(buf, "abcd") != 0) {
        fail("snprintf-trunc");
    }
    sprintf(buf, "%s:%04x", "ok", 0x2a);
    if (strcmp(buf, "ok:002a") != 0) {
        fail("sprintf");
    }
}

static void check_strings(void) {
    char buf[32];
    strcpy(buf, "alpha");
    strncat(buf, "-beta", 3);
    if (strcmp(buf, "alpha-be") != 0 || strlen(buf) != 8) {
        fail("strcpy");
    }
    strncpy(buf, "xy", sizeof(buf));
    if (buf[0] != 'x' || buf[1] != 'y' || buf[2] != 0) {
        fail("strncpy");
    }
    if (strncmp("abc", "abd", 2) != 0 || strncmp("abc", "abd", 3) >= 0) {
        fail("strncmp");
    }
    char *first_l = strchr("hello", 'l');
    char *last_l = strrchr("hello", 'l');
    if (!first_l || !last_l || first_l >= last_l || *first_l != 'l' ||
        *last_l != 'l' || strstr("one two three", "two") == 0 ||
        strchr("abc", 'z') != 0) {
        fail("search");
    }
    char *dup = strdup("copy");
    if (!dup || strcmp(dup, "copy") != 0) {
        fail("strdup");
    }
    free(dup);
    if (!isalpha('Q') || !isdigit('7') || !isspace('\n') || toupper('a') != 'A' ||
        tolower('Z') != 'z' || isxdigit('f') == 0 || ispunct('!') == 0) {
        fail("ctype");
    }
    char *end = 0;
    long v = strtol("-0x2a?rest", &end, 0);
    if (v != -42 || !end || strcmp(end, "?rest") != 0) {
        fail("strtol");
    }
    unsigned long u = strtoul("  +17", &end, 10);
    if (u != 17 || !end || *end != 0) {
        fail("strtoul");
    }
    if (atoi("-123") != -123 || abs(-9) != 9) {
        fail("atoi");
    }
}

static void check_sort(void) {
    int values[8] = {7, 2, 9, 1, 5, 3, 8, 4};
    const int sorted[8] = {1, 2, 3, 4, 5, 7, 8, 9};
    qsort(values, 8, sizeof(values[0]), cmp_int);
    for (int i = 0; i < 8; i++) {
        if (values[i] != sorted[i]) {
            fail("qsort");
        }
    }
    int key = 7;
    int *hit = bsearch(&key, values, 8, sizeof(values[0]), cmp_int);
    if (!hit || *hit != 7) {
        fail("bsearch");
    }
    key = 6;
    if (bsearch(&key, values, 8, sizeof(values[0]), cmp_int) != 0) {
        fail("bsearch-miss");
    }
}

static void check_files(void) {
    struct stat st;
    errno = 0;
    if (stat("/missing-posix", &st) != -1 || errno != ENOENT) {
        fail("stat-missing");
    }
    errno = 0;
    if (open("/missing-posix", O_RDONLY) != -1 || errno != ENOENT) {
        fail("open-missing");
    }
    if (mkdir("/posixdir", 0755) != 0) {
        fail("mkdir");
    }
    int fd = open("/posixdir/a.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 3) {
        fail("open-write");
    }
    const char *first = "hello w\xc3\xb8rld\n";
    if (write(fd, first, strlen(first)) != (long)strlen(first)) {
        fail("write-file");
    }
    if (close(fd) != 0) {
        fail("close-write");
    }
    if (stat("/posixdir/a.txt", &st) != 0 || !S_ISREG(st.st_mode) ||
        st.st_size != strlen(first)) {
        fail("stat-file");
    }
    fd = open("/posixdir/a.txt", O_RDONLY);
    if (fd < 3) {
        fail("open-read");
    }
    char got[64];
    memset(got, 0, sizeof(got));
    if (read(fd, got, sizeof(got)) != (long)strlen(first) ||
        strcmp(got, first) != 0) {
        fail("read-file");
    }
    if (lseek(fd, 0, SEEK_SET) != 0) {
        fail("lseek-set");
    }
    if (lseek(fd, 6, SEEK_CUR) != 6 || lseek(fd, -7, SEEK_END) != (long)strlen(first) - 7) {
        fail("lseek-cur-end");
    }
    memset(got, 0, sizeof(got));
    if (read(fd, got, 3) != 3 || memcmp(got, "w\xc3\xb8", 3) != 0) {
        fail("lseek-read");
    }
    close(fd);
    fd = open("/posixdir/a.txt", O_WRONLY | O_APPEND);
    if (fd < 3) {
        fail("open-append");
    }
    if (write(fd, "second\n", 7) != 7) {
        fail("write-append");
    }
    close(fd);
    FILE *f = fopen("/posixdir/a.txt", "r");
    if (!f) {
        fail("fopen-read");
    }
    char line[64];
    if (!fgets(line, sizeof(line), f) || strcmp(line, first) != 0) {
        fail("fgets-1");
    }
    if (!fgets(line, sizeof(line), f) || strcmp(line, "second\n") != 0) {
        fail("fgets-2");
    }
    if (fgets(line, sizeof(line), f) != 0 || !feof(f)) {
        fail("feof");
    }
    fclose(f);
    FILE *w = fopen("/posixdir/b.txt", "w");
    if (!w) {
        fail("fopen-write");
    }
    fprintf(w, "%s=%d\n", "count", 3);
    fputs("tail\n", w);
    fclose(w);
    if (rename("/posixdir/b.txt", "/posixdir/c.txt") != 0) {
        fail("rename");
    }
    DIR *dir = opendir("/posixdir");
    if (!dir) {
        fail("opendir");
    }
    int seen_a = 0;
    int seen_c = 0;
    struct dirent *ent;
    while ((ent = readdir(dir)) != 0) {
        if (strcmp(ent->d_name, "a.txt") == 0) {
            seen_a = 1;
        }
        if (strcmp(ent->d_name, "c.txt") == 0) {
            seen_c = 1;
        }
    }
    closedir(dir);
    if (!seen_a || !seen_c) {
        fail("readdir");
    }
    if (unlink("/posixdir/a.txt") != 0 || unlink("/posixdir/c.txt") != 0) {
        fail("unlink");
    }
    if (rmdir("/posixdir") != 0) {
        fail("rmdir");
    }
    if (stat("/posixdir", &st) != -1 || errno != ENOENT) {
        fail("stat-removed");
    }
}

static void check_pipe(void) {
    int p[2];
    if (pipe(p) != 0) {
        fail("pipe");
    }
    if (write(p[1], "pipe-data", 9) != 9) {
        fail("pipe-write");
    }
    if (close(p[1]) != 0) {
        fail("pipe-close-write");
    }
    char buf[16];
    memset(buf, 0, sizeof(buf));
    if (read(p[0], buf, sizeof(buf)) != 9 || strcmp(buf, "pipe-data") != 0) {
        fail("pipe-read");
    }
    if (read(p[0], buf, sizeof(buf)) != 0) {
        fail("pipe-eof");
    }
    close(p[0]);
    errno = 0;
    if (write(29, "x", 1) != -1 || errno != EBADF) {
        fail("bad-fd");
    }
}

static void check_time(void) {
    struct timespec a;
    struct timespec b;
    if (clock_gettime(CLOCK_MONOTONIC, &a) != 0) {
        fail("clock");
    }
    if (usleep(2000) != 0) {
        fail("usleep");
    }
    if (clock_gettime(CLOCK_MONOTONIC, &b) != 0) {
        fail("clock2");
    }
    long long diff = (long long)(b.tv_sec - a.tv_sec) * 1000000000LL +
                     (b.tv_nsec - a.tv_nsec);
    if (diff < 1000000LL) {
        fail("clock-delta");
    }
    char cwd[8];
    if (!getcwd(cwd, sizeof(cwd)) || strcmp(cwd, "/") != 0) {
        fail("getcwd");
    }
}

int main(int argc, char **argv) {
    check_args(argc, argv);
    check_format();
    check_strings();
    check_sort();
    check_files();
    check_pipe();
    check_time();
    /* Task exit must flush a dirty file handle even without close(). */
    int unclosed = open("/unclosed.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (unclosed < 3) {
        fail("open-unclosed");
    }
    if (write(unclosed, "unflushed\n", 10) != 10) {
        fail("write-unclosed");
    }
    static const char ok[] = "posix-ok";
    (void)!write(1, ok, sizeof(ok) - 1);
    return 0;
}
