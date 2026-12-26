<!-- SPDX-License-Identifier: Apache-2.0 -->
# Wi-Fi på HP-en (Intel BE201, PCI 8086:7740)

Kortet styres etter det Intels driver i Linux viser (`drivers/net/wireless/intel/iwlwifi`,
lest ved a79543c). Se `docs/decisions.md` for reglene.

## Størrelse

Hele driveren er omtrent 188 000 linjer. Det vi trenger er en liten del av den: PCIe-delen
(omtrent 16 000 linjer), fastvaregrensesnittet (omtrent 9 000) og kommandoene for dagens
kort (`mld`, omtrent 29 000). I tillegg kommer tilkobling og WPA2/WPA3 (krypto fra
reviderte bibliotek, aldri egen).

## Trinn

1. Finne kortet og lese hvilken utgave det er (`CSR_HW_REV`, `CSR_HW_RF_ID`), vist på
   skjermen.
2. Lese fastvarefilen og laste den inn i kortet, til kortet svarer «i live».
3. Søke etter nettverk og vise navnene under Innstillinger → Wi-Fi.
4. Koble til et nettverk med passord.
5. Sende og motta rammer gjennom ZELQAs nettstakk.

## Det som er annerledes med dette arbeidet

- QEMU har ikke noe slikt kort. Hvert trinn må prøves på HP-en din: du skriver bildet til
  pinnen, starter, og sender bilde av det skjermen sier.
- Kortet trenger Intels fastvare (`iwlwifi-bz-b0-fm-c0-*.ucode` eller en nær utgave, hvilken
  viser trinn 1). Den er Intels egen fil og skal føres i `docs/third-party.md`.
- Det er mange runder med prøving. Ikke regn med nett i løpet av én natt.

## Hvor langt (25. desember)

- Trinn 1 og 2 virker på Olivers HP: `rev 461 radio 20112200`, deretter
  `alive 1 causes 00000003 loader 00000001`. Fastvaren kjører.
- `received 00000000`: fastvarens første melding ble ikke talt opp ennå. Det er det
  første å få til i trinn 3.

Trinn 3 i mindre biter:

1. Ta imot meldingene fra fastvaren (køen for mottak).
2. Sende kommandoer til den (kommandokøen).
3. Laste `pnvm`-filen og kjøre oppstartskommandoene.
4. Søke etter nettverk og vise navnene.

### Det Intels driver gjør etter «i live» (lest i `mld/fw.c`)

1. Leser meldingen «i live» (status `0xCAFE`, og kortets «SKU»).
2. Laster `pnvm`-filen som passer SKU-en.
3. Sender `INIT_EXTENDED_CFG` og `PHY_CONFIG` og venter på «ferdig satt opp».
4. Sender en rekke oppsettskommandoer (antenner, strøm, mottakskøer, søk).
5. Først da kan det søkes etter nettverk.

Punkt 3 krever kommandokøen, som ikke er skrevet ennå.

### Trinn 3, bit 1 virker (25. desember, kveld, wifi8)

Meldinger fra kortet på HP-en: `00/01` «i live» med status `0xCAFE` (152 byte), `00/b1`
(20 byte) og `09/ff` (12 byte). Den ekstra nullstillingen i `probe` (wifi7) stoppet
fastvaren og er tatt bort.

### Kommandokøen (25. desember, kveld, wifi9 – ikke prøvd på HP-en ennå)

Driveren sender én ufarlig kommando (`ECHO`) etter «i live» og skriver
`iwlwifi: echo answered 1` hvis svaret kommer. En vurderer har sammenlignet ringen med
Linux og fant ingen feil. Fastvaren kan overse kommandoer før resten av oppsettet er
gjort, så `0` betyr ikke sikkert at ringen er feil; `causes`-tallet på samme linje viser
om fastvaren meldte en feil. Kommandosiden gjenbrukes: før to kommandoer kan være ute
samtidig, må hver plass få sin egen buffer.

### Oppsettet etter «i live» (25. desember, kveld, wifi10 – ikke prøvd på HP-en ennå)

