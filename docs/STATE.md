STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M6 Hearth og brukerrom er ferdig og uavhengig vurdert til 5 (alle T1–T10 = 5, D11 innfridd). M7 Drivere, PCIe og virtio er ferdig og uavhengig vurdert til 5 (D11 innfridd), tagget `m7` lokalt og pushet på grenen `milestone-7` (full suite 53/55 grønn). M8 ZelqaFS er startet på grenen `milestone-8`; planen står i `docs/milestones/m8.md`. M0–M5 er tagget `m0`, `m0.1`, `m1`, `m2`, `m3` og `m4`. Fletting til `main`, tagg og PR/MR for M7 venter til M7-lukking og Olivers godkjenning; deretter M8→M22 og Varde.
- **Oppgave:** M8 T1–T6 ferdige i `zelqa-fs` (11 host-tester): blokk/CRC/superblokk/cache, COW-lager med 10 000 filer og 50 strømbrudd, inoder/kataloger/fil-API med UTF-8, snapshots/tilbakerulling, GPT-parser og FAT12/16/32-lesing.
- **Sist gjort:** M8 T1–T6: `crates/zelqa-fs` har `BlockDevice`, CRC32, `Superblock` med to kopier, `BlockCache`, COW-filsystem (`FileSystem::format/mount/write_file/read_file/create_dir/remove/list/stat/snapshot/rollback`), GPT-leser med CRC og FAT12/16/32-lesing. Host-tester: 10 000 filer, 50 simulerte strømbrudd, snapshot/tilbakerulling, UTF-8, GPT og FAT; 11/11 grønne.
- **Neste steg:** M8 T7–T9: VFS og filhåndtak i Ledger, syscalls for fil-API/snapshot/tilbakerulling, virtio-blk blokktjeneste; deretter QEMU-tester (T10), rapport og vurdering (T11). Deretter M9→M22 og Varde (uten å lese `secrets`-mappen i Varde).
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77).
