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

## 2026-12-16 M6 implementert og testet
- M6 ble bygget og committet i `4d957e8`: `tindr-initrd` (TINDRIN1 med
  sjekksum), `tindr-alloc` (boundary-tags, deling, sammenslåing og vekst),
  `tindr-manifest` (`name`, `program`, `restart`), egen libc for C,
  `tindr-rt` med global allokator for Rust, og Hearth som leser initrd,
  starter tjenester og restarter dem etter manifestet. Kjernen fikk
  `SYS_HEAP_GROW` (16), `SYS_INITRD_LIST` (17), `SYS_INITRD_READ` (18) og
  `SYS_SPAWN` (19), 32-byte `TaskEvent` og `crash:`-logg med PC og adresse.
  Normal oppstart skriver `Tindr is up; memory is online; starting Hearth.`
- `qemu:c-program`, `qemu:rust-program`, `qemu:hearth` og `qemu:image-boot`
  gikk grønt på x86-64 og AArch64. `cargo xtask check` ga `check: OK`.
- Feil funnet og rettet: `tindr-alloc::ensure` vokste ikke når heapen var
  fragmentert (Rust-programmet feilet på 8192 byte); AArch64 Rust-ELFer lenkes
  nå med GNU ld fra kryssverktøyet fordi rust-lld avviste PIE-relokasjoner i
  sysroot-`alloc` (D84 oppdatert); `qemu:copy` hadde en sjelden kappløp på
  AArch64 fordi `ping` og kallet delte Gate (D87), og testen bruker nå to
  Gates og gikk 5/5 på begge arkitekturer. Hearth-testen krever nå også
  Hearths egen krasjrapport med PC og feiladresse.
- Første fulle suite: 47/47 på x86-64, 48/49 på AArch64 (bare `copy`).
  Etter D87 kjøres hele M0–M6-suiten på nytt før uavhengig vurdering og
  dokumentcommit.
