STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M7 Drivere, PCIe og virtio pågår på grenen `freebuff/bab17488409ed3abf214ed8a`; planen står i `docs/milestones/m7.md`. M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg `m6` og PR/MR venter til Oliver ber om det.
- **Oppgave:** M7 T2 `zelqa-virtio` (split-virtqueue, feature-bits, status og bufferhåndtering med host-tester og fuzz).
- **Sist gjort:** Systemet heter nå ZELQA (D89): alle crates, filer, miljøvariabler, testmarkører, magiske strenger og brukertekster er omdøpt fra Tindr, og den nye logoen (krommet båndkule med Z) er tegnet som vektorpolygoner i `crates/zelqa-gfx/src/logo.rs` med kromskygge på oppstartsskjermen. Nye merker og PNG-er i `assets/brand/` er på plass, gullbildene er gjenskapt fra vertsrendereren og unntaksgullbildene med `ZELQA_BLESS=1`. Full QEMU-suite er grønn: 47/47 på x86-64 og 49/49 på AArch64, og `cargo xtask check` er grønn. Før dette: M7 T1 `crates/zelqa-pci` (`b52626e`, clippy-retting i `720f68e`).
- **Neste steg:** Implementere M7 T2 `crates/zelqa-virtio` med host-tester og fuzz, deretter kjerneenhetsobjektet og syscall 20–24 (T3–T4), drivermanifest/Hearth (T5) og virtio-blk med `qemu:driver-block` og `qemu:driver-restart` (T6–T7).
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77).
