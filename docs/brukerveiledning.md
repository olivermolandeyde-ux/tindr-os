<!-- SPDX-License-Identifier: Apache-2.0 -->
# ZELQA – slik bruker du det

## Skrivebordet

- Programmene ligger nederst. Klikk for å åpne.
- **Logotasten** eller **Ctrl+mellomrom** åpner søket.
- **Ctrl+Tab** bytter vindu.
- **Ctrl+Alt+piltastene** går mellom arbeidsflatene.
- Knappene øverst til høyre i et vindu minimerer, forstørrer og lukker det.

## Programmene

| Program | Hva det gjør |
|---|---|
| Filer | Mapper og filer: åpne, lage, flytte, gi nytt navn og slette. |
| Terminal | Kommandoer, for eksempel `ls`, `cat`, `cp`, `mv`, `rm`, `mkdir`, `grep`, `sort` og `wc`. |
| Editor | Skriv og lagre tekst. |
| Bilder | Se PNG- og JPEG-bildene dine. |
| System | Prosessor, minne og programmene som kjører. |
| Kalkulator | Regning. |
| Innstillinger | Bakgrunn, utseende, lyd og andre valg. Under Utseende finnes «Høy kontrast», under Lyd volumet. |
| Nett | Nettleseren. |

ZELQA spiller en kort lyd når skrivebordet er klart og når det kommer et varsel. Det virker
foreløpig bare med lydkortet i virtuelle maskiner (HD Audio). Finner ZELQA ikke et lydkort
det kan bruke, sier siden Lyd ifra og viser ikke noe volum.

Første gang maskinen starter med en ny ZELQA-datadisk, kommer velkomsten av seg selv. Ellers:
Innstillinger → Om ZELQA → «Vis velkomsten» tar deg gjennom de viktigste valgene: tastatur,
lyst eller mørkt, bakgrunn, klokke, pekerfart, volum og brukerbilde. Språk utover bokmål,
ZELQA-konto og bilde fra kamera vises, men virker ikke ennå.

## Bruker og passord

Du kan lage en bruker med navn og passord i velkomsten eller under Innstillinger → Bruker.
Neste gang maskinen starter, vises bildet ditt og navnet ditt med et passordfelt: skriv
passordet og trykk Enter, eller trykk pilen. Etter flere feil må du vente, og skjermen sier
hvor lenge. Passordet
lagres aldri, bare et salt og en hash (Argon2id). Det beskytter skjermen; filene på disken
er ikke kryptert. Uten ZELQA-datadisk blir brukeren borte når maskinen slås av.

Under Innstillinger → Bruker kan du bytte passord og registrere en e-postadresse; begge
deler krever passordet du har. Adressen sendes til ZELQAs kontotjeneste
(konto.konfidensiell.no) først når du trykker «Send kode». Har du registrert en adresse og
skriver feil passord tre ganger, kommer «Glemt passordet?» (Tab): du får en kode på åtte
sifre på e-post, logger inn med den og velger et nytt passord. Kommer ikke koden, trykker du
«Send ny kode». Du kan ikke endre navnet eller fjerne brukeren ennå.

## Nett

- Skriv en adresse, eller noe du vil søke etter, og trykk Enter. Søketreffene kommer fra
  DuckDuckGo, eller fra din egen Surfy hvis du har lagret den som snarvei.
- **Stjerna** lagrer siden som snarvei på startsiden, og tar den bort igjen.
  **Rediger snarveier** fjerner uten å besøke siden.
- **Ctrl+L** går til adressefeltet. **Ctrl+R** henter siden på nytt. **Alt+venstre** og
  **Alt+høyre** går tilbake og frem. Piltastene, Page Up, Page Down og mellomrom ruller.
- Ved adressen står en **lås** når forbindelsen er kryptert, ellers **Ikke sikker**.
- Nettleseren viser sidene med sine egne farger, spalter, kort og tabeller. Den viser
  bilder (PNG, JPEG, SVG, GIF, WebP, BMP og TIFF), fyller ut skjemaer og kjører skript. Den viser ikke video og har
  ikke faner. Emoji vises på nettsider, men ikke ennå i felt du skriver i eller i andre apper.
- Nettsider husker innloggingen din til neste gang. Nederst på startsiden kan du logge ut av
  alle nettsider på én gang.
- Noen deler av en side ruller for seg, som menyer og kodebokser. Hold pekeren over delen og
  bruk hjulet, eller dra i det grå feltet i kanten.

## Filer og lagring

- Filene dine ligger i `/home`, i alt 4 MiB, og hver fil kan være opptil 2 MiB.
- De overlever omstart bare når maskinen har en egen ZELQA-datadisk. Uten den er de borte
  når du slår av.

## Nett på maskinen

Virker med Intel-nettverkskortet en virtuell maskin gir (virtio eller e1000e), og med en
USB-nettverksadapter som følger standarden CDC-ECM. Wi-Fi virker med Intel BE201 og nett
med WPA2-passord; andre Wi-Fi-kort virker ikke ennå. Passordet må skrives på nytt etter
omstart.
