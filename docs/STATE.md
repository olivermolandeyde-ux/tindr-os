STATUS: NEEDS_OLIVER
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M5 SMP og scheduler, på grenen `freebuff/bab17488409ed3abf214ed8a` (fra `main` ved `f85aca7`). M0–M4 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`.
- **Oppgave:** T1–T10 i `docs/milestones/m5.md` er gjort, og rapporten `docs/reports/m5.md` er skrevet. M5 er klar for uavhengig vurdering.
- **Sist gjort:** SMP på x86-64 og AArch64: per-CPU-tilstand og køer, AP-oppstart (INIT/SIPI og PSCI), vekter med stride-scheduling, TLB-shootdown med IPI/SGI og kvittering, `SYS_WAIT`/`SYS_WAKE` med `WaitTable` og `wake_pending`, og testene `qemu:smp`, `qemu:smp-stress` (4 vCPU-er, 3 ventere + 1 vekker, 200 runder), `qemu:tlb` og `qemu:futex`. AArch64 AP-timeren startes lazily fra idle-løypa når en SMP-test ber om den, og `qemu:prio` teller preemptede skiver (D78–D79). `cargo xtask check` er grønn. Full QEMU-suite under TCG: 44/44 på x86-64 og 46/46 på AArch64.
- **Neste steg:** Vente på uavhengig vurdering (Varde) av M5 med karakterer. Etter karakterer og merge/tag `m5`: skrive `docs/milestones/m6.md` og starte M6 (Hearth og brukerrom). Ingen Varde-avhengighet i koden (D67).
- **Blokkert:** Venter på Varde for uavhengig vurdering. Ellers ingenting. KVM på denne verten er langsommere enn TCG; bruk `TINDR_ACCEL=tcg` (D77).
