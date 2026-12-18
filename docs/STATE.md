STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk er startet på gren `milestone-10` fra `m9` (milepælsplan i `docs/milestones/m10.md`). M9 er lukket og tagget `m9` lokalt (runde 4: T1–T5 = 5; full suite x86-64 55/55, AArch64 57/57 PASS). M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`, `m8`, `m9` tagget lokalt.
- **Oppgave:** M10 T4 compositor med damage tracking, lag og vsync.
- **Sist gjort:** M10 T3 PNG-dekoder ferdig (D98): ny `no_std`-kasse `zelqa-png` med egen zlib/deflate-leser (lagrede, faste og dynamiske Huffman-blokker), CRC-32, Adler-32, alle fem radfiltre, alle PNG-fargetyper og bitdybder, palett og tRNS, Adam7 og tydelige feilkoder; ni vertstester i `zelqa-png` (inkl. 4000 fuzz-mutasjoner og ekte dynamiske Huffman-fixtures), 64×64 demo-PNG `assets/png/zelqa-demo.png` dekodet og tegnet i `gfx`-scenen; gylne bilder PASS x86-64 (10.00 s) og AArch64 (12.66 s); `cargo xtask check` OK.
- **Neste steg:** Implementer M10 T4 compositor, deretter T5→T8 i rekkefølge. Deretter M11→M22 i rekkefølge. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
