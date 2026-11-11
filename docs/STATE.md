STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0 Grunnmur
- **Oppgave:** Alle oppgaver i M0 er ferdige. M0 venter på uavhengig karaktersetting.
- **Sist gjort:** Oppsett, verktøykjede, testkjører, boot-smoke, dokumenter og rapport. `just ci` er grønn på x86-64 (KVM) og ARM64 (TCG). Alt ligger på grenen `milestone-0` (pushet til origin).
- **Neste steg:** En fersk vurderer kjører `just ci` og setter karakterer i `docs/reports/m0.md`. Er alle 4 eller bedre: merge `milestone-0` til `main`, tagg `m0`, push, og start M1 (skriv `docs/milestones/m1.md` først). Ikke merge eller tagg før karakterene er satt.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md).
