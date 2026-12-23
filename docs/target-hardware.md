<!-- SPDX-License-Identifier: Apache-2.0 -->
# Maskinene ZELQA skal virke på

Oliver (2026-12-23): ZELQA skal virke på alle Intel- og ARM-maskiner. Den første ekte
testmaskinen er en HP zBook 8 G1i: Intel Core Ultra 7 255H, 1920 × 1200, NVMe, Intel BE201
(Wi-Fi 7 og Bluetooth 5.4), 32 GB minne.

Ingenting er prøvd på ekte maskinvare ennå. Tabellen sier hva koden har i dag.

| Del | I dag | Mangler |
| --- | --- | --- |
| Oppstart | UEFI, x86-64 og ARM64 | Lasteren er ikke signert: Secure Boot må slås av |
| Skjerm | Fastvarens bilde, opp til 3840 × 2400 | Grafikkdriver (bytte oppløsning, fart) |
| USB-tastatur og -mus | xHCI, prøvd i QEMU | Ikke prøvd på ekte brikke |
| Innebygd tastatur | PS/2-driver (i8042), prøvd i QEMU (`desktop-ps2`) | Ikke prøvd på ekte maskin |
| Styreflate | PS/2-mus, prøvd i QEMU | I²C-HID, som mange nyere bærbare bruker |
| NVMe | prøvedriver for QEMUs egen enhet | Må kjenne alle NVMe-enheter og brukes til lagring |
| SATA (AHCI) | prøvedriver for QEMUs egen enhet | Det samme |
| Kablet nett | e1000e (8086:10d3), virtio | Dagens Intel-brikker har andre drivere |
| Wi-Fi og Bluetooth | ingenting | Stor jobb, trenger Intels fastvare. Ikke lovet |
| Lyd | HD Audio for QEMUs enhet | Nyere bærbare bruker andre oppsett |
| Batteri, dvale | ingenting | ACPI-metoder og strømstyring |

Macer med Apple-prosessor kan ikke starte ZELQA direkte; der må det bli en virtuell maskin.

## Rekkefølge

1. PS/2-tastatur og -mus er laget. Styreflate over I²C gjenstår.
2. NVMe og AHCI for alle enheter, og ZELQAs datalager på en egen partisjon. En maskin med
   Windows på disken må aldri få noe skrevet utenfor den partisjonen.
3. Kablet nett på dagens brikker.
4. Grafikk, lyd, trådløst.
