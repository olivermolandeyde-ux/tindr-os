STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd (gren `milestone-2`, plan i `docs/milestones/m2.md`). M1 Boot og skjerm er ferdig, merget til `main` og tagget `m1`.
- **Oppgave:** M2 T7 Unntaksskjerm (gyllen-testet), deretter ACPI/MADT og tidtaker (T8–T12).
- **Sist gjort:** T3 `tindr-paging` (D28). T4 egne sidetabeller med W^X og enhetsminne (D29); `qemu:paging` grønn på begge arkitekturer. T5 x86-64 GDT/TSS/IDT og T6 AArch64 VBAR med felles feil-krok som kan gjenoppta (D30). `qemu:alloc` er fortsatt grønn etter byttet. Stabil boot-logglinje `paging: own tables, W^X`.
- **Neste steg:** Unntaksskjerm med vektor, adresse og registre, gyllen-testet (T7). Deretter MADT/HPET/GTDT og tidtaker (T8–T11) og boot-fremgang animert av tidtakeren (T12).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
