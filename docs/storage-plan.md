<!-- SPDX-License-Identifier: Apache-2.0 -->
# Lagring over omstart

I dag ligger `/home` i minnet i kjernen. Alt forsvinner ved omstart.

## Valgt (avtalt med Varde-økta 2026-12-23)

Kjernen beholder ZelqaFS i minnet. En tjeneste i brukerrom lagrer og laster et bilde av
`/home` på en egen datadisk.

- Bare en disk med ZELQAs eget merke skrives til.
- Å merke en disk er et uttrykkelig valg brukeren bekrefter, og bare en disk med bare nuller
  kan merkes. Prøvene i QEMU merker sin egen disk.
- To plasser med generasjonsnummer og sjekksum. Det lagres alltid over den eldste, og blokkene
  er på disken før hodet som gjør dem gyldige.

## Trinn

1. [x] Formatet: `crates/zelqa-store`, med prøver for strømbrudd, fremmed disk og skadet plass.
2. [x] Ingen nye kjernekall trengtes: tjenesten leser og skriver `/home` med de vanlige
   filkallene og pakker det til ett bilde (`zelqa_store::archive`).
3. [x] Tjenesten `keeper` (`userland/keeper`): startes på en vanlig oppstart, legger bildet inn
   i `/home`, og lagrer når noe er endret (ser etter hvert annet sekund).
4. [x] QEMU-prøven `storage`: lager filer i Filer, leser dem fra disken på verten, starter
   maskinen igjen og sjekker at de lastes. Strømbrudd midt i lagring er prøvd på verten.
5. [ ] Valget i Innstillinger: «Bruk denne disken til ZELQA».
6. [x] Valgene i Innstillinger lagres i `/home/.innstillinger` av skjermtjenesten og lastes
   ved oppstart. Prøven `storage` slår av varsler, starter på nytt og sjekker at det lastes.
7. [ ] NVMe og AHCI, for ekte PC og VMware Fusion (bare virtio virker i trinn 2–4).

`/home` er 1 MiB i dag og må bli større før den er nyttig til annet enn små tekstfiler.

## Kjente hull

- Det som er endret de siste to sekundene før strømmen går, er borte.
- Et program som leser `/home` helt i starten av en oppstart, kan komme før filene er lagt inn.
- En endring som skjer mens bildet pakkes, kommer med neste gang.
- Merking av en disk kan bare gjøres av prøvene i dag, så en vanlig bruker har ingen datadisk
  før trinn 5 er ferdig.
