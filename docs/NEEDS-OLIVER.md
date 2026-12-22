<!-- SPDX-License-Identifier: Apache-2.0 -->
# Trenger Oliver

Ting bare et menneske kan gjøre. Alt annet gjør jeg selv.

Oliver sov og delegerte de åpne valgene (2026-12-15, D67). De er derfor ikke
lenger åpne. Si ifra om et valg skal gjøres om.

## Viktig: ikke start eldre bilder på en ekte maskin

Bilder bygget før 2026-12-22 (commit før `boot = normal`) starter selvtestene
til driverne ved vanlig oppstart. De skriver et mønster på disker de kjenner
igjen, midt i partisjonstabellen. Bygg bildene på nytt før du prøver noe på
HP-PC-en eller i VMware.

## Prøv skrivebordet i VirtualBox eller VMware Fusion

Jeg har bare startet ISO-en i QEMU. Om den virker i VirtualBox og Fusion, vet
jeg ikke før du har prøvd.

1. Bygg: `cargo xtask image arm` (Mac med Apple Silicon bruker ARM64, ikke x86).
   Fila blir `build/zelqa-aarch64.iso`.
2. Lag en ny virtuell maskin, type «Other / ARM 64-bit», med UEFI, minst 2 GB
   minne og ISO-en som CD. Ingen harddisk trengs.
3. Slå på en USB 3-kontroller (xHCI). Uten den virker ikke mus og tastatur.
4. Start. Du skal se skrivebordet med topplinje og dokk.
5. Prøv å klikke «Edi» i dokken og skrive æ, ø og å.

Si fra hva du ser. Disse tingene kan svikte utenfor QEMU:

- Skjermen blir stående på oppstartsskjermen: skjermtjenesten fikk ikke bildet.
- Skrivebordet vises, men mus og tastatur er døde: avbruddet fra
  USB-kontrolleren rutes ikke, eller maskinen har en USB-hub eller en mus uten
  «boot-protokoll», som driveren ikke støtter ennå.

## Avgjort av D67
1. **Bakgrunnsbildet.** Referansebildet leveres ikke i systemet. Når et
   bakgrunnsbilde trengs, tegnes det av ZELQAs eget merke og tokens.
2. **Nettleser.** De innsjekkede skjermbildene i `design/reference/screens/` er
   fasiten. De er tatt med WebKit. Nye opptak tas med WebKit.
3. **Varde.** zelqa-os avhenger ikke av Varde. `AGENTS.md` på `main` nevner det
   ikke, og det legges ikke inn før Oliver ber om det.

## M17 – prøv ZELQA på HP-PC (x86-64 UEFI) og VMware Fusion (ARM64)

Dette er prøving på ekte maskinvare. Jeg har bygget og startet begge
oppstartsbildene i QEMU (OVMF for HP-PC-bildet og AAVMF via VMDK-filen for
Fusion-bildet), men har ikke skrevet til en minnepinne eller startet på ekte
HP-maskinvare eller i VMware Fusion. Det må du gjøre.

Bygg bildene først (samme resultat som `cargo xtask image`):

```sh
cargo xtask image
```

Filene som brukes:
- HP-PC: `build/zelqa-hp-pc-x86_64.img` (GPT-disk med EFI System Partition,
  cirka 65 MiB).
- VMware Fusion: `build/zelqa-vmware-fusion-aarch64.vmdk` og
  `build/zelqa-vmware-fusion-aarch64.img`. VMDK-filen er en beskrivelse som
  peker på `.img`-filen, så begge må ligge i samme mappe.

Bildet er bare normal oppstart (oppstartsskjerm og Hearth). Installatør,
skrivebord og apper på ekte maskinvare kommer senere. Driverne i M17 matcher
enhets-ID-ene QEMU bruker i testene; på ekte maskinvare kan derfor noen eller
alle drivere stå som «ikke startet». Det er et kjent og forventet funn nå,
og skal noteres, ikke skjules.

### HP-PC (x86-64 UEFI)

