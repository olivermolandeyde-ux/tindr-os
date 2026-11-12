STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1`.
- **Oppgave:** M2 T8 `tindr-acpi` (MADT/HPET/GTDT) og FDT-avbrudd/tidtaker, deretter tidtakeren (T9–T11) og animert boot-fremgang (T12).
- **Sist gjort:** T7 unntaksskjerm er gyllen-testet (D33). Et uventet unntak viser vektor, adresse og registre (skjerm + serie). `test=exception-screen` forhåndslaster kjente registre og tar en udefinert instruksjon; skjermen tegner fiksturen (pc = 0), de ekte verdiene går til serieloggen. Stoppskjermen er satt opp typografisk (innholdstilpasset panel, offisielt merke, ingen tom fullskjerms-flate) og gjelder også vanlige panikk-skjermer. Polygon-AA (8×8) fra tidligere i økten ligger allerede på grenen.
- **Neste steg:** `tindr-acpi` MADT/HPET/GTDT og FDT-noder (T8), deretter LAPIC-tidtaker mot HPET/PM (T9), GIC + generic timer (T10), monoton klokke og 1 kHz tick (T11), boot-fremgang animert av tidtakeren (T12), og rapporten (T13).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
