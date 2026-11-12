STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1` (alle oppgaver 5 eller 6, rapport i `docs/reports/m1.md`).
- **Oppgave:** M2 T1 `tindr-frames` (fysisk allokator).
- **Sist gjort:** Skjermlogg uten UART testet på begge arkitekturer (D22), `just image`/`just run`/`image-boot` (D23), panikkskjermens hjelpetekst avhenger av seriell (D24), fuzzing av token- og glyph-parser, ingen `#[ignore]`-tester, rapport M1, merge til `main`, tagg `m1`, M2-plan.
- **Neste steg:** Skriv `tindr-frames` med vertstester og fuzzing (M2 T1), deretter heap (T2) og sidetabeller (T3).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
