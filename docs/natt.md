<!-- SPDX-License-Identifier: Apache-2.0 -->
# Kvelden og natta 23. desember

Til Oliver, når du skriver «NÅ». Nyeste nederst. Bare det som er testet, står som ferdig.

## Kvelden

- Blinkende skrivestrek, mellomrom, klikk og piltaster i editoren.
- Tre skriftfamilier: uten seriffer, med seriffer, fast bredde.
- Vinduer kan dras og står stille ellers. Det som kan klikkes, lyser opp.
- Skriving tegnes på 0,5 ms i stedet for 40 på 2560×1440.
- Dine nye ikoner og fem nye bakgrunner. Mye svakere skygge på tekst og dato.
- Kalkulatoren regner riktig. Filer virker med mus. Varsler forsvinner av seg selv.
- System viser ekte tall for prosessor og minne (hele systemet bruker rundt 46 MB).
- Fem ISO-er sendt. Den nyeste er `zelqa-arm-23des-kveld.iso`.
- Planen er lagt om: skrivebordet og appene skal over til Varde nå.

## Natta
- **Varde-apper virker i ZELQA.** Kalkulatoren i docken er skrevet i Varde og kjører som en egen
  prosess i et vindu. Testet i QEMU på ARM og x86, piksel for piksel. Går prosessen ned, lukkes
  vinduet og skrivebordet lever videre.
- Verten for Varde dekker alle visningstyper, klikk, skriving, rulling, dra og slipp,
  tegneflaten (`Lerret`) og filer. 22 tester med apper bygget av Varde-kompilatoren.
- Varde-økta har svart: de lager det vi mangler (flerlinjefelt og mapper først). Designkritikken
  deres ga 4 av 6, med ti punkter. Punkt 1–3 tas neste.
- Designkritikken: punkt 1–3 og 6–8 er gjort (vinduene er lettere å lese, «på» er honninggull,
  roligere skygge, større vindusknapper). Punkt 5, 9 og 10 gjenstår.
- Ny ARM-ISO: `zelqa-arm-23des-varde.iso` (før kritikk-rettelsene 6–8).
- Fra forrige vurdering (runde seks) er dette rettet, med prøver: markøren som forsvant når
  vinduet lå over dokken, taster til minimerte vinduer, fliser utenfor skjermen (nå to rader),
  synlig tastaturfokus i Nett, og tekst i kanten av en side som ble utelatt.
- Appene får nå Shift og Ctrl, og filene deres ligger på det ekte filsystemet (ikke prøvd i
  gjesten ennå; ingen app spør etter filer før Filer og Editor).
- Runde sju (Varde-appene) ga verten 2, utseende 4, tester 3. Alle alvorlige funn er rettet:
  appene er innesperret, kan ikke forfalske at de er slutt, kalkulatoren regner riktig, og
  QEMU-testen klikker inne i appen og åpner den på nytt. Ikke vurdert på nytt ennå.
- Hele QEMU-suiten: x86 116 av 116, ARM 118 av 119. Den ene (`display-restart`) var en for kort
  frist i kjernen; rettet.
- **Filer er nå en Varde-app** på ekte filer, innesperret til `/home`. Testet i QEMU på begge.
  Filene ligger på en ramdisk og forsvinner ved omstart.
- Vurdering åtte (Filer) ga verten 2, utseende 3, tester 2: datatap i Filer og et filsystem
  som aldri gjenbrukte blokker. Rettet: hver endring lagres med en gang, mislykket lagring
  lar det gamle stå, ZelqaFS rydder opp, og plantede feil fanges. Full `check` og
  filsystemtestene i QEMU er grønne. Vurdering ni kjører.
- Vurdering ni: 2, 3, 2. Rettet: en full `/home` kan tømmes, Filer viser fila ved siden av
  lista, dobbeltklikk sletter ikke, feil sier hva som er galt.
