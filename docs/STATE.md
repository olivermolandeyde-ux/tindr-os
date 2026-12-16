STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er implementert på grenen `freebuff/bab17488409ed3abf214ed8a` (fra `main` ved `f85aca7`). M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. M6 venter på endelig full suite og uavhengig vurdering.
- **Oppgave:** M6 T1–T10 er krysset av i `docs/milestones/m6.md`. `docs/reports/m6.md` er skrevet. Deretter M7 (drivere, PCIe, virtio og blokk/nett).
- **Sist gjort:** M6 ble implementert i `4d957e8` (initrd, allokator, manifest, libc, Rust-runtime, Hearth og fire nye syscalls). D87 og strengere Hearth-test kom i `3d52464`. `cargo xtask check` er grønn, og `c-program`, `rust-program`, `hearth` og `image-boot` er grønne på begge arkitekturer. Første fulle suite var 47/47 på x86-64; AArch64 hadde én sjelden `copy`-feil som D87 rettet (5/5 på begge etterpå). Hele M0–M6-suiten kjøres på nytt etter D87.
- **Neste steg:** Bekrefte full M0–M6-suite (47 x86-64, 49 AArch64), la en fersk underagent vurdere M6 strengt (minst 5 per oppgave, D11), oppdatere rapporten med vurderingen, committe dokumentene og gå videre til M7.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (D77).
