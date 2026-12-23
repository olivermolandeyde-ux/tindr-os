<!-- SPDX-License-Identifier: Apache-2.0 -->
# Stubs

Temporary stand-ins that are called from code. A milestone cannot close while it has its own
stubs listed here.

| Where | What is missing | Added in | Must be gone by |
|---|---|---|---|
| `userland/varde/main.rs`, `xtask/src/scenes.rs` (`StillMachine`) | Files for Varde apps: every call answers with an I/O error. No shipped app asks for files yet. | D156 | The first app that asks for `Files` |

Notes (not stubs): `just image` packages `zelqa-boot` and the kernel (D23).
