# SPDX-License-Identifier: Apache-2.0
# ZELQA task runner. All logic lives in `cargo xtask` (xtask/); these are short aliases.

# List the available commands.
default:
    @just --list

# Fast: fmt, SPDX headers, clippy without warnings, host unit tests, UEFI builds.
check:
    cargo xtask check

# Build every UEFI package for one or both architectures (x86, arm, all).
build arch="all":
    cargo xtask build {{arch}}

# QEMU tests on both architectures (or one: just test x86 / just test arm).
test arch="all":
    cargo xtask test {{arch}}

# Everything: check + QEMU tests on both architectures + benchmarks.
ci:
    cargo xtask ci

# Boot in QEMU with serial on this terminal (time-limited, see ZELQA_RUN_TIMEOUT).
run arch name="":
    cargo xtask run {{arch}} {{name}}

# Run one QEMU test many times to catch rare hangs (e.g. just stress arm boot 100).
stress arch name="boot" runs="50":
    cargo xtask stress {{arch}} {{name}} {{runs}}

# Benchmarks (boot time to PASS per architecture; TCG numbers are marked "estimert").
bench:
    cargo xtask bench

# Bootable disk images under build/.
image arch="all":
    cargo xtask image {{arch}}

# Build the images here and from a copy of the source elsewhere, and compare.
repro arch="all":
    cargo xtask repro {{arch}}

# 30-minute syscall fuzz soak in QEMU on both architectures (parallel, logs in build/fuzz-soak/).
fuzz-30m:
    cargo xtask fuzz-soak 30
