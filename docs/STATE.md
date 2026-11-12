STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1` (alle oppgaver 5 eller 6, rapport i `docs/reports/m1.md`).
- **Oppgave:** M2 T3 `tindr-paging` (mapper for begge sidetabellformater).
- **Sist gjort:** T1 `tindr-frames` (D25) og T2 `tindr-heap` + `GlobalAlloc` (D26). `qemu:alloc` er grønn på begge arkitekturer (x86_64 KVM, aarch64 TCG). Tidlig AArch64-identitetskart 0–2 GiB (D27) fordi AAVMF ikke mapper all konvensjonell RAM. Null-siden er reservert (skriving til adresse 0 er UB). Stabil boot-logglinje `memory: heap online` (fasitbilder oppdatert fra vertsrendring).
- **Neste steg:** Skriv `tindr-paging` med vertstester på simulert minne (M2 T3), deretter bytt til egne sidetabeller med W^X (T4) og unntaksbehandlere (T5–T7).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
