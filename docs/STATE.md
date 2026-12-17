STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M7 Drivere, PCIe og virtio er ferdig og uavhengig vurdert til 5 (D11 innfridd), tagget `m7` lokalt og pushet på grenen `milestone-7` (full suite 53/55 grønn). M8 ZelqaFS er startet på grenen `milestone-8`; planen står i `docs/milestones/m8.md`. M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg og PR/MR for M7 venter til M7-lukking og Olivers godkjenning; deretter M8→M22 og Varde.
- **Oppgave:** M8 T1 `zelqa-fs`-grunnmur: blokk-trait, CRC32, superblokkkopier og blokk-cache med host-tester (4/4).
- **Sist gjort:** M7 lukket med full suite 53/55 grønn og uavhengig vurdering 5 på alle 12 oppgaver. M8 startet: `crates/zelqa-fs` med `BlockDevice`, CRC32, `Superblock` (to kopier, generationsnummer, CRC) og `BlockCache`; `cargo test -p zelqa-fs` og `cargo xtask check` grønne.
- **Neste steg:** M8 T2 COW-blokklager med 50 simulerte strømbrudd, deretter inoder/kataloger/fil-API (T3), snapshots (T4), GPT (T5), FAT (T6), VFS/syscalls (T7–T9), QEMU-tester (T10), rapport og vurdering (T11). Deretter M9→M22 og Varde (uten å lese `secrets`-mappen i Varde).
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77).
