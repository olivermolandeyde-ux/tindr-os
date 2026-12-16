STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig på grenen `freebuff/bab17488409ed3abf214ed8a` (fra `main` ved `f85aca7`) og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg `m6` og PR/MR venter til Oliver ber om det.
- **Oppgave:** Skrive `docs/milestones/m7.md` og starte M7 (drivere, PCIe, virtio og blokk/nett).
- **Sist gjort:** Andre runde med fersk underagent vurderte `9af07a5`: `cargo xtask check` grønn, seks målrettede M6-/timer-/weaves-tester grønne på begge arkitekturer, og full suite 47/47 på x86-64 og 49/49 på AArch64. D88 rettet timer-opphenting, `TaskEvent`/Hearth-testen ble strammet, og rapporten er oppdatert med begge vurderingsrundene.
- **Neste steg:** Planlegge M7 i `docs/milestones/m7.md` etter veikartet (brukerromsdrivere med enhetstre og matching, PCIe, virtio-blokk/nett, og tester der blokk leses/skrives og en drept driver startes på nytt), deretter implementere og teste på begge arkitekturer.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (D77).
