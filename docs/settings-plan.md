<!-- SPDX-License-Identifier: Apache-2.0 -->
# Innstillinger: det Oliver har bedt om

Alt her skal virke på ordentlig. En bryter vises ikke før det den styrer finnes.

## Kan lages nå
- Mus: pekerfart og retningen på rulling.
- Skrivebord: vise eller skjule den store klokka og ikonene.
- Klokke: 24 eller 12 timer, og dato i topplinja.
- Bruker: profilbilde (dyrene i `design/avatars/`).
- Om ZELQA: versjon, skjermstørrelse, minne, prosessorer og oppetid.
- Tastatur: norsk, svensk, dansk, engelsk (USA og Storbritannia), så de andre europeiske.

## Språk, i denne rekkefølgen
1. Norsk bokmål, nynorsk, engelsk.
2. Svensk, dansk, tysk, fransk, spansk, italiensk, portugisisk, nederlandsk, polsk, finsk
   (skriftene må få noen flere tegn).
3. Russisk, ukrainsk, gresk (flere bokstaver i skriftene).
4. Arabisk, hindi, kinesisk, japansk (ny tekstmotor og store skrifter; ikke lovet).

## Trenger noe som ikke finnes ennå
- Wi-Fi: driver for nettkortet, WPA-pålogging og en side som viser nettverkene. I en
  virtuell maskin ser ZELQA et kablet nettkort, så Wi-Fi må prøves på en ekte maskin.
- Bluetooth: driver for radioen (USB), paring og profiler for mus, tastatur og lyd.
- Lyd: lyder for ugyldig klikk og sletting (oppstart, varsel og volum er laget), og en
  driver for lydkortet i ekte PC-er (i dag virker lyd bare med HD Audio i virtuelle maskiner).
- Lysstyrke, batteri og strømsparing: ACPI-støtte på ekte maskin.
- Skrivere, kamera og mikrofon.

Oliver vil ha «absolutt alt»; nye ønsker føres her.

## Kjente mangler (vurdering av innstillingsappen)
- Animasjoner: systemet har ingen å slå av, så bryteren er tatt ut av appen. Den står fortsatt
  i hurtigpanelet, uten virkning, til animasjonene finnes eller den fjernes der også.
- Valgene lagres i `/home/.innstillinger`. Uten ZELQAs egen datadisk ligger `/home` i
  minnet, og da er de borte etter omstart.
- Brukerbildet vises bare i Innstillinger.

## Skjerm (bygd 2026-12-23)
- Siden «Skjerm» viser oppløsningen og lar en velge størrelsen på alt (automatisk, 100 %, 200 %).
- Å bytte oppløsning eller hertz mens systemet går krever en grafikkdriver som kan sette
  skjermmodus (virtio-gpu, VMware SVGA, Intel). Det finnes ikke ennå; fastvaren velger
  oppløsningen ved oppstart, og hertz kan vi verken lese eller sette.
- Bare prøvd i QEMU. VMware Fusion og en ekte PC er ikke prøvd med stor skjerm.