Ekkoet er tatt bort: Intels driver sender det ikke. Driveren gjør nå det Intels driver
gjør: legger inn PNVM-dataene som ligger **inni** `.ucode`-fila (brikker nyere enn AX210
bruker ikke den løse `.pnvm`-fila), ringer på, venter på kvittering, sender
`INIT_EXTENDED_CFG` og `PHY_CONFIGURATION` og venter på «ferdig satt opp». Feiltallet
skrives etter hvert steg, og stopper fastvaren, leses feiltabellene dens. For en PC-
produsent med eget «SKU» henter Intels driver dataene fra UEFI først; det gjør vi ikke
ennå.

### Trinn 3, bit 2 og 3 virker (26. desember, wifi11, på Olivers HP)

Med avbrudd som egne meldinger (`UREG_CHICK` bit 25), slik Intels driver kjører denne
familien, går hele oppsettet: `extra data given, taken 1 1`, `set up 1`. Meldingene var
`00/01`, `00/b1`, `09/ff`, `0c/fe` (ekstradata tatt imot), `02/ff`, `02/03`, `01/6a` (svar på de to
kommandoene) og `00/04` (ferdig satt opp). Bit 25 i årsakene står på hele veien og er ikke
en feil på denne familien; det var den wifi10 ga opp på. Kommandokøen virker altså også.
**Neste:** kommandoene før søk, selve søket, og navnene på nettverkene.

### Søket virker (26. desember, wifi12, på Olivers HP)

Etter «ferdig satt opp» sender driveren åtte kommandoer, én om gangen, og venter på svar på
hver: land (`01/c8`, svaret sier hvilke kanaler som er lov), antenner (`01/98`), Bluetooth
(`01/9b`), klokke (`02/01`), søkeoppsett (`01/0c`), strøm (`01/77`, aldri i dvale), stasjon
(`03/08`) og lenke (`03/09`). Så kommer søkeordren (`01/0d`, utgave 18, 1948 byte). Søket er
**passivt**: kortet lytter bare, og sender ingenting. Navnene leses fra rammene i `00/c1`
(`air.rs`), og `00/0f` sier at søket er ferdig. Plassene i alle ordrene er målt mot
strukturene i Intels filer med et eget lite C-program. 6 GHz søkes det ikke på ennå.

Loggen: `ready: country, channels`, `scan taken, through, whole, frames, senders`, og én
linje per nettverk: `net -045 dBm channel 006 lock 3 Navn` (lås: 0 åpen, 1 WEP, 2 WPA,
3 WPA2, 4 WPA2/3, 5 WPA3, 6 bedrift). Svarer ikke kortet på en ordre, står det `no answer
to` med gruppe og nummer.

**Resultat på HP-en:** alle åtte ordrene fikk svar, landet er `00` (verden) med 41 kanaler,
og søket gikk helt gjennom: 10 rammer fra 8 sendere, seks nett med navn på 2,4 og 5 GHz,
det sterkeste på -48 dBm. **Neste:** lista på Wi-Fi-siden, så tilkobling med passord.

### Tilkobling (26. desember, wifi13 – ikke prøvd på HP-en ennå)

Rekkefølgen, som i Intels driver: kanal (`01/08`), lenken på (`03/09`), nettet som motpart
(`03/0a`), farter (`05/0f`), to køer (`05/17`), «bli på kanalen» (`03/05`), «det er meg», «slipp
meg inn», så nummeret vårt til motpart, farter, stasjon (`03/08`) og lenke. Deretter blir de enige om
nøkler (`zelqa-wpa`), nøklene gis til kortet (`05/18`), og kjernen får nettet (`net_open`).

- Bare WPA2 med passord og AES, 20 MHz og de gamle fartene (opptil 54 Mbit/s). Åpne nett,
  WPA3, bredere kanaler og høyere fart er ikke skrevet.
- Mens den er koblet til, søkes det ikke etter andre nett.
- Etter hvert forsøk startes kortet på nytt. Minnet det bruker, røres ikke før det er nullstilt:
  det legges ut i en annen del. Kortet nullstilles bare én gang per start (wifi7).