- **Hele QEMU-suiten på siste kode er grønn: x86 117 av 117, ARM 120 av 120.**
- Ny ARM-ISO: `zelqa-arm-23des-morgen.iso`.

- Vurdering ti og elleve: 4, 4, 4 begge ganger. Funnene fra elleve er rettet og prøvd
  (feil fil kunne få en annens tekst, lange svar ble kuttet, lange filnavn, 4K-vindu).
  Vurdering tolv kjører.
- Vurdering tolv: 4, 4, 3. Alt rettet: Filer skriver ikke over endringer gjort utenfra,
  feil sies på norsk, lista ser ut som en liste, og QEMU-testen bruker nå Filer på ordentlig
  (lage, skrive, lukke, åpne igjen, gi nytt navn, slette).
- Vurdering tretten: sikkerhet 3, utseende 5 (godkjent), tester 4. Feilene (tekst tapt ved
  rask skriving, to regnefeil i visningen, gamle filstørrelser) er rettet. Ny vurdering kjører.
- Vurdering fjorten: sikkerhet 5 (godkjent), tester 4. Ny prøve for at en app dør fant en
  ekte feil: lukkede apper ble liggende i minnet. Rettet. Ctrl+Shift+Escape tvinger en app
  til å avslutte.
- Hele QEMU-suiten etter kjernerettingen: x86 117 av 117, ARM 120 av 120.
- Varde fikk stor tekst, en tredje knappevariant og ikoner. Kalkulatoren har nå stort svar
  og egne farger på regnetegnene, og Filer har mappe- og filikoner.
- Vurdering femten: sikkerhet 5, tester 5. Begge godkjent.
- Vurdering seksten (utseende alene): 4. De tre viktigste funnene er rettet; ny vurdering kjører.
- Oliver: flate knapper uten glans, og ny kalkulator med runde taster. Gjort og testet.
- Oliver (formiddag): ny filbehandler med sidefelt, søk og kolonner, skriften Inter i
  appene, og mappene Nylige, Nedlastinger, Apper, Bilder og Foto.
- Vurdering atten (ny filbehandler): 3, 4, 3. Alle funnene er rettet og prøvd; ny vurdering kjører.
- Vurdering nitten: sikkerhet 5 (godkjent), utseende/bruk 4, tester 4. Funnene rettet; ny
  vurdering kjører.
- Vurdering tjueen: utseende 5, tester 5 — godkjent.
- Oliver: rulling med to fingre og Ctrl+Alt+piltaster for skrivebordene og oversikten.
- Olivers egne ikoner vises i filutforskeren, og det er tolv bakgrunner å velge mellom.
- Står igjen av bildene: musepekere, papirkurv, profilbilder og velkomstbildet.
- Oliver ønsker lyder (oppstart, ugyldig klikk, varsel, sletting): lages i kode, ikke bygd ennå.
- Språk og tastatur: fem tastaturoppsett (norsk, svensk, dansk, USA, Storbritannia) kan velges i
  Innstillinger. Valget følger økten og angre. Ikke vurdert av fersk underagent ennå.
- Oliver ga Innstillinger 2 i design. Tegnet om: grupperte kort, hake på det valgte,
  segmentvelgere og gruppert sidefelt. Ikke vurdert av fersk underagent ennå.
- Vurdering av papirkurv, skjerm, tall og hover (b04ba5d): 4, 4, 4 og 6, utseende 5.
  Funnene under 5 rettes nå.
- Vinduer fader inn (150 ms) når de åpnes, og bryteren «Animasjoner» slår det av. Et valg
  hovedchatten og jeg tok, så Oliver kan si nei. Selve faden i skjermtjenesten er ikke
  bevist av en QEMU-prøve, bare blandingen og vilkårene i enhetsprøven.
- Oliver ga Innstillinger 5 etter rettelsene.
- Døde taster på de nordiske oppsettene: é, ü, ñ, ê og resten. Ikke vurdert av fersk underagent.
- Filer og innstillinger overlever omstart på en datadisk merket for ZELQA (virtio, i QEMU).
- Oliver: ZELQA skal virke på alle Intel- og ARM-maskiner; første testmaskin HP zBook 8 G1i.
  Se `docs/target-hardware.md`.
