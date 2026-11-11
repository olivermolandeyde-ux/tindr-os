STATUS: CONTINUE
<!-- SPDX-License-Identifier: Apache-2.0 -->

- **Milepæl:** M0 Grunnmur (åpnet igjen). Nytt krav fra Oliver: alle oppgaver må ha minst 5 (D11).
- **Oppgave:** Løft T2, T7 og T8 fra 4 til 5. Ikke start M1 før det er gjort og en ny uavhengig vurdering har gitt alle oppgaver 5 eller mer.
- **Sist gjort:** Uavhengig vurdering: T1 5, T2 4, T3 5, T4 5, T5 5, T6 5, T7 4, T8 4, T9 5, T10 5 (se `docs/reports/m0.md`). `just ci` er grønn. Merk: `main` og taggen `m0` ble pushet etter den gamle regelen rett før endringen; ikke slett eller flytt dem uten at Oliver sier ja (D11).
- **Neste steg (må fikses for å nå 5):**
  1. **T2 Verktøykjede:** Gjør KVM-tilgangen stabil uten nye `sudo`-kommandoer utenfor pakkeinstallasjon: dokumenter i toolchain.md og decisions at `usermod`/`setfacl` var et avvik fra «aldri sudo», og at `sg pulse-access` er eneste vei. La `just`-kommandoene selv oppdage manglende KVM og skrive en tydelig melding om `sg pulse-access` (i dag faller den bare stille til TCG). Legg til en sjekk i `just check` som viser hvilken verktøykjede/QEMU/firmware som faktisk brukes og at den matcher toolchain.md.
  2. **T7 QMP, PNG, gylne bilder:** Legg til en ekte QEMU-test med gyllent bilde allerede i M0, på begge arkitekturer: for eksempel en testapp som tegner et fast mønster selv via GOP (Graphics Output Protocol, egne strukturer fra spesifikasjonen) på en ren skjerm, uten firmware-tekst eller logo, og sammenlikner med `docs/golden/<arch>/<navn>.png`. Gjør «ikke tom skjerm»-sjekken strengere enn at firmware-logoen alene er nok. Utvid PNG-leseren eller dokumenter klart grensen (bare egne filer) med en test som viser at fremmede PNG-er avvises med tydelig feil.
  3. **T8 bench:** Bruk akseleratoren fra selve kjøringen (`Launch.accel` / `Outcome`) i merket «measured/estimert», ikke en ny `a.accel()` etter kjøringene, og feil hvis akseleratoren endrer seg mellom kjøringene. Legg til en enhetstest for merkingen.
  4. Ta samtidig med de små punktene under «Ting å rette senere» i rapporten (RSDP-lengde fra `Length`, hengtesten skal sjekke at prosessen er drept, æøå-sjekken skal se på rekkefølgen), så ingen andre karakterer synker.
  5. Kjør `sg pulse-access -c "just ci"`, oppdater rapporten, og få en ny uavhengig vurdering. Er alt ≥ 5: merge til `main` (uten force) og tagg (f.eks. `m0.1`, eller flytt `m0` bare hvis Oliver har sagt ja).
- **Blokkert:** Ingenting. Merk: på denne maskinen kjøres QEMU-kommandoer som `sg pulse-access -c "just ci"` for å få KVM (se docs/toolchain.md).
