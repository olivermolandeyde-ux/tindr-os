STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er implementert på grenen `freebuff/bab17488409ed3abf214ed8a` (fra `main` ved `f85aca7`). M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. M6 venter på andre runde med uavhengig vurdering.
- **Oppgave:** M6 T1–T10 er krysset av i `docs/milestones/m6.md`. Etter ny godkjent vurdering (minst 5 per oppgave, D11): commit rapportvurderingen og gå videre til M7 (drivere, PCIe, virtio og blokk/nett).
- **Sist gjort:** Første uavhengige grader ga samlet 4 (T9 og T10 = 4) fordi AArch64 `qemu:weaves` feilet én gang i full suite etter en vertsstans, og for to rapporteringsfeil. D88 lar begge arkitekturtimerne gjøre opp alle tapte 1 ms-perioder i én interrupt; `TaskEvent`-validering, Hearth-testens PC/adresse-krav, feilopprydding i `SYS_SPAWN` og rapportens svakheter er rettet i `79c28d6`. Full suite etter rettingene: 47/47 på x86-64 og 49/49 på AArch64, `cargo xtask check` grønn.
- **Neste steg:** La en ny fersk underagent kjøre check, M6-testene og full suite på begge arkitekturer og gi karakter 1–6 per oppgave. Før vurderingen inn i `docs/reports/m6.md` og oppdater STATE/journal. Deretter skrive `docs/milestones/m7.md` og starte M7.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (D77).
