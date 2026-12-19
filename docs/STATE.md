STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0–M14 er lukket; M10 Grafikk, M11 UI-toolkit, M12 Skrivebord og apper, M13 Nettverk og M14 App-modell og sikkerhet er tagget lokalt (`m10`–`m14`) på gren `milestone-10` fra `m9`. M14 er uavhengig vurdert i to runder; runde 2 på `5552202` ga **alle tolv oppgavene ≥ 5** (D11 innfridd). Ren fullsuite på `78791d7` er grønn: **142/142 QEMU-tester PASS** (x86-64 70/70, AArch64 72/72, 0 FAIL).
- **Oppgave:** M15 Systembilde og oppdatering pågår: skrivebeskyttet systemvolum, A/B-oppdatering med automatisk tilbakefall, gjenopprettingsmodus og installasjonsprogram. Planen i `docs/milestones/m15.md` har 12 oppgaver og D118; ingen oppgaver er startet ennå.
- **Sist gjort:** M14 T1–T12: `zelqa-package` (ZELQAPK1 + Ed25519), app-laster/sandkasse og `ObjectKind::File`-grants med gjenbruk av slott, kernel RNG (`SYS_RANDOM`, også brukt av `net-tls`), ASLR, W^X, SMEP/SMAP/PAN, `security`-rømningstester, syscall-fuzzer, 30-minutters soak (98 kjøringer, 393 176 kall, 0 drepte, ingen panikk/lekkasje), D108–D117, `docs/reports/m14.md` og tagg `m14`.
- **Neste steg:** Start M15 T1 (`crates/zelqa-update`: ZELSYS1-systembilde med hode, filtabell, SHA-256/CRC, tester og fuzz); først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
