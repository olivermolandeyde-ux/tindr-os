STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M3 Weaves og syscalls på `milestone-3`. Vurdering 3 ga T6 karakter 4 (brukerstakken var utestet); runde 4 retter det (D52). `just ci` grønn (46 av 46), stress 200 av 200.
- **Oppgave:** Fjerde uavhengige vurdering. Alle oppgaver må ha minst 5 før fletting og tagg.
- **Sist gjort:** Løkkeprogrammet bruker brukerstakken over preemption; `write` med dårlig buffer testet; AArch64-kjernen er soft-float; faste registre i `resume_boot`.
- **Neste steg:** Fersk vurderer kjører CI selv og saboterer. Deretter `git merge --no-ff milestone-3` til `main`, tagg `m3`, push, og start M4. M4-planen må ta med svakhetene i rapporten (FP/SIMD ved bytte, tomgangs-Weave, stakk-løfting, SError/FIQ, NMI-vindu i syscall-inngangen, vaktsider for stakker).
- **Blokkert:** Fletting og tagg til vurderingen er ferdig.
