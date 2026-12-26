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
9. [ ] Bilder (PNG, JPEG, SVG) og skjemaer.
10. [ ] Surfy på Olivers server.
11. [ ] Skript (JavaScript).
12. [ ] Én samlet prøve på HP-en, med Wi-Fi-passordet husket over omstart.

Kjente mangler i stilen: skriftene er våre egne (nettskrifter hentes ikke), vridde bokser
tegnes rette, overganger har bare to farger, og ingenting beveger seg.

Wi-Fi: se `docs/wifi-plan.md`.
