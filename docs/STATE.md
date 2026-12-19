STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0–M14 er lukket; M10 Grafikk, M11 UI-toolkit, M12 Skrivebord og apper, M13 Nettverk og M14 App-modell og sikkerhet er tagget lokalt (`m10`–`m14`) på gren `milestone-10` fra `m9`. M14 er uavhengig vurdert i to runder; runde 2 på `5552202` ga **alle tolv oppgavene ≥ 5** (D11 innfridd). Ren fullsuite på `78791d7` er grønn: **142/142 QEMU-tester PASS** (x86-64 70/70, AArch64 72/72, 0 FAIL).
- **Oppgave:** M15 Systembilde og oppdatering pågår (T1–T3 ferdig): skrivebeskyttet systemvolum, A/B-oppdatering med automatisk tilbakefall, gjenopprettingsmodus og installasjonsprogram.
- **Sist gjort:** M15 T2–T3 i `crates/zelqa-update`: A/B-metadata i to CRC-beskyttede 512-byte sektor-kopier med generasjon og atomisk commit (D120), og tilstandsmaskin med `begin_update`, `on_boot`, `confirm`, begrenset antall startforsøk og automatisk tilbakefall/gjenoppretting. 14 nye host-tester (torn skriving, feil hash, utløpte forsøk, bekreftelse, gjentatte oppdaterings-/tilbakerullsykluser); `cargo test -p zelqa-update` 27/27 og clippy `-D warnings` grønn. M15 T1: ZELSYS1 (D119) med 13 tester.
- **Neste steg:** M15 T4: skrivebeskyttet `/system` i kjernen fra valgt ZELSYS1-slot; deretter T5 virtio-blk og installasjonsprogram; først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
