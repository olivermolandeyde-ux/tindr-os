STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0–M14 er lukket; M10 Grafikk, M11 UI-toolkit, M12 Skrivebord og apper, M13 Nettverk og M14 App-modell og sikkerhet er tagget lokalt (`m10`–`m14`) på gren `milestone-10` fra `m9`. M14 er uavhengig vurdert i to runder; runde 2 på `5552202` ga **alle tolv oppgavene ≥ 5** (D11 innfridd). Ren fullsuite på `78791d7` er grønn: **142/142 QEMU-tester PASS** (x86-64 70/70, AArch64 72/72, 0 FAIL).
- **Oppgave:** M15 Systembilde og oppdatering pågår (T1–T5 ferdig): skrivebeskyttet systemvolum, A/B-oppdatering med automatisk tilbakefall, gjenopprettingsmodus og installasjonsprogram.
- **Sist gjort:** M15 T5: A/B-diskoppsett i `zelqa-update::disk` (4 KiB hode med metadata, to 32 MiB slots; D122), felles virtio-blk-blokkode i `userland/virtio-blk/disk.rs` og A/B-operasjoner i `userland/virtio-blk/ab.rs` brukt av både driveren og nye `userland/installer`. Installerer formaterer fersk disk, legger versjon 1.0.0 i slot A og oppdaterer til 2.0.0 i slot B med verifisering av SHA-256 og metadata. Ny QEMU-test `install-test`: PASS x86-64 (16,02 s) og AArch64 (19,78 s); `driver-block` x86-64 PASS. Host-testene i `zelqa-update` 28/28.
- **Neste steg:** M15 T6: oppstartsvalg og bekreftelse i kjernen/Hearth (forsøksteller, gyldig slot, bekreftelse og automatisk tilbakefall); først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
