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
   `<style>`-regler, rulling, lenker med mus og tastatur. Bilder og stilark i egne filer
   hentes ikke ennå, og ingen skript kjøres. Ikke prøvd mot ekte nettsider ennå.
6. [x] e1000e i vanlig oppstart, for VMware (QEMU-prøven `e1000e-normal`). Ikke prøvd i
   VMware.

7. [x] Nett over USB (CDC-ECM) i xHCI-driveren; QEMU-prøven `usb-net`. Ikke prøvd på ekte
   maskinvare.

Wi-Fi: HP-en har Intel BE201, som ikke har offentlig dokumentasjon, og reglene forbyr å
lese andres drivere. På HP-en må nettet derfor komme over USB.