- Styreflaten: driveren for I²C-HID er skrevet. ACPI-tabellene dine gir adressen (0x2C), og alt
  er prøvd på verten mot en etterlignet kontroller. Om den virker på HP-en vet vi først når du
  har prøvd (`docs/NEEDS-OLIVER.md`).
- Ryddet 40 GB gamle prøvedisker og byggfiler, disken var nesten full.
- Editor er skrevet om i Varde (`apps/editor`) og er nå den skrivebordet bruker. Den lagrer
  ekte filer mens du skriver og tar vare på forrige versjon før den endrer en fil (høyst 20
  versjoner og 128 kB). Markøren blinker også i Filer nå, det gjorde den ikke før. **Se på dette før byttet:** tidsreise i Editor blir til «Versjoner» inne i appen. Det
  er avtalt med hovedchatten, men endrer noe du kjenner.
- Hele QEMU-serien: 240 av 240 grønne på begge arkitekturer (før Editor ble koblet inn).
- Mindre strømbruk i ro: en ledig maskin sover nå mellom gangene den spør USB.
- Uløst, flyktig: markøren i Editor blinket én gang ikke tilbake etter at vinduet var flyttet
  (1 av 240 prøvekjøringer). Ikke gjenskapt etterpå.
- Bilder er skrevet om i Varde og viser ekte PNG- og JPEG-filer (den gamle viste innebygde eksempler). Uten filer sier den fra. Grense: 256 kB per bilde.

## Stå opp-oversikt (24. desember, om morgenen)

Gjort i natt, alt på grenen `claude/ui-grunnmur`:

- Styreflaten på HP-en: ny driver (I²C-HID). **Ikke prøvd på maskinen din** – det må du gjøre.
- Editor og Bilder er skrevet om i Varde og er dem skrivebordet bruker. Fem av åtte apper er nå
  Varde (Kalkulator, Filer, Innstillinger, Editor, Bilder).
- Ferske underagenter har gitt begge nye appene minst 5.
- En ledig maskin bruker mye mindre strøm (prøvd i QEMU).

Ikke gjort: Terminal, System og Nett er fortsatt Rust, og skrivebordet selv likeså. Språk, lyder,
Wi-Fi, Bluetooth, innlogging og av-knapp er ikke begynt på.

Uløst: markøren i Editor kom én gang ikke tilbake etter at vinduet var flyttet (1 av 240).

## 24. desember, formiddag (du er våken)

- Terminalen er nå i Varde og ser ut som en Linux-terminal: blå skrift, navn og sti i ledeteksten.
  Du kan flytte markøren i linjen, skrive flere kommandoer med `;` og `&&`, og bla med Page Up.
- Bilder er et galleri: mørkt rutenett med småbilder, album øverst og stort bilde når du klikker.
- Seks av åtte apper er nå Varde. System og Nett gjenstår, og skrivebordet selv.
- Ny streng karakter for terminalen og galleriet er bestilt, men ikke kommet ennå.
- System-appen (oppgavebehandleren) er nå i Varde: prosessor, minne, oppetid og alle prosesser.
  Sju av åtte apper er Varde; bare Nett gjenstår, og skrivebordet selv.
- Hele QEMU-settet etter kjerneendringen: 246 av 246 grønne.
- Kjent svakhet: ingen fil kan være større enn 256 kB ennå.
- Vurderinger: Bilder og terminalen er godkjent med 5 av fersk underagent, og System-designet
  har din 5.
- System-appen er nå også godkjent med 5 av fersk underagent. Alle de tre nye appene (Bilder,
  Terminal, System) har bestått.
- Rettet underveis: Tab nådde aldri appene i selve systemet. Ctrl+Tab bytter nå vindu.


## 25. desember, natt (du sover)

