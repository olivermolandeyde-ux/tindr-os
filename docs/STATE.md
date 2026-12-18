STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk er startet på gren `milestone-10` fra `m9` (milepælsplan i `docs/milestones/m10.md`). M9 er lukket og tagget `m9` lokalt (runde 4: T1–T5 = 5; full suite x86-64 55/55, AArch64 57/57 PASS). M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`, `m8`, `m9` tagget lokalt.
- **Oppgave:** M10 T6 HiDPI-skalering for font, vektorer og bilder.
- **Sist gjort:** M10 T5 norsk tastaturoppsett ferdig (D100): ny `zelqa-input`-kasse med evdev-koder, `Layout::Norwegian` (æ/ø/å på fysisk apostrophe/semicolon/leftbrace), Shift/Caps Lock/AltGr, kontrolltaster og tastaturblokk; fem vertstester inkl. 301 koder × 8 modifikasjonskombinasjoner. `virtio-input`-driveren oversetter gjennom `Keyboard` og verifiserer `a ø æ å Æ` pluss relativ musebevegelse; QMP-injeksjonen sender fysisk a, semicolon, apostrophe, bracket_left og Shift+apostrophe med 250 ms mellomrom. `driver-input` PASS x86-64 16.89 s / AArch64 20.70 s; `cargo xtask check` OK.
- **Neste steg:** Implementer M10 T6 HiDPI-skalering, deretter T7→T8 i rekkefølge. Deretter M11→M22 i rekkefølge. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
