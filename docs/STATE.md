STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M2 Minne og avbrudd er ferdig: alle 13 oppgaver krysset av, `just ci` grønn (36 QEMU-kjøringer på begge arkitekturer, 170 vertstester), rapport med karakterer i `docs/reports/m2.md` (alle 5 eller 6). Merges til `main` og tagges `m2`.
- **Oppgave:** M3 Weaves og syscalls (se `docs/milestones/m3.md` når den er skrevet).
- **Sist gjort:** Uavhengig gjennomgang av M2. Alle oppgaver minst 5. Bevisst sabotasje (allokator, heap, W^X, unntak, tidtaker, oppstartssøyle/logo) ble fanget. Følg i M3: ikke bake `timer: failed` inn i ARM64 `screen-log`-gullbildet (gi kjernen et device tree uten UART); unngå hardkodede QEMU-MMIO-vinduer i `EXTRA_DEVICE`.
- **Neste steg:** Lag gren `milestone-3` fra `main`, skriv M3-planen og start med høy halvdel, brukermodus og Weaves.
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md). ARM64 kjører under TCG (tall merkes «estimert»).