- En gammel kryptert ramme som sendes på nytt, tas ikke imot: tellerne må stige.
- Passordet lagres ikke: det må skrives på nytt etter omstart.
- Forklaringen står på Wi-Fi-siden under «Vis detaljer».

**wifi13 på HP-en:** kortet startet, men siden sto på «Leter etter nettverk …». Driveren tok
antallet byte som `send` gir tilbake, for en feil, og stoppet etter første bit av lista.
Rettet i wifi14. Ny QEMU-test `wifi-page`: driveren later som den har et kort, og hele veien
driver → skrivebord → side → passord tilbake prøves. Med feilen lagt inn igjen feiler testen.

**wifi14 på HP-en:** nettene kommer opp på siden. Etter et forsøk på å koble til kom kortet
ikke i gang igjen («Wi-Fi-kortet startet ikke»), og hvorfor forsøket feilet, vet vi ikke:
forklaringen ble borte med det. I wifi15:

- Kortet stoppes som i Intels driver før det startes igjen: fastvaren spørres først, så forlater
  kortet bussen, nullstilles og tas tilbake (`stop`). Det prøves tre ganger.
- Køene telles videre forbi enden av ringen, som kortet venter. Før gikk telleren til null
  etter 128 rammer.
- «Bli på kanalen» bes det ikke om på nytt mens det er nok igjen av forrige.
- Landet fastvaren hører av nettene rundt (`00/c9`), gis tilbake, så reglene for landet gjelder.
- Siden sier tydelig fra når det ikke gikk, og forklaringen overlever omstarten av kortet.

### Kort nummer to: Intel 9560 (`8086:31dc`, Gemini Lake)

I en Linux-PC Oliver har tilgang til (26. desember). 9000-familien: eldre måte å starte på (ikke
«context info»), fastvare `iwlwifi-9000-pu-b0-jf-b0-46.ucode`, eldre utgaver av ordrene (`mvm/`).
`air.rs`, `zelqa-wpa`, `talk.rs` og siden kan brukes som de er. Tas når BE201 kobler til.

**wifi16 på HP-en:** kortet startet ikke i det hele tatt etter omstart. Trolig hang det fra
forsøket med wifi14: en omstart tar ikke strømmen fra et kort som er bygd inn. I wifi17 kan
kjernen nullstille en PCI-enhet for driveren som har den (`SYS_DEV_RESET`: FLR, ellers via D3), og
driveren gjør det når kortet ikke starter: først som før, så to ganger etter full nullstilling,
så med den andre måten å signalisere på. Prøvd i QEMU på NVMe-disken. «Vis detaljer» finnes nå også
når kortet ikke starter.

**wifi17 på HP-en:** kortet starter, og nettene kommer opp også etter et mislykket forsøk. Å koble
til stoppet på `no answer to 3 9` (lenken) med feil `2010330f` i øvre del av fastvaren. Vi ga
kanalen og slo lenken på i samme ordre. Fastvaren hopper over kanalen i en ordre som slår på, og
hadde da en lenke uten kanal. Intels driver sender to ordrer: kanal og farter mens lenken er av,
så på. Det gjør wifi18 også (`join::Step`). Siden skiller nå mellom at nettet ikke svarte, og at
driveren vår stoppet, og detaljene står rett under feilen. Kortet trengte sju forsøk på å starte
igjen etter feilen; hvorfor er ikke funnet.

**wifi18 på HP-en:** kanal, lenke og motpart går gjennom, og kortet starter igjen på første forsøk
etter feilen. Så stoppet det på fartene (`5 f`) med feil `201002fd`: fastvaren venter 44 byte, og fikk
60. Måleprogrammet vårt regnet med fem bredder der Intel har tre. Rettet i wifi19. De andre ordrene
og sendeveien (kø, lengdeliste, ramme) er lest mot kilden på nytt, og stemmer.

