<!-- SPDX-License-Identifier: Apache-2.0 -->
# Trenger Oliver

Ting bare et menneske kan gjøre. Alt annet gjør jeg selv.

Oliver sov og delegerte de åpne valgene (2026-12-15, D67). De er derfor ikke
lenger åpne. Si ifra om et valg skal gjøres om.

## Surfy: GitHub-jobben får ikke starte (funnet 27. desember)

Begge kjøringene 25. desember feilet før noe skjedde. GitHub sier: «The job was not started
because recent account payments have failed or your spending limit needs to be increased».
Ingenting ble gjort på serveren.

1. Åpne <https://github.com/settings/billing> og se om en betaling har feilet.
2. Under **Budgets and alerts** (forbruksgrense) må grensen for **Actions** være over 0,
   hvis de gratis minuttene er brukt opp. Vil du ikke betale, venter du til minuttene
   fylles på ved neste måned.
3. Lag deretter grenen `surfy-deploy` som beskrevet i `deploy/surfy/LES-MEG.md`.

## Viktig: ikke start eldre bilder på en ekte maskin

Bilder bygget før 2026-12-22 (commit før `boot = normal`) starter selvtestene
til driverne ved vanlig oppstart. De skriver et mønster på disker de kjenner
igjen, midt i partisjonstabellen. Bygg bildene på nytt før du prøver noe på
HP-PC-en eller i VMware.

## Prøv skrivebordet i VirtualBox

Dette virker: Oliver har kjørt ARM-ISO-en på en MacBook Air M5 med mus og tastatur
(2026-12-22). VMware Fusion er ikke prøvd ennå.

1. Lag en ny maskin: Type «Other», ARM 64-bit. Velg `zelqa-aarch64.iso` som bilde.
2. Minne 4096 MB, 2 prosessorer, EFI på. Ingen harddisk trengs.
3. Under USB: velg xHCI (USB 3.0). Under System, pekeenhet: USB Mouse eller USB Tablet.
4. Start. Skrivebordet kommer opp etter noen sekunder.

Etter hver ny ISO, se gjerne på dette:

- Klokka: vises riktig tid og dato, og skifter den av seg selv?
- Søket: trykk på forstørrelsesglasset eller Ctrl+mellomrom, og skriv `inn` eller `12*7`.
- Kontrollsenteret: ikonet helt til høyre i topplinja.
- Kjennes noe tregt?

## Avgjort av D67
1. **Bakgrunnsbildet.** Referansebildet leveres ikke i systemet. Når et
   bakgrunnsbilde trengs, tegnes det av ZELQAs eget merke og tokens.
2. **Nettleser.** De innsjekkede skjermbildene i `design/reference/screens/` er
   fasiten. De er tatt med WebKit. Nye opptak tas med WebKit.
3. **Varde.** zelqa-os avhenger ikke av Varde. `AGENTS.md` på `main` nevner det
   ikke, og det legges ikke inn før Oliver ber om det.

## Prøv ZELQA på HP zBook 8 G1i (2026-12-23)

Aldri prøvd på ekte maskin. Det kan hende den ikke starter eller at tastaturet ikke virker.

Før du begynner:
- [ ] **Finn BitLocker-gjenopprettingsnøkkelen** (account.microsoft.com/devices/recoverykey,
  eller spør den som eier maskinen). Windows kan be om den når Secure Boot er slått av.
  Uten nøkkelen kan du miste tilgangen til filene i Windows.
- [ ] Ha et USB-tastatur og en USB-mus klare, i tilfelle de innebygde ikke virker.
- [ ] Koble til strøm.

Minnepinnen (minst 128 MB, alt på den slettes):
- [ ] Pakk ut zip-filen. I balenaEtcher: velg `zelqa-hp-pc-x86_64.img`, velg minnepinnen,
  trykk Flash. Sier Windows etterpå at pinnen må formateres: trykk Avbryt.

På HP-en:
- [ ] F10 ved oppstart: slå av Secure Boot. Lagre.
- [ ] F9 ved oppstart: velg minnepinnen.
- [ ] Skru av ved å holde av/på-knappen inne (det finnes ingen avslåingsknapp i ZELQA ennå).
- [ ] Etterpå: slå Secure Boot på igjen.
- [ ] Ta bilde av skjermen hvis noe stopper, og si hva som virket.

Hva ZELQA gjør med maskinen: en vanlig oppstart starter ingen driver for NVMe eller SATA, så
den interne disken blir verken lest eller skrevet. Strømstyring og batterivisning mangler, så
maskinen kan bli varmere og bruke mer strøm enn i Windows.

## Styreflaten på HP-en (2026-12-24)

Virker på HP-en (prøvd av Oliver 25. desember). Stegene under trengs bare om den slutter å virke.

1. Skriv `zelqa-hp-pc-x86_64.img` til pinnen som før, og start HP-en fra den.
2. Vent til skrivebordet er oppe, og dra fingeren over styreflaten.
3. Flytter pekeren seg: prøv å klikke, og noter om farten kjennes riktig.
4. Flytter den seg ikke: skriv `zelqa-hp-diag-x86_64.img` til pinnen, start fra den, vent
   20 sekunder og dra på flaten imens. Ta bilde av skjermen. Linjene som begynner med
   `touchpad:` og `i2c-hid:` sier hvor det stopper.

## Nett på HP-en over USB (25. desember)

Wi-Fi virker ikke. Nett kan komme over en USB-nettverksadapter som følger standarden
CDC-ECM (mange gjør, for eksempel adaptere med Realtek RTL8153).

- [ ] Skriv det nyeste HP-bildet til minnepinnen.
- [ ] Sett adapteren med nettverkskabel i HP-en **før** du slår den på.
- [ ] Start ZELQA, åpne Nett og skriv `nrk.no`.
- [ ] Ta bilde av skjermen hvis det ikke virker.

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

## Wi-Fi trinn 1 på HP-en

1. Skriv det nyeste bildet (`zelqa-hp-wifi…`) til pinnen og start HP-en fra den.
2. Åpne **Innstillinger → Wi-Fi**.
3. Ta bilde av hele skjermen og send det. Også hvis det bare står «Ikke støttet ennå».
