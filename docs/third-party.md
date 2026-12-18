<!-- SPDX-License-Identifier: Apache-2.0 -->
# Third-party components

AGENTS.md part 8: third-party code is only allowed as host build tools, audited cryptography,
open-licensed fonts, official test suites and ports under `ports/`. Nothing third-party is
linked into ZELQA itself as of M0. The Rust workspace has **no external crates** (`Cargo.lock`
lists only ZELQA's own packages).

## Host build and test tools (not shipped)
| Component | License | Use |
|---|---|---|
| Rust toolchain 1.99.1 (rustc, cargo, rustfmt, clippy, `core` for UEFI targets) | MIT / Apache-2.0 | compiler; `core`/`compiler_builtins` are linked into UEFI binaries as the language runtime |
| rustup | MIT / Apache-2.0 | toolchain installer |
| just | CC0-1.0 | command runner |
| QEMU 10.0 | GPL-2.0 (and others) | emulator, run as a separate process |
| edk2 OVMF / AAVMF firmware (Debian 2025.02) | BSD-2-Clause-Patent | UEFI firmware inside QEMU only |
| mtools 4.0 | GPL-3.0 | building FAT32 ESP image files |
| gcc 13.3.0 / gcc-13-aarch64-linux-gnu 13.3.0 | GPL-3.0 with GCC runtime exception | compiling the M6 C test program and libc for x86-64 and AArch64 (host build tool, not shipped) |
| binutils-aarch64-linux-gnu 2.42 | GPL-3.0 | assembling AArch64 C programs and linking AArch64 C and Rust programs (host build tool, not shipped) |
| git | GPL-2.0 | version control |

## Test fixtures
| File | Origin | License |
|---|---|---|
| `xtask/testdata/foreign-rgb.png`, `foreign-rgba.png` | 64×64 gradient generated on the build host with Pillow (to prove the PNG reader refuses foreign PNGs). Generated data, no third-party content. | Apache-2.0 (ours) |
| `crates/zelqa-fdt/testdata/qemu-virt-acpi-off.dtb` | Device tree QEMU 10.0.13 generates for `-machine virt,acpi=off -m 512M -smp 2` (`dumpdtb`), trimmed to its blocks (header `totalsize` set to 7752). Machine description data produced by the tool, no code. | Generated data (QEMU is GPL-2.0; the output is a hardware description) |

## Project artwork (first-party)
Oliver's own work, licensed with the project. Not third-party, but recorded here
so the origin of every shipped asset is in one place (AGENTS.md part 8).

| File | Origin | License |
|---|---|---|
| `assets/brand/zelqa-logo.png` | Official ZELQA mark, designed by Oliver Torden in 2026: a chrome ribbon sphere with a Z slash, RGBA 1024×1024 with a transparent background, rendered from the vector reconstruction in `crates/zelqa-gfx/src/logo.rs`. He owns the artwork. The kernel draws the mark in our own rasteriser (D31, D89), not this bitmap. | Apache-2.0 (Oliver-provided) |
| `assets/brand/zelqa-logo-tight.png` | Tight square crop of the same mark (no new design). | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans-Thin.otf` | Fjord Sans Thin (weight 100), designed by Oliver Torden in 2026. CFF outlines and GPOS kerning, 90 glyphs. He owns the typeface. Flattened to polygons at build time (D34). | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans-Regular.otf` | Fjord Sans Regular (weight 400), same family and origin. | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans-Bold.otf` | Fjord Sans Bold (weight 700), same family and origin. | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans.glyphs` | Glyphs source for the Regular cut (build scripts and previews sit beside it and are not shipped in the kernel). | Apache-2.0 (Oliver-provided) |
| `assets/fonts/tt-test/ZelqaTest.ttf` | ZelqaTest, our own 14-glyph TrueType test font built by `assets/fonts/tt-test/build.py` from first-party polygons, quadratic contours and one scaled composite glyph, with cmap formats 4 and 12. Used by the M10 T2 TrueType tests and the `gfx` showcase (D97); the build script is not shipped in the kernel. | Apache-2.0 (first-party) |
| `assets/png/zelqa-demo.png` | Our own 64x64 RGBA PNG badge (blue/teal diagonal ribbons, rounded transparent corners, all five row filters) built by `assets/png/build.py` with the Python standard library. Used by the M10 T3 `gfx` showcase (D98); the build script is not shipped in the kernel. | Apache-2.0 (first-party) |
