STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk er startet på gren `milestone-10` fra `m9` (milepælsplan i `docs/milestones/m10.md`). M9 er lukket og tagget `m9` lokalt (runde 4: T1–T5 = 5; full suite x86-64 55/55, AArch64 57/57 PASS). M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`, `m8`, `m9` tagget lokalt.
- **Oppgave:** M10 T7 gylne skjermbildetester på x86-64 og AArch64.
- **Sist gjort:** M10 T6 HiDPI-skalering ferdig (D101): `Style::scaled`, `Path::scaled`, `Image::scaled` og `hidpi::Scale` (1x–8x) for font, vektorer, bilder og compositor-lag med nærmeste-nabo-pikselblokker; fem nye `hidpi`-vertstester pluss én i `zelqa-png` og én i `zelqa-font`. `gfx`-scenen bruker `Scale::image` og tegner «HiDPI 2×» med 2x-stil; gylne bilder oppdatert, `gfx` PASS x86-64 8.71 s / AArch64 11.66 s; `cargo xtask check` OK.
- **Neste steg:** Fullfør M10 T7 (gylne skjermbildetester) og T8 (bildetid-benchmark og terskel), deretter M11→M22 i rekkefølge. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
