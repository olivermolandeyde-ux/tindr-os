STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M4 Tasks, Gates, Ledger og Registry. Gjennomgangen av `ba1b236` (3/6) er rettet på `milestone-4`. Ikke flettet, ikke tagget. M0–M3 er fortsatt grønne.
- **Oppgave:** M4 skal vurderes på nytt. D11 krever 5 for å lukke. Neste milepæl er M5 når M4 er merget.
- **Sist gjort:** Brukerkopier feiler i stedet for å stanse kjernen. Overføring, kall/svar og objektlevetid er transaksjoner med referansetelling. Registering krever Grant. `mem_map` krever Read. AArch64-brukersider har nG. Vakt-siden sjekkes når feilen skjer, også under tomgangsstakken. `cargo xtask ci` exit 0: 78 QEMU-kjøringer (38 x86-64 + 40 AArch64) under TCG.
- **Neste steg:** Ny uavhengig vurdering av M4. Deretter M5 (SMP og scheduler).
- **Blokkert:** Ingenting i koden. Varde brukes ikke. Bakgrunnsbilde og nettleser-fasit er avgjort i D67.
