STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1`.
- **Oppgave:** Fjord Sans som primær systemfont (Oliver leverte fonten), deretter tidtakeren (T9–T11), animert boot-fremgang (T12) og rapporten (T13).
- **Sist gjort:** T8 er ferdig: `tindr-acpi` leser MADT (lokal APIC, I/O APIC, GIC), HPET, GTDT og PM-tidtakeren i FADT; `tindr-fdt` finner ARM GIC (v2/v3) og den generiske tidtakeren. Alt er vertstestet og fuzzet. T7-unntaksskjermen ligger allerede på grenen.
- **Neste steg:** Fjord Sans inn som primær font med Tindr Sans som reservedekke, deretter LAPIC-tidtaker mot HPET/PM (T9), GIC + generic timer (T10), monoton klokke og 1 kHz tick (T11), boot-fremgang animert av tidtakeren (T12), og rapporten (T13).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