**Minnepinne (gjøres av Oliver)**
- [ ] Koble en minnepinne på minst 128 MB til Mac-en. Finn riktig disk med
  `diskutil list` (kontroller navn og størrelse). `dd` sletter alt på disken,
  så ikke velg feil.
- [ ] Løs ut disken: `diskutil unmountDisk /dev/diskN` (bytt `N` med nummeret
  fra `diskutil list`).
- [ ] Skriv bildet: `sudo dd if=build/zelqa-hp-pc-x86_64.img of=/dev/rdiskN bs=4m`.
- [ ] Vent på at `dd` blir ferdig, kjør `sync`, og ta ut pinnen med
  `diskutil eject /dev/diskN`.

**Firmware**
- [ ] Start HP-PC-en og åpne oppsettet (F10). Sett UEFI-oppstart på, slå av
  Legacy Support/CSM, og slå av Secure Boot (ZELQA-lasteren er ikke signert).
- [ ] Lagre og velg minnepinnen i oppstartsmenyen (F9) én gang.

**Oppstart**
- [ ] Forventet: ZELQAs oppstartsskjerm med ZELQA-merket og framdriftslinjen,
  uten panikk eller svart skjerm. Skjermen blir stående.
- [ ] Hvis maskinen har seriell konsoll (eller du kobler til en), skal loggen
  vise `ZELQA is up; memory is online; starting Hearth.` og linjer som
  `hearth: started driver ...` for enheter som får driver.

**Enhetssjekk**
- [ ] Noter modell, BIOS/UEFI-versjon og hvilke `hearth: started driver ...`
  linjer som kom (hvis seriell logg er tilgjengelig).
- [ ] Noter om tastatur/mus (xHCI), lagring (NVMe/AHCI), nett (e1000e) og lyd
  (HDA) ble funnet. Drivere som ikke starter, er ventet til enhets-ID-ene
  deres er lagt til.
- [ ] Hvis noe avviker (panikk, heng, feil skjerm), noter siste linjer fra
  skjerm/seriell logg.

### VMware Fusion (Apple Silicon, ARM64)

**Firmware og virtuell maskin**
- [ ] Lag en ny virtuell maskin for ARM64 i VMware Fusion (tilpasset maskin:
  «Other Linux 5.15 Arm 64-bit» eller tilsvarende, UEFI). Bruk 2 GB RAM og
  minst 2 prosessorkjerner.
- [ ] Velg «I will install the operating system later», og fjern den tomme
  standarddisken.
- [ ] Legg til eksisterende disk under Settings → Add Device → Existing Hard
  Disk: velg `build/zelqa-vmware-fusion-aarch64.vmdk`.
- [ ] Hvis Fusion har et Secure Boot-valg for maskinen: slå det av.

**Oppstart**
- [ ] Start maskinen. Forventet: Fusion/EDK2 UEFI laster `\EFI\BOOT\BOOTAA64.EFI`
  og ZELQAs oppstartsskjerm vises uten panikk eller svart skjerm.
- [ ] Hvis du legger til seriell port eller ser loggen: se etter
  `ZELQA is up; memory is online; starting Hearth.` og `hearth: started driver ...`.

**Enhetssjekk**
- [ ] Noter hvilke virtuelle enheter Fusion gir maskinen (virtio-blk, xHCI,
  NVMe/AHCI, e1000e, HDA) og hvilke `hearth: started driver ...` linjer som
  kom.
- [ ] Noter om skjerm, tastatur/mus, disk, nett og lyd blir funnet. Manglende
  drivere skyldes i så fall at enhets-ID-en ikke er i M17-driverne ennå;
  noter hva som mangler.
- [ ] Hvis oppstarten feiler, noter om feilen kommer fra Fusion (VMDK/disk) eller
  fra ZELQA (skjerm/seriell logg).

### Felles
- [ ] Legg resultatet (hva som virket, hva som ikke virket, modell/firmware)
  i `docs/journal.md`, eller si ifra til meg, så oppdaterer jeg det.
- [ ] Ikke slå på Secure Boot for testen, og ikke skriv til andre disker enn
  den valgte minnepinnen.
