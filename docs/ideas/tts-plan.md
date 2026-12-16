<!-- SPDX-License-Identifier: Apache-2.0 -->
<!-- Reference copy of ~/zelqa-tts-os/FOR_CLAUDE.md (2026-11-12). Deferred idea, not a milestone. -->
# TTS-integrasjon for et Rust-basert flerbruker-OS – utsatt idé

> **Status per 12. november 2026: UTSATT IDÉ, IKKE MILEPÆL.**
> ZELQA OS er på M3. Plattformen mangler fortsatt libc/C-ABI, filsystem,
> IPC, lyd, init/tjenestestyring og brukere. Dette dokumentet er en plan
> for senere, ikke en bestilling.
>
> Første mulige leveranse er `tts_cli` som lager **én norsk WAV-fil**.
> `ttsd`, IPC, kvoter, cache per bruker og flerbruker kommer først når
> plattformen faktisk har disse tingene. Ikke gjør TTS til en milepæl som
> skal tvinge fram libc.

Dette dokumentet er en arbeidsinstruks til den som bygger operativsystemet
(for eksempel Claude). Målet er å integrere en offline TTS-tjeneste i et
egenutviklet, flerbruker Rust-OS med egen kernel, uten Mac, Python, MLX,
Cloudflare eller andre skytjenester.

## Status for forutsetninger (M3)

| Forutsetning | Status i ZELQA OS |
|---|---|
| Brukerområde med C-ABI/libc | Nei. Tre syscalls: `write`, `yield`, `exit`; ingen libc |
| IPC | Nei |
| Lyd-API | Nei, ingen lyddriver |
| Init/tjenestestyring | Nei |
| Brukere, hjemmemapper og filsystem | Nei |
| Egen TTS-tjeneste | Planlagt, ikke bygget |
| GPL-`ttsd` ved siden av Apache-OS | Bevisst valg, se lisensavsnittet |
| Offentlig git-historikk | `zelqa-os` er privat; `zelqa-web` har offentlig kopi |
| M4–M22 | Ikke sjekket her; `AGENTS.md` er kilde til sannhet |

**Ikke start implementeringen før minst libc/C-ABI og filsystem finnes.**
Hvis de ikke finnes i M4–M22, skal TTS fortsatt bare være en utsatt idé.

## Overordnet krav

TTS skal være en **innebygd brukerlandstjeneste**, ikke kode i kjernen.

Kjernen skal bare levere:

- prosesser/tråder og scheduling
- minne og adresserom
- IPC
- filsystem
- lyddriver
- bruker-ID og tilgangskontroll

TTS-motoren, stemmedata og Siri-logikken skal kjøre i brukerland.

## Hvorfor ikke i kjernen

- Nevrale modeller og store datastrukturer i ring 0 gir stor sikkerhets- og
  stabilitetsrisiko.
- En TTS-feil skal ikke kunne krasje hele OS-et.
- Modellen må kunne oppdateres uten å bygge ny kernel.
- Flerbruker isolasjon, kvoter og rettigheter er enklere i brukerland.
- eSpeak NG bruker libc, filer og dynamisk minne; det passer ikke i en
  minimalistisk kernel.

## Libc er en plattformforutsetning, ikke en TTS-oppgave

eSpeak NG trenger en libc med blant annet fil-I/O, minneallokering og
vanlige C-funksjoner. Å porte en libc til ZELQA er et større prosjekt enn
selve TTS-en. Derfor:

- Ikke porter libc **fordi** du vil ha TTS.
- Ikke skjul en manglende libc bak en TTS-milepæl.
- Vent til plattformen har en libc som eSpeak kan bygges mot.
- Hvis ZELQA aldri får libc, må TTS vente eller en helt annen motor
  vurderes. Det er ikke en liten erstatning.

## Første fase: eSpeak NG

Førsteversjonen skal bruke `libtts.a` og eSpeak NG.

Kilder:

- `include/tts.h` – C-API
- `src/tts.c` – wrapper rundt eSpeak NG
- `src/tts_cli.c` – testprogram
- `rust/` – Rust-innpakning

### Forutsetninger

1. OS-et har et brukerland med C-ABI.
2. Det finnes en libc eller tilsvarende runtime som eSpeak NG kan bygges mot.
3. eSpeak NG kan bygges for målarkitekturen (x86_64 eller ARM).
4. `espeak-ng-data` er tilgjengelig i filsystemet.
5. Det finnes en lydvei fra brukerland til høyttaler.

