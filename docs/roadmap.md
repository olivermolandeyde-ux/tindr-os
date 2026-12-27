<!-- SPDX-License-Identifier: Apache-2.0 -->
# ZELQA – veikart

Dato: 2026-12-18. Dette er oversikten over hele veien fra tom mappe til ZELQA 1.0
og videre etterpå. Detaljplanen for hver milepæl ligger i `docs/milestones/mN.md`,
bevisene i `docs/reports/mN.md`, og den løpende statusen i `docs/STATE.md`.

## Hvordan vi måler fremdrift
- En milepæl er ferdig når alle oppgavene er avkrysset, `just ci` er grønn på
  x86-64 og AArch64, alle tidligere tester fortsatt er grønne, rapporten er
  skrevet, og en uavhengig vurdering gir alle oppgaver karakter 5 eller 6.
- «Ferdig» betyr bevist i QEMU på begge arkitekturer, aldri bare påstand.
- Tester svekkes aldri for å få grønt. Ingen `todo!()`, `unimplemented!()` eller
  hardkodede resultater i ferdig kode.
- Rekkefølgen følges. Varde, skrivebord og apper bygges først etter at M22 er
  tagget (D94).

## Faser og status

| Fase | Milepæler | Tema | Status |
|---|---|---|---|
| 1 | M0–M6 | Grunnmur, skjerm, minne, Tasks, SMP og brukerrom | Lukket (M0–M5 tagget `m0`–`m4`; M6 lukket) |
| 2 | M7–M9 | Drivere, ZelqaFS og Unix-lag med skall | Lukket (`m7`, `m8`, `m9` tagget lokalt) |
| 3 | M10–M12 | Grafikk, UI-toolkit og skrivebord med apper | Lukket (`m10`, `m11`, `m12` tagget lokalt) |
| 4 | M13–M15 | Nettverk, app-sikkerhet og oppdatering | M13 lukket (`m13`), M14 lukket (`m14`); M15 planlagt |
| 5 | M16–M18 | Ytelse, ekte maskinvare og lyd/media | Planlagt |
| 6 | M19–M21 | Kompatibilitet/SDK, ZELQA-opplevelsen og nettleser | Planlagt |
| 7 | M22 | ZELQA 1.0 | Planlagt |
| Etterpå | – | Varde-frontend, lokal assistent, TTS | Utsatt til M22 er tagget |

## Milepæler

### Fase 1 – Plattform (lukket)
- **M0 Grunnmur** – repo, verktøykjede, `just`, testkjører, dokumenter.
  Bevis: minimal UEFI-app skriver `ZELQA-TEST: PASS boot` i QEMU på begge
  arkitekturer. Status: lukket.
- **M1 Boot og skjerm** – UEFI-laster, seriell logg, skjermkonsoll med egen font,
  oppstarts- og panikkskjerm. Bevis: gylne skjermbilder med banner og
  «Blåbærsyltetøy æøå ÆØÅ». Status: lukket (`m1`).
- **M2 Minne og avbrudd** – fysisk allokator, kjerneheap, sidetabeller, APIC/GIC,
  timer. Bevis: allokator-, sidefeil- og timertester. Status: lukket (`m2`).
- **M3 Weaves og syscalls** – høy halvdel, brukermodus, preemptiv round-robin
  (10 ms), syscalls. Bevis: fire bruker-Weaves veksler; en krasj dør uten
  kjernepanikk. Status: lukket (`m3`).
- **M4 Tasks, Gates, Ledger og Registry** – adresserom, håndtak med rettigheter,
  meldinger og kall, overføring av håndtak, delt minne, ELF-lasting. Bevis:
  ping-pong mellom Tasks, nektet tilgang uten rettighet, IPC-benchmark. Status:
  lukket (`m4`).
- **M5 SMP og scheduler** – alle kjerner, køer per CPU, prioriteter, rettferdig
  fordeling, TLB-shootdown, futex-lignende venting. Bevis: stresstest med 4
  vCPU-er i 200 runder uten heng eller sult. Status: lukket.
