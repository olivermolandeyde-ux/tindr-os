<!-- SPDX-License-Identifier: Apache-2.0 -->
# Nettleseren: plan (24. desember 2026)

Olivers mål: åpne konfidensiell.no i ZELQAs egen nettleser, skrevet i Varde.

1. [x] Nettverk i vanlig oppstart (virtio-net; QEMU-prøven `net-normal`).
2. [x] HTTPS mot ekte sider: sertifikatkjede, RSA og P-384, AES-128-GCM. Rotlisten tas
   i bruk i punkt 3.
3. [x] Henting i nettleserens egen prosess: DNS, TCP, TLS, HTTP (`uses nett: Net`).
4. [x] Nett-appen i Varde: adresselinje, tilbake, frem, oppdater, overskrifter, tekst og
   lenker (QEMU-prøven `app-nett` henter en side over nettet).
5. [x] Visning av siden med `Nettside` (Varde v10) og vår egen motor: sidens egne
   `<style>`-regler, rulling, lenker med mus og tastatur. Oliver har åpnet fire ekte
   nettsider på HP-en over Wi-Fi.
6. [x] e1000e i vanlig oppstart, for VMware (QEMU-prøven `e1000e-normal`). Ikke prøvd i
   VMware.

7. [x] Nett over USB (CDC-ECM) i xHCI-driveren; QEMU-prøven `usb-net`. Ikke prøvd på ekte
   maskinvare.

8. [x] Sidenes egen stil (CSS): egen motor med bokser, rader, ruter, tabeller, flyt, farger,
   skygger og stilark i egne filer. Sammenlignet med en vanlig nettleser på Tindr-siden og
   Wikipedia (en lagret kopi), side om side.
9. [x] Sidenes egne skrifter (WOFF2, WOFF, TrueType, OpenType), med glidende tykkelse:
   `crates/zelqa-woff`. Bare de skriftene ordene på siden trenger, blir hentet.
10. [x] Bilder og skjemaer. PNG, JPEG og SVG-tegninger i siden vises (inntil 64 bilder og 24 MiB per side);
    PNG over 3,7 og JPEG over 16 megapiksler, i SVG: tekst, klipp, masker, mønstre, filtre, pilhoder (`marker`), `fx`/`fy`, ikonsett i egne filer (`use` mot en annen fil), `overflow: visible` på `<svg>`, `rx` sagt i CSS, bakgrunnsbilder og
    `spreadMethod` (gjennomsiktighet på en gruppe legges på hver form for seg); nedskalering av store bilder
    (gallerier kan nå grensen) Skjemaer virker: tekstfelt, passord, tekstområde,
    avkryssing, radioknapper, valg, send og nullstill, med GET og POST. Mangler: markering i felt, å sette skrivemerket med pekeren, dato- og
    glidefelt, filopplasting, infokapsler, skjema brutt av feil nøsting, `autofocus`, bakgrunnsbilder av SVG (rammeverkenes egne
    haker og piler), skjemaer på sider i ISO-8859-1
    sender UTF-8, `required`, å velge flere i `select multiple`; et klikk kan treffe et felt
    som ligger under noe annet. Et skjema sendt med GET og passord havner i adressen
    og dermed i listen over besøkte sider, som i andre nettlesere.
11. [ ] Surfy på Olivers server.
12. [ ] Skript (JavaScript). Motoren og sidelaget er på plass, og VG og React-sider virker. Videre etter poengene i nettets egne prøver, se journalen 27. desember.
13. [ ] Én samlet prøve på HP-en, med Wi-Fi-passordet husket over omstart.

Kjente mangler i stilen: tekst i flere spalter
(`columns`) står i én, `conic-gradient` blir én farge, og ingenting beveger seg. Bokstaver
som slås sammen (`fi`) tegnes hver for seg, og `::first-line`, små versaler, `word-spacing`,
`hwb()` og bølgete streker gjør ingenting. Det samme gjelder `clip-path` med mange kanter,
`border-image`, `light-dark()` og `filter`. En side som er bredere enn vinduet, kan ikke
rulles sidelengs, og overskriften i en `fieldset` står under rammen, ikke på den. Tykkelse og avstand på understreking,
`text-wrap: balance` og et firkantet merke
inne i linja virker ikke, og en fargeovergang i tekst begynner på nytt på hver linje. `groove` og `ridge` tegnes flate. Tegnene ▲ ▼ ▾ ↗ mangler i mange sideskrifter og i våre egne. Andre
skriftspråk enn våre, og emoji, mangler i skrivefelt og utenfor nettsider. Hindi, bengali og
beslektede skrifter settes tegn for tegn, uten sammenslåtte former. Sider fra høyre til venstre
får teksten riktig, men ikke oppsettet speilvendt.

Wi-Fi: se `docs/wifi-plan.md`.
