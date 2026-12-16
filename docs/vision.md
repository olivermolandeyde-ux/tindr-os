<!-- SPDX-License-Identifier: Apache-2.0 -->
# ZELQA vision

ZELQA is an original desktop operating system for x86-64 and ARM64, written in Rust from an empty
directory. It aims to beat macOS, Windows and Linux on the ten promises in AGENTS.md part 7:
instant start (< 3 s to a usable desktop), small (< 150 MB RAM idle, < 300 MB image), fast
(first frame < 100 ms, 60 fps with 99 % of frames < 16.6 ms, search < 50 ms over 100 000 files),
and trustworthy (crashes are contained, power loss never corrupts the filesystem, updates are
atomic with automatic rollback, every app is sandboxed, no telemetry, ads or forced accounts,
uninstall leaves nothing behind).

## Principles
- **Capabilities, not root.** A Task can only touch what it holds a handle to (Ledger).
- **Small kernel, everything else restartable.** Drivers and services live in user space and are
  supervised by Hearth; a crash restarts a component, never the machine.
- **Discover, never assume.** Hardware is found through ACPI and Device Tree. No fixed addresses.
- **Asynchronous by default.** IPC over Gates is async; the UI thread never blocks.
- **Proof over claims.** Every feature is proven by an automated test in QEMU on both
  architectures, and every promise has a benchmark.
- **Norwegian from day one.** UTF-8 everywhere: æ, ø and å work in fonts, keyboard, file names
  and sorting.
- **Own expression.** Nordic, calm, sharp and fast. Design tokens live in one file. Light and dark
  mode. No imitation of other systems.

## Layers
`zelqa-boot` (UEFI loader) → hybrid kernel (HAL per arch, VM, scheduler, Tasks, Weaves, Gates,
Ledger) → user-space drivers → Hearth + Registry → Unix layer (VFS, ZelqaFS, processes, TTY,
sockets) → runtime (own libc, Rust runtime) → graphics (vector library, text engine, compositor)
→ declarative UI toolkit → desktop and apps.