- Nettleseren: startside «Surfy» med logo, snarveier og nylig besøkte, bygget om etter dine
  karakterer. Ikke prøvd mot ekte nettsider.
- Surfy: egen søkemotor skrevet (henter, register, søkeside) og GitHub-jobb som installerer
  den. Den venter på at du legger inn hemmelighetene, se `deploy/surfy/LES-MEG.md`. Jeg har
  ikke logget inn på serveren og ikke åpnet `secrets/`.
- Nytt: nett over USB (CDC-ECM). QEMU får IP-adresse over USB-nettverkskort, med tastatur og
  mus samtidig, på begge prosessorer. Ikke prøvd på ekte adapter.
- Intel-nettverkskortet e1000e (det VMware gir) virker nå i vanlig oppstart. Nettleseren har
  hentet en side over både det og USB-kortet i QEMU. Ikke prøvd i VMware.
- Nettleseren har bestått fersk vurdering: design 5, funksjon 5, kode 5. Rettet underveis
  blant annet: mellomrom mellom lenker forsvant, klikk i adressefeltet markerte ikke adressen,
  adresser med æøå virket ikke, store forsider ble avvist.
- Filer kan nå være 2 MiB (før 256 kB), og `/home` er 4 MiB (før 1 MiB). En fil på 1,5 MB
  kommer uskadd gjennom en omstart. Større bilder krever at filsystemet bygges om.

## Etter brukerveiledningen (25. desember)

- Nett: «tilbake» og «frem» husker nå hvor langt ned på siden du var. Lenker begynner
  fortsatt øverst. Ny test, og en plantet feil fanges.
- En fersk underagent sikkerhetsgjennomgikk Surfy og nattens drivere. Rettet:
  - Surfy-jobben kjørte mot serveren din ved hver endring, og stolte blindt på den som
    svarte. Nå installerer den bare når du lager grenen `surfy-deploy`, og krever
    serverens fingeravtrykk (`SURFY_KNOWN_HOSTS`). Ikke trykk «Re-run» på den gamle
    kjøringen. Se `deploy/surfy/LES-MEG.md`.
  - Installasjonen stopper nå også hvis det finnes en bruker, gruppe, datamappe eller
    tjeneste ved navn `surfy` fra før. Den beholder forrige program hvis det nye ikke starter.
  - En server som aldri sluttet å sende, kunne henge nettinnhentingen. Adresser og
    `robots.txt`-regler har fått tak, så minnet ikke kan fylles.
  - e1000e: en ramme som ikke blir sendt, tar ikke lenger ned nettkortet.
- Ikke rettet ennå: USB-nettkortet slutter å virke til omstart etter én mislykket
  overføring; ett tregt nettsted forsinker hele Surfy-runden; søkesiden er vanlig HTTP.
- Høy kontrast: Innstillinger → Utseende → «Høy kontrast». Fikk 5 av 6 etter fire
  vurderinger. Terminalen og nettsider beholder egne farger.

Etter høy kontrast ble hele testsettet kjørt (254 av 254 besto) og et nytt HP-bilde bygget
og sendt: `zelqa-hp-25des-kontrast.zip`, fra 5fcef51. Ikke prøvd på ekte maskin.

Neste punkter i planen, engelsk språk og velkomstflyt, er ikke begynt. Engelsk berører
tekstene i alle apper og skrivebordet og er et stort arbeid.

Surfy: søket får nå sidene mens den første runden pågår (hver 50. side), så du slipper å
vente til alle nettstedene er lest.

USB-nettkortet: én mislykket overføring slo tidligere av kortet til omstart. Nå startes
endepunktet på nytt, og kortet gis først opp etter 20 feil på rad. Prøvd i QEMU med
plantede feil på begge arkitekturer, ikke på en ekte adapter.

**Til deg, Oliver:** hva skal tas av de to store UI-arbeidene som gjenstår, velkomstflyten
eller engelsk språk? Jeg og Varde-økta mener det valget er ditt.

