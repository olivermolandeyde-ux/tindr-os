STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M5 SMP og scheduler, på grenen `freebuff/bab17488409ed3abf214ed8a` (fra `main` ved `f85aca7`). M0–M4 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`.
- **Oppgave:** T1 og T2 i `docs/milestones/m5.md` er gjort. Neste er T3.
- **Sist gjort:** Nytt verktøyoppsett på en tredje vert (Linux uten sudo, QEMU 8.2.2, `TINDR_ACCEL=tcg`). `tindr-sched` har vekter (Lav 1, Normal 4, Høy 8), stride-kø med `pass` og en ventetabell for futex, alle med host-tester og fuzz. Kjernen har `Weave.priority` og `vpass`, og `qemu:prio` viser 32/5 skiver (x86-64) og 42/6 (AArch64) for Høy mot Lav. `cargo xtask check` er grønn.
- **Neste steg:** T3: `PERCPU`-tilstand og CPU-oppdagelse fra MADT (prosessoroppføringer) og DT/PSCI, med en logglinje som viser alle CPU-er. Deretter T4/T5 (AP-oppstart), T6 (kø per CPU), T7 (TLB-shootdown), T8 (`SYS_WAIT`/`SYS_WAKE` med ventetabellen), T9 (QEMU-tester) og T10 (rapport).
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (se `docs/toolchain.md` og D77).
