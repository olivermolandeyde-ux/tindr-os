STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0–M14 er lukket; M10 Grafikk, M11 UI-toolkit, M12 Skrivebord og apper, M13 Nettverk og M14 App-modell og sikkerhet er tagget lokalt (`m10`–`m14`) på gren `milestone-10` fra `m9`. M14 er uavhengig vurdert i to runder; runde 2 på `5552202` ga **alle tolv oppgavene ≥ 5** (D11 innfridd). Ren fullsuite på `78791d7` er grønn: **142/142 QEMU-tester PASS** (x86-64 70/70, AArch64 72/72, 0 FAIL).
- **Oppgave:** M15 Systembilde og oppdatering pågår (T1–T4 ferdig): skrivebeskyttet systemvolum, A/B-oppdatering med automatisk tilbakefall, gjenopprettingsmodus og installasjonsprogram.
- **Sist gjort:** M15 T4: skrivebeskyttet virtuell `/system` i kjernen fra en validert ZELSYS1-slot (D121): lesing av versjon, valgt slot og filer, kataloglisting og stat; alle muterende kall mot `/system` avvises med `ERR_DENIED`, også via filgrants og hjelpere. Ny QEMU-test `system-test` med 3-filers bilde i slot B: PASS x86-64 (19,11 s) og AArch64 (20,15 s); `unix`-regresjon x86-64 PASS. M15 T1–T3: `zelqa-update` med ZELSYS1, A/B-lager og tilstandsmaskin, 27 host-tester.
- **Neste steg:** M15 T5: virtio-blk-driver og `userland/installer` for A/B-disk og installasjon/oppdatering via `zelqa-update`; først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
