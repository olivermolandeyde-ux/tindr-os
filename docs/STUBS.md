<!-- SPDX-License-Identifier: Apache-2.0 -->
# Stubs

Temporary stand-ins that are called from code. A milestone cannot close while it has its own
stubs listed here.

| Where | What is missing | Added in | Must be gone by |
|---|---|---|---|
| — | No stubs. | — | — |

Notes (not stubs): `just image` currently packages the M0 boot-smoke app; from M1 it packages
`tindr-boot` and the kernel. Golden-image comparison is implemented and unit tested, but the
first QEMU test that uses a golden image is M1's boot banner (the M0 screen is drawn by firmware
text and changes with firmware versions).
