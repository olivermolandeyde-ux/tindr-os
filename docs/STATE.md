STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M5 SMP og scheduler er ferdig og uavhengig vurdert til 5. M6 Hearth og brukerrom er neste, på grenen `freebuff/bab17488409ed3abf214ed8a` (fra `main` ved `f85aca7`). M0–M4 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`.
- **Oppgave:** Skrive `docs/milestones/m6.md` og starte M6 i `docs/milestones/m6.md`. M5-oppgavene T1–T10 er ferdige.
- **Sist gjort:** M5 ble implementert og testet på begge arkitekturer. En fersk underagent vurderte `55cad90` uavhengig: T1–T10 alle 5, samlet 5, `cargo xtask check` grønn, alle M5-testene grønne på begge arkitekturer, og hele QEMU-suiten 44/44 på x86-64 og 46/46 på AArch64 etter D80. Rapporten `docs/reports/m5.md` og journalen er oppdatert.
- **Neste steg:** Skrive `docs/milestones/m6.md` (libc, Rust-runtime, allokator, Hearth med tjenestemanifester og omstart ved krasj, initrd, krasjrapporter), deretter implementere M6 og teste på begge arkitekturer. Fletting til `main`, tagg `m5` og PR/MR tas senere etter Olivers beskjed.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (D77).
