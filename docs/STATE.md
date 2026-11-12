STATUS: REVIEW
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). Alle oppgaver T1–T13 er krysset av. Rapporten er `docs/reports/m2.md`. Klar for uavhengig gjennomgang (ingen egenkarakter).
- **Oppgave:** Ingen åpen M2-oppgave.
- **Sist gjort:** T9–T13: local APIC + LAPIC-tidtaker mot HPET, GICv2/v3 + generisk tidtaker, monoton `now()` og 1 kHz tikk (innenfor 2 % på KVM og TCG, D35), animert oppstartssøyle med bevegelsestoknene, `qemu:page-fault`, `qemu:timer` og `qemu:no-dt-gic`. MADT GICC-forskyvningene rettet til ACPI 6.5. `just ci` grønn: 36/36 QEMU, 170 vertstester.
- **Neste steg:** Uavhengig gjennomgang av M2. Ikke merge/tag før den er ferdig.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
