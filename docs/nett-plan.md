<!-- SPDX-License-Identifier: Apache-2.0 -->
# Nettleseren: plan (24. desember 2026)

Olivers mål: åpne konfidensiell.no i ZELQAs egen nettleser, skrevet i Varde.

1. [x] Nettverk i vanlig oppstart (virtio-net; QEMU-prøven `net-normal`).
2. [x] HTTPS mot ekte sider: sertifikatkjede, RSA og P-384, AES-128-GCM. Rotlisten tas
   i bruk i punkt 3.
3. [ ] Henting i nettleserens egen prosess: DNS, TCP, TLS, HTTP (`uses nett: Net`).
   Biblioteket `zelqa-fetch` er ferdig og prøvd; det skal kobles inn i appverten.
4. [ ] Nett-appen i Varde: adresselinje, tilbake, frem, last på nytt.
5. [ ] Visning av siden. Venter på `Nettside` fra Varde-økta.
6. [ ] e1000e i vanlig oppstart, for VMware.

Ikke mulig nå: HP-en din har bare Wi-Fi (Intel BE201), og det finnes ingen Wi-Fi-driver.
Nettleseren kan derfor bare prøves i QEMU og i virtuelle maskiner foreløpig.
