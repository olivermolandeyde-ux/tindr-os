STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0 Grunnmur er lukket med taggen `m0.1` (alle oppgaver fikk 5 av en uavhengig vurderer). Taggen `m0` blir stående (D11). M1 Boot og skjerm er neste.
- **Oppgave:** Start M1. Først to funn fra M0-vurderingen: (1) ARM64 under TCG henger av og til i firmware (ca. 3 % av kjøringene, før vår app lastes) – finn årsaken eller et stabilt tiltak og før det i decisions.md; (2) `ci` skal nekte `TINDR_BLESS=1`. Skriv deretter `docs/milestones/m1.md`.
- **Sist gjort:** Uavhengig vurdering av M0: `sg pulse-access -c "just ci"` grønn (56,9 s), `just bench` grønn, KVM-stopp prøvd, én-piksel-feil fanget av gyllent-bilde-testen. Karakterer i `docs/reports/m0.md`. `milestone-0` er merget til `main` og tagget `m0.1`.
- **Neste steg:** Lag gren `milestone-1` fra `main`, rett de to funnene, skriv M1-planen og begynn på loaderen.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md).
