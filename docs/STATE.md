STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0 Grunnmur (åpnet igjen etter D11: alle oppgaver må ha minst 5).
- **Oppgave:** Rettingene for T2, T7 og T8 og de små punktene er ferdige. M0 venter på ny uavhengig vurdering.
- **Sist gjort:** KVM-mangel er nå høylytt (ci/bench stopper), `just check` sjekker verktøykjeden mot toolchain.md, sudo-avviket er dokumentert (D12). Ny QEMU-test `screen` med gyllent bilde og nøyaktig likhet på begge arkitekturer (D14). Bench-merket kommer fra kjøringene selv (D13). RSDP-lengde, hengtest og æøå-rekkefølge rettet. `sg pulse-access -c "just ci"` er grønn (4 QEMU-kjøringer, 53 vertstester). Alt er pushet på `milestone-0`.
- **Neste steg:** En fersk vurderer kjører `sg pulse-access -c "just ci"` og setter nye karakterer i `docs/reports/m0.md`. Er alle 5 eller mer: vanlig merge av `milestone-0` til `main` (ingen force-push), tagg `m0.1`, push. Taggen `m0` blir stående (D11). Deretter start M1 (skriv `docs/milestones/m1.md` først). Ikke merge eller tagg før karakterene er satt.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md).
