<!-- SPDX-License-Identifier: Apache-2.0 -->
# ZELQA SDK

The SDK builds C and Rust programs that run as ZELQA Tasks. Programs use
ZELQA's own C library and Rust runtime; there is no host libc and no dynamic
linker. Every program is a static position-independent ELF loaded from the
initrd or an installed app package.

## Quick start

From the repository root (after `source`ing the toolchain environment):

```sh
sdk/zelqa-cc --arch x86_64 -o build/hello-x86.elf templates/app/main.c
sdk/zelqa-cc --arch aarch64 -o build/hello-arm.elf templates/app/main.c
sdk/zelqa-rs --arch x86_64 -o build/hello-rs-x86.elf templates/app/main.rs
sdk/zelqa-rs --arch aarch64 -o build/hello-rs-arm.elf templates/app/main.rs
```

`--arch` accepts `x86_64` (default) or `aarch64` (also `arm64`).
`ZELQA_HOST_CC`, `ZELQA_CROSS_CC` and `RUSTC` override the compilers.
The drivers cache the allocator shim and runtime rlib under
`build/sdk/<arch>/`; `build/` is ignored by git.

`templates/app/` contains both sources, a Hearth manifest and a short README.

## C programs

`zelqa-cc` links the program with ZELQA's C library:

- `crt.c` receives arg0..arg2 from the kernel (stdin pipe ID, stdout pipe ID,
  extra), reads the NUL-separated command line with `SYS_CMDLINE`, and calls
  `main(argc, argv)`.
- `userland/libc` provides headers under `userland/libc/include`: `stdio.h`,
  `stdlib.h`, `string.h`, `unistd.h`, `fcntl.h`, `errno.h`, `ctype.h`,
  `dirent.h`, `time.h`, `sys/stat.h`, `sys/types.h`, `assert.h`, `limits.h`,
  `stdint.h`, `stdarg.h`, `stdbool.h`, `inttypes.h` and `zelqa.h`.
- The libc keeps a small POSIX descriptor table for descriptors 3..31. It
  hides kernel file handles and maps pipes to `SYS_PIPE_*`. Descriptors 0, 1
  and 2 use the inherited spawn pipes when present, otherwise the console and
  the non-blocking TTY read syscall.
- `malloc`/`free`/`realloc`/`calloc` use `zelqa-alloc` through
  `userland/libc/src/alloc_shim.rs`, growing the Task heap with
  `SYS_HEAP_GROW`.

Supported C library areas:

- stdio: `fopen`/`fclose`/`fread`/`fwrite`/`fgetc`/`fgets`/`getline`/
  `fputc`/`fputs`/`puts`/`fflush`/`fseek`/`ftell`/`rewind`/`feof`/`ferror`/
  `fileno` and the `printf` family with integer, pointer, character and string
  conversions. Floating-point conversions are not implemented.
- Files and directories: `open`/`close`/`read`/`write`/`lseek`/`stat`/
  `fstat`/`mkdir`/`rmdir`/`unlink`/`rename`/`access`/`opendir`/`readdir`/
  `closedir`.
- Processes and descriptors: `pipe`, `dup` is not implemented, `fork`/`exec`
  are not implemented; a Task spawns another ELF with `SYS_SPAWN_CMD`.
- Text and numbers: `strtol` family, `qsort`, `bsearch`, `strtok`, `strdup`,
  `strerror`, `ctype` helpers (including `isblank`), `SIZE_MAX` in
  `stdint.h`, `rand`/`srand`.
- Time: `clock_gettime` (`CLOCK_MONOTONIC` and `CLOCK_REALTIME` both use the
  kernel nanosecond clock), `time`, `nanosleep`, `sleep`, `usleep`.

Limitations: there is no `scanf`, no `printf` float support, no relative
`chdir` (the working directory is `/`), and `fork`/`exec`/`waitpid` are
absent. Programs that only need files, pipes, arguments and stdio work
unchanged, as the three `ports/` programs show.

## Rust programs

`zelqa-rs` compiles a `#![no_std]` binary with `userland/rt` and
`zelqa-alloc`. The entry point is:

```rust
#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    zelqa_rt::say("hello\n");
    0
}
```

