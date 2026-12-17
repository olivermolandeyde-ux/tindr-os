STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M7 Drivere, PCIe og virtio er implementert på grenen `milestone-7` (pushet til origin): T1–T12 ferdige, full suite 53/55 grønn, `cargo xtask check` OK; uavhengige vurderinger er ført inn i `docs/reports/m7.md`; T12-dokumentasjonen er ryddet til én konsistent tilstand. M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg og PR/MR for M7 venter til M7-lukking og Olivers godkjenning; deretter M8→M22 og Varde.
- **Oppgave:** M7 T12 er ferdig: rapporten er konsistent, STATE/journal oppdatert og funn fra tredje uavhengige vurdering (T1–T11 = 5) ført inn; T12-dokumentene er ryddet etter funnet.
- **Sist gjort:** M7 T1–T11 ferdig og verifisert på x86-64 og AArch64: felles `userland/virtio-pci`, ekte PCI INTx via IOAPIC (x86-64) og GIC SPI/_PRT (AArch64), PCI interrupt-disable av, input/alle drivere blokkerer i `recv` på IRQ-gate, blokk bruker siste sektor med vertstest av forespørselskjeden, Hearth matcher både transitional og moderne virtio-id-er. Målrettede drivertester og `devices` PASS på begge arkitekturer; full suite x86-64 53/53 og AArch64 55/55 med EXIT:0; `cargo xtask check` = `check: OK`.
- **Neste steg:** Merge/tagg `m7` og PR når Oliver ber om det, deretter M8→M22 og Varde (uten å lese `secrets`-mappen i Varde).
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77).
