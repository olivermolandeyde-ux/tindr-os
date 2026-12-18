STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk er startet på gren `milestone-10` fra `m9` (milepælsplan i `docs/milestones/m10.md`). M9 er lukket og tagget `m9` lokalt (runde 4: T1–T5 = 5; full suite x86-64 55/55, AArch64 57/57 PASS). M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`, `m8`, `m9` tagget lokalt.
- **Oppgave:** M10 ferdig (T1–T8); neste er uavhengig vurdering/rettinger og M11 UI-toolkit.
- **Sist gjort:** M10 T7 gylne skjermbildetester og T8 bildetid-benchmark ferdig (D102). Alle gylne QEMU-tester kjører på begge arkitekturer og sammenliknes eksakt; ny xtask-test `golden_tests_cover_both_arches_with_exact_policy` låser 0-toleranse og begge arkitekturfiler. `test=gfx-bench` måler hele showcase-rammen (varm opp + 3 rammer) og skriver `ZELQA-METRIC gfx_frame_us`; `gfx-bench` PASS x86-64 30.18 s (snitt 4 170 636 µs) / AArch64 27.98 s (snitt 2 891 000 µs). `just bench` kjører `gfx-bench` tre ganger per arkitektur med median og grense 6 000 000 / 4 500 000 µs under TCG (100 000 / 150 000 µs med maskinvare): PASS, median 4 038 621 µs x86-64 / 2 954 471 µs AArch64; `cargo xtask check` OK.
- **Neste steg:** Skriv M10-rapport og få uavhengig vurdering (D11: alt under 5 fikses), deretter M11 UI-toolkit og M12→M22 i rekkefølge. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
