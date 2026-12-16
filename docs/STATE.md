STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M7 Drivere, PCIe og virtio pågår på grenen `freebuff/bab17488409ed3abf214ed8a`; planen står i `docs/milestones/m7.md`. M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg `m6` og PR/MR venter til Oliver ber om det.
- **Oppgave:** M7 T2 `tindr-virtio` (split-virtqueue, feature-bits, status og bufferhåndtering med host-tester og fuzz).
- **Sist gjort:** M7 T1 `crates/tindr-pci` er implementert (`b52626e`, clippy-retting i `720f68e`): MCFG-parser, ECAM-adressering, konfigurasjonsrom, BAR-base/størrelse og løkkesikker kapabilitetsvandring, med 5 host-tester inkl. fuzz av 3000 MCFG-tabeller og 3000 configrom. `cargo xtask check` er grønn og kjører nå også `tindr-pci`-testene.
- **Neste steg:** Implementere M7 T2 `crates/tindr-virtio` med host-tester og fuzz, deretter kjerneenhetsobjektet og syscall 20–24 (T3–T4), drivermanifest/Hearth (T5) og virtio-blk med `qemu:driver-block` og `qemu:driver-restart` (T6–T7).
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (D77).
