STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M3 Weaves og syscalls på `milestone-3`. Vurdering 2 ga T9 og T11 karakter 4; runde 3 retter det (D50, D51). `just ci` grønn (46 av 46), stress 200 av 200.
- **Oppgave:** Tredje uavhengige vurdering. Alle oppgaver må ha minst 5 før fletting og tagg.
- **Sist gjort:** `yield` testet i `qemu:syscalls`, strengere `qemu:weave-crash` (to feilende Weaves, alle fire overlevende må skrive), ny `qemu:sched-lock`, `IrqSpinLock`, RELRO endres på stedet (`Mapper::protect`).
- **Neste steg:** Fersk vurderer kjører CI selv og saboterer. Deretter `git merge --no-ff milestone-3` til `main`, tagg `m3`, push, og start M4. M4-planen må ta med svakhetene fra runde 3 (FP/SIMD, tomgangs-Weave, stakk-løfting, SError/FIQ, syscall-inngang på brukerstakk).
- **Blokkert:** Fletting og tagg til vurderingen er ferdig.
