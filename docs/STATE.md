STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M4 Tasks, Gates, Ledger og Registry. Uavhengig vurdering etter tre runder: 5/6 på `78367d8`, så D11 er innfridd. To feil fra den runden er rettet på `milestone-4`. Ikke flettet, ikke tagget. M0–M3 er fortsatt grønne.
- **Oppgave:** Oliver fletter og tagger M4. Neste milepæl er M5 (SMP og scheduler).
- **Sist gjort:** Et kall merkes på selve meldingen, så avbrytelse ikke sletter en annen melding som har gjenbrukt plassen. Avslutning og drap avbryter et utestående kall og slipper referansen, også når svaret ikke lot seg kopiere. `qemu:drop` dekker avslutning etter `ERR_FAULT`.
- **Neste steg:** Fletting og tagging av M4, deretter M5.
- **Blokkert:** Ingenting i koden. Varde brukes ikke. Bakgrunnsbilde og nettleser-fasit er avgjort i D67.
