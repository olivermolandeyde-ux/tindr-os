STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M7 Drivere, PCIe og virtio er planlagt i `docs/milestones/m7.md` på grenen `freebuff/bab17488409ed3abf214ed8a`. M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg `m6` og PR/MR venter til Oliver ber om det.
- **Oppgave:** M7 T1 `tindr-pci` (ECAM, konfigurasjonsrom, BAR-er, kapabiliteter og MCFG med host-tester og fuzz).
- **Sist gjort:** M6 lukket etter andre uavhengige runde (`a688914`). M7-planen er skrevet med drivermodell, enhetsobjekt, fem nye syscalls, virtio-blk/nett/GPU/inndata og akseptansetestene `driver-block`, `driver-restart`, `driver-net`, `driver-gpu` og `driver-input`.
- **Neste steg:** Implementere M7 T1 `crates/tindr-pci` med host-tester og fuzz, deretter T2 `tindr-virtio` og kjerneenhetsobjektet (T3–T4).
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (D77).
