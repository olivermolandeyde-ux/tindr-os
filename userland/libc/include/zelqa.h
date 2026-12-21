/* SPDX-License-Identifier: Apache-2.0 */
/* ZELQA's C library. The headers are freestanding: no host libc is included. */
#ifndef ZELQA_H
#define ZELQA_H

#include <stddef.h>
#include <stdint.h>

#define SYS_WRITE 0UL
#define SYS_YIELD 1UL
#define SYS_EXIT 2UL
#define SYS_GATE_CREATE 3UL
#define SYS_SEND 4UL
#define SYS_RECV 5UL
#define SYS_CALL 6UL
#define SYS_REPLY 7UL
#define SYS_MEM_CREATE 8UL
#define SYS_MEM_MAP 9UL
#define SYS_REG_REGISTER 10UL
#define SYS_REG_LOOKUP 11UL
#define SYS_CLOSE 12UL
#define SYS_WAIT 14UL
#define SYS_WAKE 15UL
#define SYS_HEAP_GROW 16UL
#define SYS_INITRD_LIST 17UL
#define SYS_INITRD_READ 18UL
#define SYS_SPAWN 19UL
#define SYS_DEV_LIST 20UL
#define SYS_DEV_OPEN 21UL
#define SYS_DEV_MMIO 22UL
#define SYS_DEV_IRQ 23UL
#define SYS_DMA_ALLOC 24UL
#define SYS_FS_OPEN 26UL
#define SYS_FS_READ 27UL
#define SYS_FS_WRITE 28UL
#define SYS_FS_CLOSE 29UL
#define SYS_FS_STAT 30UL
#define SYS_FS_LIST 31UL
#define SYS_FS_MKDIR 32UL
#define SYS_FS_REMOVE 33UL
#define SYS_FS_RENAME 34UL
#define SYS_FS_READPATH 35UL
#define SYS_FS_WRITEPATH 36UL
#define SYS_PIPE_CREATE 37UL
#define SYS_PIPE_READ 38UL
#define SYS_PIPE_WRITE 39UL
#define SYS_PIPE_CLOSE 40UL
#define SYS_SPAWN_CMD 41UL
#define SYS_CMDLINE 42UL
#define SYS_TTY_READ 43UL
#define SYS_RANDOM 62UL
#define SYS_FS_SEEK 65UL
#define SYS_TIME 66UL

#define ERR_UNKNOWN (~0UL)
#define ERR_FAULT (~1UL)
#define ERR_DENIED (~2UL)
#define ERR_BAD_HANDLE (~3UL)
#define ERR_NOMEM (~4UL)
#define ERR_BUSY (~5UL)
#define ERR_NOT_FOUND (~6UL)
#define ERR_EXISTS (~7UL)
#define ERR_TOO_BIG (~8UL)
#define ERR_IO (~9UL)
#define ERR_AGAIN (~10UL)
#define ERR_PIPE (~11UL)

long zelqa_syscall(unsigned long n, unsigned long a, unsigned long b,
                   unsigned long c, unsigned long d);

#endif