- **M6 Hearth og brukerrom** – libc, Rust-runtime, allokator, Hearth med
  tjenestemanifester og omstart ved krasj, initrd, krasjrapporter. Bevis: et
  C-program og et Rust-program kjører; en drept tjeneste kommer opp igjen.
  Status: lukket.

### Fase 2 – Tjenester, lagring og Unix-lag (lukket)
- **M7 Drivere** – drivermodell, PCIe, virtio (blk, net, gpu, input), tastatur og
  mus. Bevis: lesing og skriving av blokker; en drept driver startes på nytt uten
  at systemet faller. Status: lukket (`m7`).
- **M8 ZelqaFS** – VFS, ZelqaFS, GPT, FAT-lesing, blokk-cache, fil-API. Bevis:
  10 000 filer; 50 simulerte strømbrudd midt i skriving gir alltid et konsistent
  filsystem; snapshot og tilbakerulling. Status: lukket (`m8`).
- **M9 Unix-lag og skall** – prosesser, rør, TTY, eget skall, egne
  kjerneverktøy, enkel teksteditor. Bevis: skript med 50+ kommandoer (nå 112) gir
  forventet utdata på begge arkitekturer. Status: lukket (`m9`).

### Fase 3 – Grafikk, UI og skrivebord (pågår)
- **M10 Grafikk** – vektorbibliotek (baner, kantutjevning, gradienter, skygger,
  blur), TrueType-rasterizer, PNG-dekoder, compositor med damage tracking og
  vsync, norsk tastaturoppsett, HiDPI. Bevis: gylne skjermbilder og
  bildetid-benchmark. Status: lukket (`m10`); fullsuite 64/64 x86-64 og 66/66
  AArch64, uavhengig runde 2 ga alle 5.
- **M11 UI-toolkit** – visninger, tilstand, layout, fjæranimasjoner, lys og mørk
  modus, tilgjengelighetstre, tastaturnavigasjon, komponentbibliotek. Bevis:
  gylne bilder per komponent i begge moduser og tester av tilgjengelighetstreet.
  Status: lukket (`m11`); layoutklemming og constraint-fuzz rettet, uavhengig
  runde 2 ga alle 5.
- **M12 Skrivebord og apper** – vindusbehandling (flytende og tiling,
  arbeidsflater), kommandopalett, varsler, innstillinger, filbehandler, terminal,
  teksteditor, bildeviser, systemmonitor, kalkulator. Bevis: UI-skript per app som
  sender input og sjekker tilgjengelighetstre og skjermbilde. Fasit for utseende
  og oppførsel: `design/reference/zelqa-os-elfanto.html` (D54), inkludert Metal
  Honey. Status: lukket (`m12`); pekerinndata, ekte bilder, monitorprøver og
  rammesjekksum per app rettet, uavhengig runde 2 ga alle 5.

### Fase 4 – Nettverk, sikkerhet og oppdatering (M13 lukket, M14–M15 planlagt)
- **M13 Nettverk** – egen TCP/IP-stakk (IPv4, IPv6, UDP, TCP, DHCP, DNS),
  sockets, TLS 1.3, HTTP-klient. Bevis: DHCP, DNS og HTTP mot en testserver på
  verten; TCP-stresstest. Status: lukket (`m13`); Ledger-socket-håndtak,
  NIC-eierkontroll, FIN/RST-rydding og `http::Client` rettet, uavhengig runde
  2 ga alle 5.
- **M14 App-modell og sikkerhet** – app-pakker med manifest, sandkasse,
  filvelger som deler ut tilgang, signering, ASLR, W^X, SMEP/SMAP/PAN,
  syscall-fuzzer. Bevis: rømningstester; 30 minutter fuzzing uten kjernepanikk.
  Status: planlagt.
- **M15 Systembilde og oppdatering** – skrivebeskyttet systemvolum,
  A/B-oppdatering med automatisk tilbakerulling, gjenopprettingsmodus,
  installasjonsprogram. Bevis: en ødelagt oppdatering ender i forrige versjon uten
  hjelp. Status: planlagt (plan i `docs/milestones/m15.md`).

