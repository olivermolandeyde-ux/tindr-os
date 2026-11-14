<!-- SPDX-License-Identifier: Apache-2.0 -->
<!-- Reference copy of ~/tindr-tts-os/LICENSING.md (2026-11-12). Deferred idea, not a milestone. -->
# Lisensoversikt

Dette er en praktisk oversikt, ikke juridisk rådgivning.

## Dette repoet

`libtts` (C) og Rust-innpakningen er **GPL-3.0-or-later** fordi de lenker
eller kaller eSpeak NG. `tts_cli` er også GPL-3.0-or-later.

## eSpeak NG

- Lisens: **GPL-3.0-or-later**
- Brukes som TTS-motor i første fase.
- Kan kjøres som et eget brukerlandsprogram.
- Skal ikke lenkes inn i en Apache-2.0 Siri-prosess eller i kjernen.

## Tindr OS

- Tindr OS er **Apache-2.0**.
- TTS skal derfor kjøre som en separat **GPL-3.0-or-later** `ttsd`-prosess.
- Siri og resten av OS-et kan være Apache-2.0 og bruke IPC mot `ttsd`.
- En prosessgrense gjør lisensforholdet tydeligere enn statisk eller
  dynamisk linking av GPL-kode inn i Apache-kode.
- Prosessgrensen fjerner likevel ikke GPL-forpliktelsene for `ttsd` og
  eSpeak når de distribueres i OS-bildet. Da må kildekode, lisensnotiser
  og eventuelle endringer gjøres tilgjengelig etter GPL. Dette er en
  bevisst pris ved å ta TTS inn i OS-et.

## Piper

- Den aktive Piper-utgaven er `OHF-Voice/piper1-gpl`.
- Motoren er **GPL-3.0-or-later**.
- Piper bruker eSpeak NG til fonemisering, så GPL gjelder også den veien.
- Eldre `rhasspy/piper` var MIT, men utviklingen er flyttet. Ikke bruk den
  gamle lisensen som grunnlag for den aktive utgaven.
- Stemmemodeller har egne `MODEL_CARD`-lisenser. Piper gir ingen egen
  lisens til stemmemodellene.
- Om en trent stemme er et avledet verk av treningsdataene, er et eget
  rettslig spørsmål. Avklar dette før distribusjon.

## ONNX Runtime

- Lisens: **MIT**.
- Skal bygges og kjøres i **brukerland**, ikke i kjernen.
- Porting til et eget OS er et stort prosjekt og bør vente til prosesser,
  filsystem og lydtjeneste virker.

## Stemmedata

- Oliver-opptaket er personlige biometriske data.
- Skal ikke commits til git, særlig ikke fordi Tindr-web har en offentlig
  GitHub-kopi.
- Skal ikke logges eller sendes til nett.
- Skal bare være tilgjengelig for eieren og den lokale TTS-tjenesten.

## Hvis Tindr OS må være helt permissivt

Da kan ikke eSpeak NG eller den aktive Piper-motoren inngå i den
Apache-2.0-distribusjonen uten videre. Alternativene er:

1. en permissiv TTS-motor uten GPL-komponenter
2. en separat GPL-prosess som distribueres ved siden av OS-et, med egne
   lisensvilkår
3. juridisk vurdering av en konkret distribusjonsmodell

Dette er ikke juridisk rådgivning.
