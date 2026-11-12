STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1`.
- **Oppgave:** Tidtakeren (T9–T11), animert boot-fremgang (T12) og rapporten (T13).
- **Sist gjort:** Fjord Sans er primær systemfont i tre vekter (Thin 100, Regular 400, Bold 700). CFF-omrissene flates ut ved bygging, kjøres med 8×8 heltallsdekning og GPOS-kerning (D34). Tindr Sans dekker manglende tegn. Gullbilder for all tekst er oppdatert fra vertsrendreren på begge arkitekturer. T8 (ACPI/FDT-tidtakere) og T7 (unntaksskjerm) ligger allerede på grenen.
- **Neste steg:** LAPIC-tidtaker mot HPET/PM (T9), GIC + generic timer (T10), monoton klokke og 1 kHz tick (T11), boot-fremgang animert av tidtakeren (T12), og rapporten (T13).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