## På HP-en (25. desember, ettermiddag)

- **Wi-Fi trinn 1 virker på ekte maskin:** `state 1 rev 00000460 radio 20112200` (radio av
  typen FM). Det gir ikke nett ennå.
- To feil funnet fra Olivers videoer og rettet: PCI-funksjoner over 0 ble aldri lest, og
  styreplatens kontroller hadde ingen adresse.
- Styreplaten: kontrolleren starter nå, men platen svarer ikke (`Bus(TimedOut)`). Mer
  logging lagt inn.
- HP-en har et kablet nettkort (`8086:57a1`). e1000e-driveren tar det nå; ikke prøvd.

- **Styreplaten på HP-en virker** (Olivers video, 25. desember 15:57): pekeren flytter seg,
  og han åpnet og lukket et program med den. Tre feil lå i veien: kontrolleren hadde ingen
  adresse, PCI-funksjoner over 0 ble ikke lest, og driveren ga opp for tidlig.

**Wi-Fi: Intels fastvare starter på HP-en** (25. desember, ettermiddag). Det gir ikke nett
ennå. Neste: ta imot meldingene fra fastvaren.

**Wi-Fi: vi hører kortet.** Fastvaren melder «alt i orden» (`0xCAFE`) på HP-en. Neste:
kommandokøen, så vi kan snakke tilbake.

## Mens Oliver var borte (25. desember, kveld)

- **Reproduserbare bygg:** samme kildekode gir nå byte for byte samme bilder, også fra en
  annen mappe, på begge arkitekturer. `cargo xtask repro` viser det. Underveis funnet og
  rettet: `cargo xtask image` virket ikke i et ferskt klonet repo.
- **Lyd:** oppstartslyd og varsellyd, volum i Innstillinger → Lyd. Testen
  `desktop-sound` tar opp lyden og sammenligner prøve for prøve. Virker bare med lydkort
  ZELQA kjenner (virtuelle maskiner), ikke HP-en ennå; siden sier det selv.
- **Funnet og rettet:** lyddriveren ga opp etter første lyd, og byggeskriptet fulgte ikke
  med på alle filer (en endring kunne bli stående ubygd).
- **Stresstest:** `cargo xtask endurance <timer>`. Én time på x86-64: 68 runder, 544 apper
  åpnet og avsluttet, ingen panikk, ingen tjeneste falt, minnet 95 MB hele veien. Åtte
  timer er ikke kjørt ennå.
- **Skjermleser:** appene kan beskrive det de viser. Meldingene til skrivebordet og selve
  API-et gjenstår.

## 25.–26. desember: det som er gjort

- **Lyd:** dine to lyder spilles ved oppstart og varsel; volum og av/på i Innstillinger → Lyd.
  Godkjent 5/5/5. Virker i virtuell maskin, ikke på HP-en.
- **Velkomsten:** tastatur, utseende, klokke, mus, volum og brukerbilde virker. Skjermene for
  språk, bruker, ZELQA-konto, innlogging og kamera er laget, men avslått (docs/STUBS.md).
- **Surfy:** nettsteder leses samtidig. Ikke installert på serveren.
- **Stresstest:** én time uten funn (544 apper). Åtte timer gjenstår.
- **Skjermleser:** appene kan beskrive det de viser. Selve API-et gjenstår.
- **Passord:** `crates/zelqa-user` (Argon2id) og passordfelt i verten er klare, ikke koblet inn.
- **Reproduserbare bygg:** samme kildekode gir samme bilder.
- **Funnet og rettet:** lydfilene dine lå ikke i git; byggeskriptet bygde ikke alle endringer;
  lyddriveren ga opp etter første lyd; «Angre» tok volumet.
- **Til deg:** bytt SSH-nøkkelen til Azure-serveren (den ligger ifølge hovedkvarteret i det
  offentlige Varde-repoet). Prøv gjerne wifi10 på HP-en.
