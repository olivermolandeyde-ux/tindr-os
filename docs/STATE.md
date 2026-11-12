STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1`.
- **Oppgave:** M2 T7 Unntaksskjerm (gyllen-testet), deretter ACPI/MADT og tidtaker (T8–T12).
- **Sist gjort:** T4–T6 (D29, D30) er merget. Offisielt Tindr-merke tegnes som vektorer på oppstartsskjermen (D31); polygonkanter har 8×8 heltallsdekning så diagonalene ikke blir trappekanter. Tekst-API-et tar en primær font med reservedekke; i dag er det bare Tindr Sans (D32).
- **Neste steg:** Unntaksskjerm med vektor, adresse og registre, gyllen-testet (T7). Deretter MADT/HPET/GTDT og tidtaker (T8–T11) og boot-fremgang animert av tidtakeren (T12).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