Punkt 1–4 er nok til å lage en WAV-fil. Punkt 5 trengs først når lyden skal
spilles av. Hvis punkt 1–3 ikke er oppfylt, må dere **stoppe og rapportere**.
Ikke lat som at TTS er integrert. Da må eSpeak NG porteres, eller en annen
motor velges.

### Minimal første leveranse (Fase A)

Når libc og filsystem finnes, er første mål bare dette:

1. Bygg eSpeak NG og `libtts.a` for målet.
2. Kjør `tts_cli` med norsk tekst og skriv en WAV-fil.
3. Verifiser at filen har riktig format og hørbar tale.

Ikke bygg `ttsd`, IPC, kvoter, cache eller flerbrukerstøtte i denne fasen.
Det er senere arbeid og skal ikke blokkere den første, enkle leveransen.

## Anbefalt arkitektur

## Anbefalt arkitektur

```text
+---------------------------+
| Siri / brukerapplikasjon  |
| (én prosess per sesjon)   |
+-------------+-------------+
              |
              | lokal IPC (Unix-socket eller OS-ets IPC)
              v
+---------------------------+
| ttsd                      |
| - eSpeak NG               |
| - stemmevalg              |
| - kø                     |
| - tekstlengde/rate limits |
+-------------+-------------+
              |
              | PCM: mono, s16, 22050 Hz
              v
+---------------------------+
| lydtjeneste / mixer       |
| - per sesjon              |
| - volum og ruting         |
+---------------------------+
```

Ikke lenk `libtts`, eSpeak NG eller Rust-innpakningen direkte inn i en
Apache-2.0-lisensiert Siri-prosess. eSpeak NG er GPL-3.0-or-later, og
`libtts` er også GPL-3.0-or-later. Da må hele den linkede binæren være
GPL-kompatibel.

Bruk i stedet en separat `ttsd`-prosess med GPL-3.0-or-later. Siri kan være
Apache-2.0 og snakke med `ttsd` over OS-ets IPC. Prosessgrensen er viktig
for lisensen, og den gir også bedre isolasjon og kvoter i et flerbruker-OS.

## Rust-API

`rust/src/lib.rs` gir:

```rust
let mut tts = Tts::new(Some("/usr/share/tts/espeak-ng-data"), Some("nb"))?;
tts.set_rate(175)?;
let audio = tts.speak("Hei, jeg er Siri.")?;
```

Viktig:

- `Tts` er ikke `Send` eller `Sync`.
- Bruk én instans per prosess/arbeidstråd.
- `speak` er blokkerende.
- Ikke kall fra interrupt context eller kjernekode.
- PCM-en er mono, 16-bit signed, vanligvis 22050 Hz.
- Rust-innpakningen er GPL-3.0-or-later fordi den lenker `libtts`/eSpeak.
  Bruk den i den GPL-licensierte `ttsd`-prosessen, ikke i Apache-2.0 Siri.

## Oppgaver for OS-byggeren

Fase A er første leveranse. Fase B–D skal ikke planlegges som del av M3;
de kommer etter at plattformen har IPC, lydtjeneste og brukere.

### Fase A – 1. Bygg eSpeak NG for målet

- Bygg eSpeak NG som et statisk eller dynamisk bibliotek for x86_64/ARM.
- Bruk OS-ets libc/ABI. Hvis eSpeak må patches for OS-et, dokumenter det.
- Legg `espeak-ng-data` på en kjent, skrivebeskyttet plass:
  `/usr/share/tts/espeak-ng-data` eller OS-ets tilsvarende.
- Bygg `libtts.a` med riktig `CC`, `CFLAGS` og `ESPEAK_LIBS`.
- Kjør `tts_cli` på målet og verifiser at det lages gyldig WAV/PCM.

### Fase B – 2. Implementer lydveien

- `tts_speak` returnerer PCM i minnet.
- Send PCM til OS-ets lydtjeneste, ikke direkte til hardware fra ttsd.
- Håndter:
  - 22050 Hz mono → enhetens format/sample rate
  - volum
  - buffer underrun
  - avbrutt tale
  - samtidige brukere
- Ikke blokker hele OS-et mens TTS genererer lyd.

### Fase C – 3. Lag tjenesten (senere)

- `ttsd` starter etter filsystem og lydtjeneste, før Siri-sesjoner.
- Én TTS-instans per prosess; eSpeak har global tilstand.
- Seriell kø per bruker; ikke én global kø som kan blokkere alle.
- Maks tekstlengde: 10 000 tegn (C-API), men Siri bør bruke kortere.
- Rate limit per bruker.
- Ingen tekstlogging som standard; personvern i flerbruker-OS.

