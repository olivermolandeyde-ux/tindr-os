STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M3 Weaves og syscalls på `milestone-3`. T11 er rettet (D43), og tre nye feil funnet av nye tester er rettet (D44, D47, D48). `just ci` er grønn på Mac-verten (44 av 44), stress 150 av 150.
- **Oppgave:** Ny uavhengig vurdering av M3. Alle oppgaver må ha minst 5 før fletting og tagg.
- **Sist gjort:** Runde 2 i `docs/reports/m3.md`: T11-fiks, `qemu:syscalls`, sjekket avmapping av lav kjerneidentitet, firmware-vinduer for MMIO, enkeltskudds LAPIC-tidtaker, vertsuavhengig loggskjerm (D49).
- **Neste steg:** Fersk vurderer kjører CI selv og saboterer minst to ting. Deretter `git merge --no-ff milestone-3` til `main`, tagg `m3`, push, og start M4.
- **Blokkert:** Fletting og tagg til vurderingen er ferdig.
