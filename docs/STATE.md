STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk er startet på gren `milestone-10` fra `m9` (milepælsplan i `docs/milestones/m10.md`). M9 er lukket og tagget `m9` lokalt (runde 4: T1–T5 = 5; full suite x86-64 55/55, AArch64 57/57 PASS). M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`, `m8`, `m9` tagget lokalt.
- **Oppgave:** M10 T5 norsk tastaturoppsett i driveren og brukerrommet.
- **Sist gjort:** M10 T4 compositor ferdig (D99): `zelqa-gfx::compositor` med `Layer` (posisjon, tetthet, synlighet), `DamageTracker` (klipping, sammenslåing, fullskjerm-fallback), `Vsync` (60 Hz-mål med coalescing og sene bilder) og `Compositor` (`composite`, `present`, `present_now`); `present_regions` kopierer bare skadde rektangler til framebuffer. Kjernen bruker compositoren for boot-animasjonen (vsync-port, tvunget sistebilde) og en-bildeskjermer (straks); `gfx`-scenen tegner et avrundet «lag · damage · vsync»-merke i et eget lag. 34 vertstester i `zelqa-gfx`; gylne bilder PASS `gfx` x86-64 9.22 s / AArch64 12.99 s og `boot-screen` x86-64 14.05 s / AArch64 17.89 s; `cargo xtask check` OK.
- **Neste steg:** Implementer M10 T5 norsk tastaturoppsett, deretter T6→T8 i rekkefølge. Deretter M11→M22 i rekkefølge. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
