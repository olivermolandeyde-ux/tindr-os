STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk, M11 UI-toolkit og M12 Skrivebord og apper på gren `milestone-10` fra `m9`. M9 er lukket og tagget `m9` lokalt (runde 4: T1–T5 = 5; full suite x86-64 55/55, AArch64 57/57 PASS). M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`, `m8`, `m9` tagget lokalt.
- **Oppgave:** M10 audit-rettet, M11 og M12 T1–T10 implementert og testet; rapporter skrevet i `docs/reports/m10.md`–`m12.md`. Uavhengig vurdering av M10–M12 og full QEMU-suite på begge arkitekturer gjenstår før tagger.
- **Sist gjort:** M12: ny `no_std`-kasse `zelqa-desktop` med vindusbehandler, arbeidsflater, kommandopalett, varsler, innstillinger og sju apper; `test=desktop` tegner scenen og skriver a11y- og UI-skriptlinjer som xtask sammenlikner med verten; gullbilder for begge arkitekturer. `zelqa-desktop` 6/6 vertstester; `cargo xtask check` OK; `desktop` PASS x86-64 6.43 s / AArch64 10.53 s. M11: `zelqa-ui` 11 tester, `ui` PASS x86-64 6.81 s / AArch64 10.79 s. M10 audit-retting målrettet PASS (`driver-input` 17.46 / 20.58 s, `gfx-bench` 31.46 / 30.34 s).
- **Neste steg:** Få uavhengig vurdering av M10–M12, kjør full QEMU-suite på begge arkitekturer, lukk og tagg M10–M12, og fortsett M13 nettverk → M22. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
