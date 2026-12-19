STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk, M11 UI-toolkit, M12 Skrivebord og apper og M13 Nettverk er lukket og tagget lokalt (`m10`, `m11`, `m12`, `m13`) på gren `milestone-10` fra `m9`. Fullsuite på `48d91a1` er grønn: x86-64 **64/64 PASS** og AArch64 **66/66 PASS** (`EXIT=0`). Uavhengig runde 2 på `e4b39e0` ga alle oppgaver ≥ 5 for M10–M13 (D11 innfridd). M9 er lukket og tagget `m9`. M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`–`m13` tagget lokalt.
- **Oppgave:** M14 App-modell og sikkerhet pågår (T1–T4 ferdige): app-pakker med manifest, sandkasse, filvelger som deler ut tilgang, signering, ASLR, W^X, SMEP/SMAP/PAN, syscall-fuzzer, rømningstester og 30 minutters fuzzing uten kjernepanikk.
- **Sist gjort:** M14 T1–T4: `zelqa-package` med ZELQAPK1-manifest og Ed25519 (19 host-tester), app-laster i kjernen (`SYS_APP_LIST/START/STOP`), Ledger-sandkasse fra manifestet, `SYS_FILE_PICK/REVOKE` med `ObjectKind::File` (eier, sti, rettigheter, utløp) og opprydding ved Task-exit. `app-test` grønn på x86-64 og AArch64; `cargo xtask check` grønn.
- **Neste steg:** M14 T5–T12: kernel RNG (`SYS_RANDOM`), ASLR, W^X, SMEP/SMAP/PAN, `security`, `userland/sysfuzz`/`syscall-fuzz`, 30-minutters soak, rapport/fullsuite/uavhengig vurdering og tagg `m14`. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
