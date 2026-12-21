<!-- SPDX-License-Identifier: Apache-2.0 -->
# sbase ports (M19 T7)

Three small C programs from [sbase](https://git.suckless.org/sbase) (MIT,
see `LICENSE`), fetched at commit `c546c3a5724c81cee9a11d816a38ccdf17472129`
(2026-05-22):

| Program | Source | Role in the `ports` QEMU test |
|---|---|---|
| `cat` | `cat.c` | copies stdin to stdout (`cat -u`) |
| `head` | `head.c` | prints the first lines (`head -n 2`) |
| `uniq` | `uniq.c` | drops adjacent duplicate lines (`uniq`) |

The program sources, `arg.h`, `text.h`, `libutil/*.c` and `LICENSE` are
copies of the upstream files with one small source change:

- `uniq.c` initialises `loff` (`size_t loff = 0;`) to silence
  `-Wmaybe-uninitialized` with `-Werror`.

Other ZELQA-side adjustments:

- `util.h` is trimmed to the declarations used by these programs; the
  upstream regex, compat, libutf and unrelated libutil parts are not built.
- The missing POSIX helpers were added to `userland/libc` instead of
  changing the ports further: `getline`, `isblank` and `SIZE_MAX`.

The programs are built by the kernel build with `sdk/zelqa-cc` (same driver
as the SDK app template), placed in the initrd as `ports/{cat,head,uniq}.elf`
and driven by `userland/portstest/main.rs` through `SYS_SPAWN_CMD` pipes.
