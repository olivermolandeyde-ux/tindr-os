STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M1 Boot og skjerm (neste). M0 Grunnmur er ferdig, merget til `main` og tagget `m0` (pushet).
- **Oppgave:** Ingen M1-oppgave er startet ennå.
- **Sist gjort:** Uavhengig vurdering av M0: alle oppgaver fikk 4–5 (se `docs/reports/m0.md`). `just ci` grønn på x86-64 (KVM) og ARM64 (TCG). Merge `milestone-0` → `main` (uten fast-forward), tagg `m0`, push av `main`, `milestone-0` og `m0`.
- **Neste steg:** Lag grenen `milestone-1` fra `main`. Skriv `docs/milestones/m1.md` først (mål, design, 5–15 oppgaver, navngitte akseptansetester, inkludert første gylne-bilde-test med «Blåbærsyltetøy æøå ÆØÅ»). Ta gjerne med de små rettelsene fra M0-rapporten («Ting å rette senere»): bench-merket skal bruke faktisk akselerator, RSDP-lengde fra `Length`, hengtesten skal sjekke at prosessen er drept, æøå-sjekken skal se på rekkefølgen.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md).
