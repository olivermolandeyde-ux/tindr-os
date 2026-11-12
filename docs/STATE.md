STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M3 Weaves og syscalls på `milestone-3`. Uavhengig vurdering er skrevet i `docs/reports/m3.md`. T11 fikk 3/6; `just ci` var rød (`qemu:weave-crash` på AArch64 tidsavbrøt). Ingen fletting og ingen `m3`-tagg.
- **Oppgave:** Rett dødlåsen i planleggeren (T11) før ny vurdering, merge og tagg.
- **Sist gjort:** Uavhengig M3-gjennomgang: T1 6, T2 5, T3 6, T4 6, T5 5, T6 5, T7 5, T8 5, T9 5, T10 5, T11 3, T12 5, T13 6.
- **Neste steg:** Masker IRQ rundt `SCHED.lock()` (eller ta ikke låsen fra tidtaker-IRQ), ikke sett `STARTED` før vevene er klare, og vis at `qemu:weave-crash` er stabilt grønn på AArch64. Deretter ny uavhengig sjekk av T11 og `just ci`.
- **Blokkert:** Fletting til `main` og taggen `m3` til T11 er minst 5 og CI er grønn.
