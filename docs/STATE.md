STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1` (alle oppgaver 5 eller 6, rapport i `docs/reports/m1.md`).
- **Oppgave:** M2 T4 Bytt til egne sidetabeller med W^X, deretter unntaksbehandlere (T5–T7).
- **Sist gjort:** T3 `tindr-paging` (D28): nøytral mapper med x86-64 og AArch64 4-nivå-formater, 4 KiB / 2 MiB / 1 GiB, vertstester og fuzz på simulert minne. T1 og T2 er ferdige (`qemu:alloc` grønn på begge arkitekturer).
- **Neste steg:** Kjernen bygger og bytter til egne sidetabeller med W^X og enhetsminne for skjerm, UART og avbruddskontroller (T4), deretter unntaksbehandlere (T5–T7) som trengs for å bevise W^X og fange sidefeil.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
