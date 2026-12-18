STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M10 Grafikk, M11 UI-toolkit og M12 Skrivebord og apper på gren `milestone-10` fra `m9`. M9 er lukket og tagget `m9` lokalt (runde 4: T1–T5 = 5; full suite x86-64 55/55, AArch64 57/57 PASS). M0–M8 er lukket; M6–M8 uavhengig vurdert til 5. M0–M5 tagget `m0`, `m0.1`, `m1`, `m2`, `m3`, `m4`; `m7`, `m8`, `m9` tagget lokalt.
- **Oppgave:** M10–M12 er implementert med rapporter, men ikke lukket: full QEMU-suite og uavhengig vurdering gjenstår. M13 nettverk er startet: T1–T4 (pakker, ARP, IPv4/IPv6, ICMP, UDP, DHCP, DNS) er implementert i `zelqa-net` med host-tester og fuzz.
- **Sist gjort:** M9-henget i `unix`-testen på pipeline er funnet og rettet (D104): to steg i samme pipeline kunne få samme Task-id når første steg avsluttet før neste ble startet; skallet matchet begge hendelsene til første pid og ventet evig. Rettet i `userland/shell`; `unix` PASS 4/4 x86-64 og 2/2 AArch64; `cargo xtask check` OK. Full x86-64-suite nådde 64 PASS uten FAIL før `unix`-henget; ny full suite gjenstår. `zelqa-net` T1–T6 del 1: 29/29 vertstester (TCP-motor og socket-tabell; syscalls/NIC-vei gjenstår). M12: `zelqa-desktop` 6/6; `desktop` PASS x86-64 6.43 s / AArch64 10.53 s. M11: `zelqa-ui` 11 tester, `ui` PASS 6.81 / 10.79 s.
- **Neste steg:** Fortsett M13 T6-syscalls/T7 NIC-vei → T12, kjør full QEMU-suite på begge arkitekturer og uavhengig vurdering, lukk og tagg M10–M13, og fortsett M14→M22. Først etter at M22 er tagget: Varde-frontend/UI/apper på Varde (kontrakt 0.8, V13, VTL 1.0).
- **Veikart:** Hele veien fra M0 til ZELQA 1.0 og etterpå står i `docs/roadmap.md`.
- **Blokkert:** Ingenting. KVM på denne verten er langsommere enn TCG; bruk `ZELQA_ACCEL=tcg` (D77). Aldri les eller klon Varde-repoets `secrets/`-mappe.
- M13 T5 TCP-motor med tilstandsmaskin, omsending, vinduer, out-of-order og stress på simulert lenke med tap er ferdig i `crates/zelqa-net/src/tcp.rs` med 7 tester (23/23 i kassen).
