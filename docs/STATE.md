STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M1 Boot og skjerm er ferdig: alle 13 oppgaver krysset av, `just ci` grønn (25 QEMU-kjøringer på begge arkitekturer, 111 vertstester), rapport med karakterer i `docs/reports/m1.md` (alle 5 eller 6). Merges til `main` og tagges `m1`.
- **Oppgave:** M2 Minne og avbrudd (se `docs/milestones/m2.md` når den er skrevet).
- **Sist gjort:** Skjermlogg uten UART testet på begge arkitekturer (D22), `just image`/`just run`/`image-boot` (D23), panikkskjermens hjelpetekst avhenger av seriell (D24), fuzzing av token- og glyph-parser, ingen `#[ignore]`-tester, rapport M1.
- **Neste steg:** Lag gren `milestone-2` fra `main`, skriv M2-planen og start med fysisk allokator.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
