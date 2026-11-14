<!-- SPDX-License-Identifier: Apache-2.0 -->
<!-- Reference copy of ~/tindr-tts-os/TTS_DEFERRED.md (2026-11-12). Deferred idea, not a milestone. -->
# TTS – utsatt idé, ikke milepæl

**Status:** 12. november 2026, Tindr OS M3.

TTS skal **ikke** bygges nå. Dette er en utsatt idé som kan legges ved
assistenten i Tindr-repoet. Det er ikke en milepæl og skal ikke styre
M4–M22.

## Hvorfor ikke nå

Tindr OS M3 har:

- tre syscalls: `write`, `yield`, `exit`
- ingen libc eller C-ABI i brukerland
- intet filsystem
- ingen IPC
- ingen lyddriver
- ingen init eller tjenestestyring
- ingen brukere eller hjemmemapper

M4–M22 er ikke vurdert her; `AGENTS.md` er kilde til sannhet for hvilke
milepæler som faktisk gir filsystem, IPC og lyd.

eSpeak NG trenger libc, filer og dynamisk minne. Å porte libc er et større
prosjekt enn TTS-en. TTS skal ikke brukes som påskudd for å presse fram en
libc.

## Første mulige leveranse

Når libc og filsystem finnes:

1. Bygg eSpeak NG og `libtts.a` for målet.
2. Kjør `tts_cli` med norsk tekst.
3. Skriv én WAV-fil og verifiser at den er hørbar.

Ikke bygg `ttsd`, IPC, kvoter, cache eller flerbrukerstøtte i denne fasen.

## Senere

`ttsd` som egen GPL-prosess, IPC, lydmiksing, per-bruker-kvoter og
flerbrukerisolering kommer først når plattformen har:

- filsystem
- IPC
- lydtjeneste
- init/tjenestestyring
- brukere

## Lisens

eSpeak NG og `ttsd` er GPL-3.0-or-later. Prosessgrensen holder
Apache-2.0-koden i Siri og kjernen separat, men når TTS distribueres i
OS-bildet, må GPL-forpliktelsene for `ttsd` og eSpeak oppfylles:
kildekode, lisensnotiser og eventuell endringsdokumentasjon.

Dette er en bevisst pris, ikke bare en formalitet. Ikke juridisk rådgivning.

## Repo-hygiene

- Kopier bare de navngitte `.md`-filene til Tindr-repoet.
- Kopier aldri hele `tindr-tts-os`-mappen.
- Legg aldri `*.wav`, `*.flac`, `*.mp3` eller `*.m4a` i repoet.
- Legg aldri Mac-bygg som `libtts.a`, `tts_cli`, `stage/` eller
  `rust/target/` i repoet.
- Sjekk `git status` før commit og etterpå.
- Stemmeopptakene ligger i `~/tindr-tts-voice-private/`, ikke i repoet.

## Videre dokumentasjon

- `FOR_CLAUDE.md` – full plan og forutsetninger
- `VOICE_README.md` – stemmereferanse og personvern (ingen lydfiler)
- `LICENSING.md` – lisensoversikt
