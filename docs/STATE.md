STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M7 Drivere, PCIe og virtio pågår på grenen `milestone-7` (pushet til origin); planen står i `docs/milestones/m7.md`. M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg `m6` og PR/MR venter til Oliver ber om det.
- **Oppgave:** M7 T12 Rapport og uavhengig vurdering (T1–T12 er ferdige; full suite grønn; uavhengig vurdering gjenstår).
- **Sist gjort:** M7 T9–T11 er ferdige: `userland/virtio-gpu` (display-info, EDID når tilbudt, create-2d, attach-backing, flush) og `userland/virtio-input` (tastatur og mus, skilt med EV_REL-bits) med `driver-gpu` og `driver-input`-tester; QMP-hooken i `xtask` sender `input-send-event` for tast og relativ mus når driveren sier `driver-input-ready`. Alle fire driver-testene (`driver-block`, `driver-restart`, `driver-net`, `driver-gpu`, `driver-input`) passerer på x86-64 og AArch64 under TCG, og `cargo xtask check` gir `check: OK`. M7 T1–T11 er dermed avkrysset; bare T12 (rapport og uavhengig vurdering) gjenstår før M7 kan lukkes.
- **Neste steg:** Fersk uavhengig vurdering av M7 (alle oppgaver ≥5), rett eventuelle funn, merge/tagg `m7`, og videre til M8 og M22 og Varde.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77).