### Fase C – 4. IPC og tilgangskontroll (senere)

- Bruk OS-ets peer credentials (UID/GID) eller tilsvarende.
- Ikke bruk en global API-nøkkel i en verdenslesbar fil.
- Hver bruker skal bare kunne bruke egne stemmer og egne cache-oppføringer.
- Systemstemmer kan være read-only og deles.
- Valider alle stemmenavn mot en whitelist; ikke ta imot filstier fra
  brukeren.
- Avvis ugyldig UTF-8 og NUL-tegn.

### Fase D – 5. Flerbruker og personvern (senere)

- Skill cache per bruker; ikke del syntetisert lyd eller tekst mellom brukere.
- Ikke logg tekst, mindre det er eksplisitt slått på av brukeren.
- Sett minne- og CPU-kvoter per tjeneste/bruker.
- En bruker skal ikke kunne få en annen brukers stemmeprofil.
- Hvis hver bruker skal ha egen klonet stemme, må modellene ligge i
  brukerens hjemmemappe og trenes separat.
- Stemmefiler skal aldri inn i git; sørg for `.gitignore` før første
  commit, siden ZELQA-web har en offentlig GitHub-kopi.

### Fase C/D – 6. Oppstart og systemfiler (senere)

Foreslått layout:

```text
/usr/lib/libtts.a
/usr/include/tts.h
/usr/bin/tts_cli
/usr/share/tts/espeak-ng-data/
/usr/share/tts/voices/            # systemstemmer, read-only
/var/lib/tts/                     # tjenestedata
/home/<bruker>/.local/share/tts/  # personlige stemmer
```

- `ttsd` bør startes av OS-ets init/service-manager.
- Ikke start før lydtjenesten er klar.
- Ikke krev root etter oppstart; dropp privilegier.
- Dokumenter hvordan tjenesten stoppes/restartes.

### Fase A – 7. Tester for første leveranse

Følgende må testes når `tts_cli` kan bygges:

- Syntese av norsk tekst på målarkitekturen.
- Gyldig PCM/WAV og riktig sample rate.
- Ingen nettverksavhengighet.
- Minnefrigjøring etter mange kall (ingen lekkasje).

### Senere tester (Fase B–D)

Først når tjenesten, IPC, lyd og brukere finnes:

- TTS krasjer ikke kjernen ved feil.
- To brukere kan bruke TTS samtidig uten å høre hverandre.
- Uautorisert bruker får avslag.
- For lang tekst avvises.
- Ugyldig UTF-8 avvises.
- TTS kan avbrytes uten å henge lydtjenesten.

## Eierens stemme

Eieren har gitt denne referansen. Lydfilene ligger **utenfor** dette
repoet, i den private mappen `~/zelqa-tts-voice-private/`:

```text
~/zelqa-tts-voice-private/oliver_full.wav            91,6 sek, 24 kHz mono
~/zelqa-tts-voice-private/oliver_reference_21s.wav   21,2 sek, 24 kHz mono
```

Dette er **ikke** en eSpeak-stemme. Ikke legg den i `espeak-ng-data` og ikke
prøv å få eSpeak til å lese den som en stemmeprofil. eSpeak er regelbasert
og kan ikke klone en vilkårlig WAV-fil.

Originalopptaket er AAC i en WAV-container, altså **komprimert med tap**.
Det er greit som referanse for zero-shot, men ikke som treningsdata for en
Piper-stemme. Nye opptak til trening må være tapsfri PCM-WAV eller FLAC.

De eksisterende filene er 24 kHz for Chatterbox-referansen. Piper trenes
vanligvis på **22,05 kHz**, så treningsdata må resamples til 22,05 kHz før
trening. Ikke oppsample det tapsbehandlede originalopptaket og kall det
treningsdata; kvaliteten blir ikke bedre av det.

Stemmen kan senere brukes til:

- zero-shot Chatterbox/XTTS på en kompatibilitetsruntime (tungt)
- trening av en Piper-stemme (krever 30–60 minutter mer lyd)
- RVC/voice conversion (krever trening og runtime)

93 sekunder er nok til å teste zero-shot, men ikke nok til en god trent
Piper-stemme. Ikke lov eieren at originalopptakets nøyaktige tonefall
gjengis ordrett; en TTS genererer nye ytringer.

Stemmefilene skal **aldri** committes til git. De ligger ikke i denne
repo-mappen, og `.gitignore` skal hindre `*.wav`, `*.flac`, `*.m4a` og
lignende. ZELQA-web har en offentlig GitHub-kopi, så en feilcommit vil
eksponere biometriske data.

