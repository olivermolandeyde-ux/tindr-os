<!-- SPDX-License-Identifier: Apache-2.0 -->
## 2026-12-16 M5 independent grading, M6 start
- A fresh subagent graded M5 at `55cad90` without build context and ran the
  tests itself. `cargo xtask check` OK; all ten M5 QEMU runs green on both
  arches; full suites 44/44 (x86-64) and 46/46 (AArch64) after D80; extra
  `tlb`, `futex` and `smp-stress` runs 3/3 on both. Grades T1–T10 all 5,
  overall 5, no blocking findings. D11 (minimum 5) is met.
- Report updated with the independent assessment. PR/MR and merge/tag are
  left for later per Oliver's instruction; the work continues on this branch.
- Starting M6: libc, Rust runtime, user allocator, Hearth with service
  manifests and restart on crash, initrd and crash reports. First a plan in
  `docs/milestones/m6.md`.
