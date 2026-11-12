STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M3 Weaves og syscalls er ferdig implementert på `milestone-3`: T1–T13 er krysset av, rapporten ligger i `docs/reports/m3.md` uten egenkarakterer. `just ci` er grønn (42 QEMU-kjøringer, 177 vertstester). Venter på en helt fersk, uavhengig gjennomgang (minimum 5) før fletting til `main` og taggen `m3`.
- **Oppgave:** Uavhengig vurdering av M3 (ikke selvgradering).
- **Sist gjort:** T5 droppet den lave identiteten av kjernebildet (D41). T6–T11: brukermodus (syscall/svc, EL0/CPL 3), Weave-kontrollblokk, 10 ms rund-robin, syscalls write/yield/exit, `qemu:weaves` og `qemu:weave-crash` grønne på x86-64 (KVM) og AArch64 (TCG). T12: norsk rapport. T13 (unntaksskjerm) var ferdig tidligere (D39, D40).
- **Neste steg:** Fersk uavhengig gjennomgang, rette det som får under 5, deretter flette og tagge `m3` (aldri force-push).
- **Blokkert:** Teknisk sett ingenting. Prosess: merge/tag venter på uavhengig karakter (minimum 5). QEMU kjøres som `sg pulse-access -c "just ci"` for KVM. AArch64 kjører under TCG (tall merkes «estimert»).
