STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M5 SMP og scheduler. Uavhengig vurdering av `19322e7` var 3/6. Rettelsene ligger på `milestone-5` og er ikke flettet.
- **Oppgave:** Ingen åpen oppgave i M5. T1–T7 er krysset av. Adresserom og TLB-skyting er per CPU (D78).
- **Sist gjort:** Hver CPU laster sitt eget adresserom. Avmapping skyter ned de andre CPU-ene som har rommet. `cargo xtask ci` er grønn: 92 kjøringer (45 x86-64 + 47 AArch64), TCG.
- **Neste steg:** Ny uavhengig vurdering. M5 lukkes ikke før karakteren er minst 5 (D11).
- **Blokkert:** Ingenting. Varde brukes ikke.