**wifi19 på HP-en: koblet til `Telenor1434fly` med WPA2** (26. desember, kl. 18.30). Hele veien gikk på
første forsøk: kanal, lenke, begge spørsmålene, nøklene. Siden viser «Koblet til», og tegnet øverst
er blått. **Ikke prøvd ennå:** om nettsider kommer gjennom (adresse fra ruteren, navneoppslag,
nettleseren). Lagt merke til: åpnes Wi-Fi-siden rett etter oppstart, sier den en kort stund at
kortet ikke har driver, før driveren har meldt seg.

**wifi19, nettleseren:** `example.com` kom ikke opp. Funnet ved å lese koden, ikke bekreftet på HP-en:
rammer med nøkkel gikk ut uten biten i hodet som sier at de er kryptert (`0x40`), og da kaster nettet
dem. Kortet krypterer, men setter ikke biten. Rettet i wifi20, sammen med to ting til: fyllet på to byte
i rammer med hasteord ligger etter tellerne, ikke før; og kjernen ber om ny adresse når en driver
åpner nettet på nytt (egen test mangler). Loggen sier etter 10, 30 og 60 sekunder `sent, taken, failed,
address`, og hvor mange datarammer som ikke kunne leses.

**wifi20 på HP-en:** kortet startet ikke, så rettingen for nettsider ble ikke prøvd. Alle fire forsøk gikk
likt (`causes 22`, `loader 1`, øvre prosessor på `c0086554`, nedre på 0): fastvaren lastes, og den øvre
delen feiler før den sier at den kjører. Det samme sto i loggen etter wifi17, der et *vanlig* forsøk
lyktes til slutt og ingen av dem etter full nullstilling. Årsaken er **ikke funnet**. I wifi21:

- Maskinen holdes våken de første 300 ms mens kortet henter fastvaren. Intels driver gjør det for
  nære kort, fordi en maskin som sover er sen til å svare. At det er dette her, er en antakelse.
- Feiltabellen leses også når kortet aldri sa at det kjører: plassen står i fastvarefila.
- To vanlige forsøk, ett etter full nullstilling, og ett etter to sekunders hvile. Deretter prøves
  det på nytt hvert tolvte sekund, i stedet for å gi opp for godt.

**HP-en, 26. desember kl. 18.50:** kortet startet, koblet til og fikk adressen `10.0.0.10` av ruteren
(`sent 2, taken 2, failed 0`). Biten for kryptering (wifi20) var altså riktig. Nettsider kom likevel
ikke: kjernen husket ruteren, men brukte den aldri, og spurte etter maskiner på internett på det
lokale nettet. Testene i QEMU hadde alt på samme nett. Rettet i wifi22 (`ipv4::next_hop`), og
`net-http` henter nå også en side gjennom ruteren; med feilen lagt inn igjen feiler den. Noen få rammer
(`42080a47`, riktig dekryptert) leses ikke; trolig er de ikke IP, men det er ikke undersøkt.

**wifi22 på HP-en:** koblet til, `10.0.0.10`, men `sent 2` også etter et minutt: nettleseren ga opp uten
å sende noe. Funnet i koden: DHCP-meldingene ba aldri om ruter og navnetjener (valg 55), og mange
rutere sier bare det de blir spurt om. Uten navnetjener stopper nettleseren med en gang. QEMU sier alt
uansett. Rettet i wifi23: valgene bes det om i hver melding, og sier ruteren ingen navnetjener, spørres
ruteren selv. Loggen sier nå `router, names`, og nye tall når siden åpnes mens den er koblet til.

**wifi23 på HP-en: nettleseren er på nett over Wi-Fi** (26. desember, kl. 19.11). `example.com`,
`no.wikipedia.org`, `konfidensiell.no` og `tindr.konfidensiell.no` kom opp med HTTPS. Navnetjeneren
fra ruteren var altså det siste som manglet. **Gjenstår:** hvorfor kortet noen ganger ikke starter (det
prøves nå på nytt av seg selv); huske passordet; høyere fart; WPA3 og åpne nett; Intel 9560.