### Fase 5 – Ytelse, maskinvare og media (planlagt)
- **M16 Ytelse** – profilering og optimalisering til alle ti løftene i
  `AGENTS.md` del 7 er innfridd; tickless kjerne. Bevis: `just bench` innfrir
  løftene; over 10 % regresjon feiler `just ci`. Status: planlagt (plan i `docs/milestones/m16.md`).
- **M17 Ekte maskinvare** – xHCI med USB-tastatur, -mus og -lagring, NVMe, AHCI,
  e1000e, HD Audio (alle testet mot QEMU-enheter), ACPI med AML-tolk,
  oppstartsbilder for HP-PC-en og VMware Fusion. Bevis: QEMU-test per driver;
  sjekkliste til Oliver. Status: planlagt.
- **M18 Lyd og media** – lydtjeneste med miksing og lav forsinkelse, WAV, JPEG.
  Bevis: lyd tatt opp fra QEMU matcher forventet signal. Status: planlagt.

### Fase 6 – Økosystem og opplevelse (planlagt)
- **M19 Kompatibilitet og SDK** – POSIX-lag nok til å portere åpen programvare,
  egen WASM/WASI-motor, SDK, app-mal, utviklerdokumentasjon. Bevis:
  WASM-spesifikasjonstestene passerer; tre porterte programmer kjører. Status:
  planlagt.
- **M20 ZELQA-opplevelsen** – øyeblikkelig systemsøk, tidsreise for filer, angre
  overalt, utklippshistorikk, full øktgjenoppretting etter omstart, innsyn i hva
  hver app har tilgang til, innebygd backup. Bevis: UI-skript per funksjon.
  Status: planlagt.
- **M21 Nettleser** – egen motor for HTML og CSS (subset), bilder, lenker, skjema;
  JavaScript-tolk som strekkmål. Bevis: testsider gjengis likt gylne bilder.
  Status: planlagt.

### Fase 7 – ZELQA 1.0 (planlagt)
- **M22 ZELQA 1.0** – skjermleser-API, høy kontrast, norsk og engelsk,
  velkomstflyt, brukerdokumentasjon, reproduserbare bygg, oppstartsbilder for
  begge arkitekturer. Bevis: hele `just ci` pluss 8 timers stresstest i
  bakgrunnen uten panikk eller minnelekkasje. Status: planlagt.

## Løftene og hvor de bevises
| Løfte (`AGENTS.md` del 7) | Hovedmilepæler |
|---|---|
| 1. Kald oppstart under 3 s | M1, M16, M22 |
| 2. Tomt skrivebord under 150 MB | M16, M22 |
| 3. Kjerneapper viser første bilde under 100 ms | M10, M12, M16 |
| 4. 60 bilder/s, 99 % under 16,6 ms | M10 (T4, T8), M16 |
| 5. Systemsøk under 50 ms med 100 000 filer | M8, M16, M20 |
| 6. Krasj i driver, tjeneste eller app tar aldri ned systemet | M6, M7, M14, M22 |
| 7. Strømbrudd ødelegger aldri filsystemet; atomiske oppdateringer | M8, M15 |
| 8. Alle apper sandkasset som standard | M4, M14 |
| 9. Ingen telemetri, reklame eller kontotvang; avinstallering etterlater null filer | M14, M20, M22 |
| 10. Ingen størrelsesgrense på systembildet (endret 2026-12-27) | M15, M16, M22 |

## Etter ZELQA 1.0
- **Automatisk oppdatering og kontoer:** valgfri HTTPS-oppdateringstjeneste og
  pålogging, utsatt til etter M22 (`docs/ideas/updates-and-accounts-deferred.md`).
  Azure-serveren kan brukes da; ZELQA skal fortsatt virke uten nett og konto.
- **Varde-frontend:** UI-verktøy, skrivebord og alle apper skrives på nytt i
  Varde (kontrakt 0.8, V13, VTL 1.0) når M22 er tagget (D94).
- **Lokal assistent:** on-device modell for spørsmål og hjelp; utsatt idé, ingen
  design valgt ennå (`docs/decisions.md`).
- **Tekst til tale:** utsatt idé ved siden av assistenten
  (`docs/ideas/tts-deferred.md`).
