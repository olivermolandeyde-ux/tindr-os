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
2. [ ] Kjernekall som henter og setter bildet av `/home`, bare for lagringstjenesten.
3. [ ] Tjenesten: startes på en vanlig oppstart, laster før skrivebordet bruker `/home`,
   lagrer etter endringer. Testdriveren `virtio-blk` må ikke startes samtidig.
4. [ ] QEMU-prøve: skriv en fil, drep QEMU midt i lagring, start igjen og sjekk.
5. [ ] Valget i Innstillinger: «Bruk denne disken til ZELQA».
6. [ ] Valgene i Innstillinger lagres i `/home`.
7. [ ] NVMe og AHCI, for ekte PC og VMware Fusion (bare virtio virker i trinn 2–4).

`/home` er 1 MiB i dag og må bli større før den er nyttig til annet enn små tekstfiler.