Se `VOICE_README.md` for detaljer og personvernkrav.

## Fase 2: naturlig stemme

eSpeak NG er førsteversjon. For en mer naturlig norsk stemme:

- **Piper** er GPL-3.0-or-later i den aktive utgaven
  (`OHF-Voice/piper1-gpl`). Eldre `rhasspy/piper` var MIT, men utviklingen
  er flyttet. Piper bruker eSpeak NG til fonemer, så GPL følger med.
- Piper-stemmemodeller har egne lisenser. Avklar rettighetene til både
  motoren og den trente stemmen før distribusjon.
- Piper krever ONNX Runtime eller en tilsvarende inferensmotor. ONNX
  Runtime er MIT, men det skal bygges og kjøres i **brukerland**, ikke i
  kjernen.
- Å porte ONNX Runtime er et eget, stort prosjekt. Det hører hjemme etter
  at OS-et har prosesser, filsystem og lydtjeneste. Ikke start med dette
  før eSpeak virker ende-til-ende.
- Piper er ikke zero-shot: egen stemme må trenes.
- 93 sekunder er for lite for en god Piper-stemme. Sikt på 30–60 minutter
  eller mer med ren, tapsfri tale.
- Ikke prøv å kjøre Chatterbox/PyTorch/MLX i denne kjernen. Det er ikke
  realistisk uten et stort runtime-prosjekt.

## Lisens

- eSpeak NG: **GPL-3.0-or-later**.
- `libtts` og Rust-innpakningen: **GPL-3.0-or-later**, fordi de lenker
  eSpeak.
- ZELQA OS: **Apache-2.0**. Ikke lenk TTS-biblioteket inn i Apache-2.0
  Siri eller kjernen. Kjør `ttsd` som en separat GPL-prosess og bruk IPC.
- Piper: **GPL-3.0-or-later** for motoren; stemmemodeller har egne
  lisenser.
- ONNX Runtime: MIT, men bare aktuelt i brukerland senere.

### GPL har en pris også med prosessgrense

Prosessgrensen holder Apache-2.0-koden i Siri og kjernen separat. Men når
`ttsd` og eSpeak NG distribueres som en del av OS-bildet, må GPL-3.0
oppfylles for dem:

- kildekoden til `ttsd` og eSpeak NG må være tilgjengelig
- lisens- og opphavsrettsnotiser må følge med
- endringer i GPL-koden må dokumenteres og deles etter GPL
- en skriftlig tilbudsløsning kan være aktuelt, men må vurderes konkret

Dette er en bevisst pris, ikke bare en formalitet. Ta vare på kildekoden og
en kilde-pakke sammen med OS-bildet. Prosessgrensen fjerner ikke
GPL-forpliktelsene for de GPL-licensierte binærene.

Hvis ZELQA OS må være helt Apache-2.0/permissivt, må dere velge en annen
motor eller få lisensen vurdert før distribusjon. Dette er ikke juridisk
rådgivning.

## Hva du skal spørre eieren om før du koder

1. Har OS-et allerede et brukerland med C-ABI/libc?
2. Hvilken IPC bruker OS-et?
3. Hvilken lyd-API finnes?
4. Hvordan startes systemtjenester?
5. Hvordan skilles brukere og hjemmemapper?
6. Skal TTS være en separat tjeneste eller et bibliotek i Siri?
7. Er det akseptabelt at `ttsd` er GPL-3.0-or-later, mens OS/Siri er
   Apache-2.0? Hvis ikke, må vi velge en permissiv motor.
8. Har OS-et en offentlig git-historikk der stemmefiler kan bli eksponert?

## Akseptansekriterier

### Fase A – første leveranse

- `tts_cli` lager hørbar norsk tale som WAV-fil på mål-OS-et.
- TTS ligger i brukerland, ikke i kjernen.
- Ingen Mac/Cloudflare/Python-avhengighet.
- Ingen `ttsd`, IPC, kvoter eller flerbrukerkrav i denne fasen.
- Bygg og test er dokumentert.

### Fase B–D – senere

- Rust-API-et kan kalles fra den GPL-licensierte `ttsd`-prosessen, ikke
  direkte fra Apache-2.0 Siri.
- Lydavspilling virker via OS-ets lydtjeneste.
- Flerbrukerisolasjon og avvisning av uautoriserte kall er implementert.
- Oppstart, feilsøking og GPL-kildepakke er dokumentert.