- **Ytelse:** alle målinger er innenfor kravene. `bench` varsler likevel at minnebruken er
  høyere enn referansen fra 20. desember (43 MB mot 31 MB; grensen er 150 MB). Se
  `docs/decisions.md`: skal referansen heves, eller skal minnet ned først?
- **Minne:** det kjørende systemet brukte 93–95 MB; stresstesten feiler nå ved 150 MB.

# Natt til 29. desember

- Nett: faner, stoppknapp, spørsmål før utlogging, øyeblikkelig tilbake.
- Raskere henting: forbindelser brukes om igjen, og sider hentes pakket.
- TLS 1.2 for eldre tjenere.
- Det nettsteder lagrer, går ikke tapt når disken er full.
- CSS: motoren vet hva som er gyldig, og svarer sant på `@supports`.
- Linjehøyder og linjebryting følger skriftens egne mål. Ikoner fra ikonfonter vises.
- Oppsettet regner i 1/64 punkt. På 70 ekte sidemaler sto 48 % av elementene der Chromium har
  dem; nå 99 %. På alle 421 malene: 91 % før den nye HTML-leseren.
- Tabeller med felles kantlinjer etter standarden.
- Ny HTML-leser etter standarden: 1830 av 1831 offisielle prøver.
- Eldre sider i japanske, kinesiske, koreanske, russiske og andre tegnsett kan leses.
- Hele testsettet (133 på Intel, 135 på ARM) grønt på det som var klart ved midnatt.
- Alle 421 sidemalene: 93 % av elementene står rett, 329 sider er helt like Chromium.
- Lister der man kan velge flere, filfelt, ruby, laget fet skrift, bilder i `<object>`.
- Skript kan bygge innholdet i tomme rammer (`iframe` uten adresse), og det vises.
- Tilfeldige tabeller, rutenett, flyt og linjer måles mot Chromium. Av de vanskelige tilfellene
  er 3–4 % av tabellene og rutenettene fortsatt feil, 15 % av linjene og 20 % av flyten.
- Rutenett som deler spor med det utenfor (`subgrid`), tekst i spalter, og kanter som er presset inn
  eller står ut.
- Avsnitt som bare inneholder et hardt mellomrom, forsvant. Det er rettet; mange sider bruker dem.
- Valglister som skript fyller ut etter nummer, virker.
- Alle 421 sidemalene: 97,5 % av elementene står rett, 360 sider er helt like Chromium.
- Webkomponenter virker: stil, plasser og hendelser holdes innenfor hvert element.
- Skript ser siden slik den er lest så langt, som i andre nettlesere.
- Regulære uttrykk kan alle tegn i Unicode, og XPath er på plass.
- Tredje vurdering: sidene 5, koden 4. Alle ni funnene er rettet, og en fjerde bestilles.
- Hele testsettet i QEMU grønt på begge arkitekturer (40ee8e3).
- Ekte nettsider: NRK, Yr, Finn, React, Vue, MDN og Bootstrap ser ut som i Chromium. Dagbladet er lik
  til den venter på samtykke fra en adresse som er sperret her.
- XML og adresser leses etter standarden. Seks feil som ekte sider viste, er rettet.
- Skrifter som glir på alle akser, kniping mellom bokstaver, og ligaturer: ikonskrifter som Material Icons vises.
- `Intl` for 104 språk og alle tidssoner, store heltall av enhver lengde, `<picture>` og skarpe bilder.
- Fjerde vurdering: 4/4/4. Nesten alle 28 funnene er rettet: målinger i skript, `@import`, lag, felt som kontrolleres med en
  boble som sier hva som mangler, skrift fra høyre til venstre, finske datoer, `load` som venter på bildene.
- Kort med `subgrid`, som på Finn, er like Chromium. 256 oppsett med fasit ligger nå i repoet.
- Fart: Finn bilsøk sto stille i 8–10 s, nå under 4 s. YouTube bruker 18 % mindre tid.
