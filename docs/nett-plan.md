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
6. [ ] e1000e i vanlig oppstart, for VMware.

Ikke mulig nå: HP-en din har bare Wi-Fi (Intel BE201), og det finnes ingen Wi-Fi-driver.
Nettleseren kan derfor bare prøves i QEMU og i virtuelle maskiner foreløpig.