`zelqa_rt` wraps syscalls (`syscall`, `write`, `read`, `spin`), allocates with
the global allocator, and provides `cmdline`, pipe and gate helpers. A
`panic` writes a message and exits with status 101.

## Syscall ABI

The assembler wrappers live in `userland/libc/src/x86_64/syscall.S` and
`aarch64/syscall.S`. On x86-64 the number goes in `rax`, arguments in
`rdi`, `rsi`, `rdx`, `r10`, and the result returns in `rax`. On AArch64 the
number goes in `x8`, arguments in `x0`..`x3`, and the result returns in `x0`.
`zelqa_syscall(n, a, b, c, d)` exposes this from C; `zelqa_rt::syscall` from
Rust. Error results are small negative numbers (`~1` faults, `~2` denied,
`~3` bad handle, `~4` out of memory, `~6` not found, `~7` exists, `~8` too
big, `~10` again, `~11` broken pipe).

| Group | Numbers | Notes |
|---|---|---|
| Core | `0` write, `1` yield, `2` exit, `12` close, `14` wait, `15` wake | `write` is console output, at most 256 bytes per call |
| Gates and IPC | `3` gate create, `4` send, `5` recv, `6` call, `7` reply | messages carry bytes and at most one handle |
| Memory | `8` mem create, `9` mem map, `16` heap grow | shared memory is page-granular |
| Registry | `10` register, `11` lookup | names map to handles |
| Initrd and spawn | `17` list, `18` read, `19` spawn, `41` spawn_cmd, `42` cmdline | `spawn_cmd` passes stdin/stdout pipe IDs in arg0/arg1 |
| Files | `26` open, `27` read, `28` write, `29` close, `30` stat, `31` list, `32` mkdir, `33` remove, `34` rename, `35` readpath, `36` writepath, `65` seek | open flags: 0 read, 1 truncate/write, 2 append, 3 read/write existing, 4 read/write create |
| Pipes | `37` create, `38` read, `39` write, `40` close | readers block until data or EOF |
| TTY | `43` tty read | non-blocking console input |
| Network | `44`..`54` | NIC, DNS/TCP helpers and sockets |
| Apps and files | `55`..`61`, `63`, `64` | signed package launch, picked-file grants, system image, uninstall |
| Random and time | `62` random, `66` time | `SYS_TIME` is monotonic nanoseconds |
| Devices | `20`..`25` | PCI/device list, open, MMIO, IRQ, DMA and config |

The kernel half lives in `kernel/src/ipc.rs` and `kernel/src/unix.rs`.
Sandboxed apps pass through the same table with additional restrictions in
`kernel/src/ipc.rs`.

## Manifests

A Hearth service manifest is a small key/value file:

```text
name = hello-app
program = hello-app.elf
kind = service
restart = always
```

`kind` is `service` (default) or `driver`; drivers add `match = <vendor>:<device>`
for PCI matching. Services and drivers are placed in the initrd (built by
`kernel/build.rs`) or installed as signed ZELQA packages through
`zelqa-package` (`docs/sdk.md` does not cover package signing keys; see
`docs/reports/m14.md`). A manifest can also request file permissions that the
kernel applies as a path sandbox.

## Testing a program

Fastest cycles use the existing QEMU harness:

1. Add the ELF to the initrd in `kernel/build.rs` (copy the pattern for
   `programs/sdkapp.elf`) and add a `test=<name>` branch in
   `kernel/src/main.rs` plus a `QemuTest` entry in `xtask/src/main.rs`.
2. Run `cargo xtask test x86 <name>` and `cargo xtask test arm <name>`.
3. Run `cargo xtask check` before committing.

During development, log lines from `write(1, ...)` (C) or `zelqa_rt::say`
(Rust) appear on the serial console and in the xtask log. The kernel test
harness treats `ZELQA-TEST: PASS <name>` as success.

## Layout

- `sdk/zelqa-cc`, `sdk/zelqa-rs`: host build drivers.
- `userland/libc/`: headers and C library sources.
- `userland/rt/`: Rust runtime for user programs.
- `templates/app/`: minimal app template.
- `ports/`: open-source C programs built with the SDK.
- `crates/zelqa-wasm/`: WebAssembly engine and WASI preview1 host used for
  sandboxed portable programs.
