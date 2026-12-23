<!-- SPDX-License-Identifier: Apache-2.0 -->
# Plan: et skrivebord som virker

Mål: en vanlig oppstart (uten `test=`) viser et skrivebord, mus og tastatur
virker, og hver app er en egen prosess som eier sitt vindu. Oliver skal kunne
prøve det i VMware Fusion og VirtualBox på en Mac med Apple Silicon (ARM64).

## Utgangspunktet (kontrollert i koden)

- Vanlig oppstart starter bare Hearth. Skrivebordet tegnes i kjernen, og bare
  med `test=desktop`. Det finnes ingen vindustjener.
- Inndatadriverne (`xhci`, `virtio-input`) er testprogrammer: de venter på
  bestemte tastetrykk, melder `…-ok` og går så i evig `yield`-løkke. Ingen
  hendelser sendes videre.
- `xhci` matcher bare QEMUs kontroller (`1b36:000d`). VMware og VirtualBox har
  andre ID-er, så driveren må velge etter PCI-klasse `0c0330`. Om de setter
  tastaturet bak en USB-hub, må driveren også forstå huber. Det er ikke prøvd.
- Grenser som er for små: 8 oppgaver og 8 adresserom, 8 delte minneobjekter à
  16 KiB, programbilde maks 512 KiB, heap maks 8 MiB (én 1920×1080-flate er
  ca. 8 MiB), meldinger 32 byte og 4 meldinger i kø per Gate.

## Slik testes det

Testkjøreren på verten er dommeren. Den tar skjermbilder over QMP, sender mus og
tastetrykk, tar nytt bilde og sammenlikner piksler. En test består aldri bare
fordi programmet selv skriver PASS. Hver ny test skal først vises å feile.

## Steg

Ett steg om gangen, hvert med grønn test på x86-64 og ARM64 før neste.

| # | Steg | Test |
|---|---|---|
| A1 ✔ | Plass nok: flere oppgaver, større programbilde og heap, store delte minneobjekter. | Et program større enn 512 KiB starter, deler en 1920×1080-flate med en annen prosess, og den andre leser riktig innhold. |
| A2 ✔ | Skjermen som rettighet: kjernen gir framebufferen til én prosess (via Hearth). Andre får nektet. | Prosessen fyller skjermen med et mønster som skjermbildet viser. En prosess uten håndtaket får `ERR_DENIED`. |
| A3 ✔ | `display`-tjeneste i egen prosess tegner skrivebordet ved vanlig oppstart. Kjernen slutter å tegne det. | Skjermbilde etter oppstart uten `test=` viser bakgrunn og panel. |
| B1 ✔ (xhci; virtio-input gjenstår) | `xhci` blir en ekte driver: velger etter PCI-klasse, sover til avbrudd, sender hendelser til `display`. `virtio-input` det samme. | QMP flytter musa: pekeren flytter seg på skjermbildet, og ikke annet. |
| B2 | Vinduer og fokus: klikk velger vindu, tastatur går til valgt vindu, dra flytter. | QMP klikker og skriver: teksten vises i riktig vindu og ikke i det andre. |
| C1 ✔ | Flater: en klient får en delt flate, tegner i den og melder hva som er endret. | To klientprosesser; begge vises, det øverste dekker det nederste. |
| V1 ✔ | Varde-vert (`userland/varde`): én prosess per app, kjører WASM, eier UI-treet, tegner det på flaten sin og sender hendelser tilbake. Alle nodetyper i kontrakt 0.8, også `Lerret`. | En Varde-app vises i et vindu; QMP klikker på en knapp og teksten på skjermbildet endres. Appen drepes; skrivebordet lever. |
| V2 (nesten) | Kalkulator i Varde. Rust-versjonen slettes. | De samme regnestykkene som i dag, tastet og klikket i QEMU. |
| V3 | Filer og Editor i Varde på ZelqaFS (trenger punkt 1–3 i `docs/varde-behov.md`). | En fil lages, endres og finnes etter omstart. |
| V4 | Terminal med det ekte skallet, Bilder, System og Innstillinger i Varde. | Som tabellen under, per app. |
| V5 | Dock, topplinje, søk og kontrollsenter i Varde. `zelqa-desktop` slettes. | De samme skjermbildene og prøvene som før. |
| E1 ✔ | ISO-bilde (ARM64 og x86-64) med UEFI-oppstart, for VMware Fusion og VirtualBox. | QEMU starter fra ISO-fila og skjermbildet viser skrivebordet. Selve prøven i VMware og VirtualBox gjør Oliver. |

E1 kan gjøres rett etter A3, så Oliver får se noe tidlig. Mus og tastatur i
VMware venter til B1 er ferdig.

## Ekte programmer (Olivers krav, 2026-12-22)

Appene skal være ekte, fullverdige programmer, ikke kulisser. Hver blir en egen
prosess med eget vindu (etter D1), og regnes ikke som ferdig før den gjør
jobben sin på ekte data, testet i QEMU:

| Rekkefølge | App | Minstekrav |
|---|---|---|
| 1 | Filer | Viser ZelqaFS på disk: opprette, gi nytt navn, flytte, slette, åpne. |
| 2 | Terminal | Kjører det ekte skallet med rør, historikk og rulling. |
| 3 | Teksteditor | Åpne og lagre filer, markering, kopier/lim, angre, søk. |
| 4 | Innstillinger | Valgene lagres og virker etter omstart. |
| 5 | Bildeviser, systemmonitor, kalkulator | Ekte bilder, ekte tall fra kjernen. |
| 6 | Nettleser | Henter sider over nettverket. |

## Varde (Olivers beskjed, 2026-12-23)

Varde-delen starter nå, og går foran nye ting i Rust-skrivebordet. Protokollen mellom en app og
skjermtjenesten er en flate med piksler og hendelser; UI-treet lever i verten i appens egen
prosess. Da kan en app som henger eller krasjer, aldri stoppe skrivebordet. Verten bygger på
arbeidet på grenen `varde-integration`. Det Varde mangler, står i `docs/varde-behov.md`.

## Beholdes og skrives om

`zelqa-gfx` og fontleserne beholdes. `zelqa-ui` og `zelqa-desktop` erstattes.
Gamle tester fjernes ikke før en ny test dekker samme oppførsel.
