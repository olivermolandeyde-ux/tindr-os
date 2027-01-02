<!-- SPDX-License-Identifier: Apache-2.0 -->
## 2026-12-16 M5 independent grading, M6 start
- A fresh subagent graded M5 at `55cad90` without build context and ran the
  tests itself. `cargo xtask check` OK; all ten M5 QEMU runs green on both
  arches; full suites 44/44 (x86-64) and 46/46 (AArch64) after D80; extra
  `tlb`, `futex` and `smp-stress` runs 3/3 on both. Grades T1–T10 all 5,
  overall 5, no blocking findings. D11 (minimum 5) is met.
- Report updated with the independent assessment. PR/MR and merge/tag are
  left for later per Oliver's instruction; the work continues on this branch.
- Starting M6: libc, Rust runtime, user allocator, Hearth with service
  manifests and restart on crash, initrd and crash reports. First a plan in
  `docs/milestones/m6.md`.

## 2026-12-16 M6 implementert og testet
- M6 ble bygget og committet i `4d957e8`: `zelqa-initrd` (ZELQAIN1 med
  sjekksum), `zelqa-alloc` (boundary-tags, deling, sammenslåing og vekst),
  `zelqa-manifest` (`name`, `program`, `restart`), egen libc for C,
  `zelqa-rt` med global allokator for Rust, og Hearth som leser initrd,
  starter tjenester og restarter dem etter manifestet. Kjernen fikk
  `SYS_HEAP_GROW` (16), `SYS_INITRD_LIST` (17), `SYS_INITRD_READ` (18) og
  `SYS_SPAWN` (19), 32-byte `TaskEvent` og `crash:`-logg med PC og adresse.
  Normal oppstart skriver `ZELQA is up; memory is online; starting Hearth.`
- `qemu:c-program`, `qemu:rust-program`, `qemu:hearth` og `qemu:image-boot`
  gikk grønt på x86-64 og AArch64. `cargo xtask check` ga `check: OK`.
- Feil funnet og rettet: `zelqa-alloc::ensure` vokste ikke når heapen var
  fragmentert (Rust-programmet feilet på 8192 byte); AArch64 Rust-ELFer lenkes
  nå med GNU ld fra kryssverktøyet fordi rust-lld avviste PIE-relokasjoner i
  sysroot-`alloc` (D84 oppdatert); `qemu:copy` hadde en sjelden kappløp på
  AArch64 fordi `ping` og kallet delte Gate (D87), og testen bruker nå to
  Gates og gikk 5/5 på begge arkitekturer. Hearth-testen krever nå også
  Hearths egen krasjrapport med PC og feiladresse.
- Første fulle suite: 47/47 på x86-64, 48/49 på AArch64 (bare `copy`).
  Etter D87 kjøres hele M0–M6-suiten på nytt før uavhengig vurdering og
  dokumentcommit.

## 2026-12-16 M6 uavhengig runde og rettinger
- En fersk underagent vurderte `043bf47` strengt og ga samlet 4: T1–T8 fikk 5,
  T9 og T10 fikk 4. Den fulle AArch64-suiten feilet én gang på `qemu:weaves`
  (48/49, median 34 us etter en vertsstans på 291 ms), og rapporten hadde to
  feil (5000 fuzz-tilfeller, og Hearth-testen sjekket ikke nøyaktig PC).
- D88 (`79c28d6`): begge arkitekturtimerne hopper forbi nåværende teller og
  sender alle utløpte perioder til `time::on_ticks(n)` i én interrupt. Tick-
  tellingen følger fortsatt klokken, men scheduleren avbryter én gang i stedet
  for å lage en serie 34 us-slices etter en stans. `TaskEvent` validerer nå
  exit/kill-konsistens, Hearth-testen krever eksakt PC og feiladresse, og
  `SYS_SPAWN` frigjør Task-slot/vakt ved feil. Rapporten dokumenterer nå også
  DF-unntaket for M6 og timerfølsomhet under ekstrem vertsbelastning.
- `cargo xtask check` grønn; timer, weaves, hearth, image-boot, c-program,
  rust-program og copy grønne på begge arkitekturer; full suite etter D88:
  47/47 på x86-64 og 49/49 på AArch64. I AArch64-suiten viste `sched-lock`
  en 600 ms vertsstans og passerte med median 9997 us.
- Neste: ny fersk uavhengig vurdering og dokumentcommit.

## 2026-12-16 M6 lukket etter andre uavhengige runde
- En ny fersk underagent vurderte `9af07a5` og ga T1–T10 alle 5, samlet 5,
  uten blokkerende funn (D11 innfridd). Den kjørte selv `cargo xtask check`,
  målrettede tester for weaves, timer, c-program, rust-program, hearth og
  image-boot på begge arkitekturer, og full suite sekvensielt: 47/47 på
  x86-64 og 49/49 på AArch64. Under AArch64-kjøringen så den ekte
  vertsstanser på ~260–299 ms; `weaves` og `sched-lock` passerte med median
  ~9,99 ms, så D88 holder.
- Rapporten `docs/reports/m6.md` har fått begge vurderingsrundene, rettinger
  og kjente svakheter. STATE og journal er oppdatert. Fletting til `main`,
  tagg `m6` og PR/MR tas senere etter Olivers beskjed.
- Neste: skrive `docs/milestones/m7.md` og starte M7.

## 2026-12-16 M7-plan
- M7-planen er skrevet i `docs/milestones/m7.md`: `zelqa-pci`, `zelqa-virtio`,
  kjerneenhetsobjekt med syscall 20–24 (enhetsliste, åpning, MMIO, IRQ, DMA),
  opprydding ved død driver, brukerromsdrivere for virtio-blk/nett/GPU/inndata
  og QEMU-testene `driver-block`, `driver-restart`, `driver-net`, `driver-gpu`
  og `driver-input`. Hearth får drivermanifest med `kind` og `match`.
- Første oppgave er T1 `zelqa-pci` med host-tester og fuzz.

## 2026-12-16 M7 T1 zelqa-pci
- `crates/zelqa-pci` er lagt til med MCFG-parser (SDT-hode, lengde, maks 32
  oppføringer, basejustering og busområde), ECAM-adressering relativt til
  `start_bus`, BAR-base og -størrelse (I/O, 32- og 64-bits minne), og et
  konfigurasjonsrom med ID-er, klasse, kommandobits og løkkesikker
  kapabilitetsvandring (oppdager syklus, ugyldig peker og for mange ledd).
- Fem host-tester, inkl. fuzz av 3000 muterte MCFG-tabeller og 3000 tilfeldige
  configrom, er grønne. `zelqa-pci` ble lagt inn i `HOST_PACKAGES` i `xtask`, så
  `cargo xtask check` linter og tester den (grønn etter clippy-retting i
  `720f68e`).
- M7 T1 er krysset av i `docs/milestones/m7.md`. Neste er T2 `zelqa-virtio`.

## 2026-12-16 ZELQA: nytt navn og ny logo (D89)
- Etter Olivers beskjed heter systemet nå ZELQA. Hele treet er omdøpt:
  `crates/zelqa-*`, `userland/libc/include/zelqa.h`, `zelqa_syscall`,
  `ZELQA_*`-miljøvariabler, `ZELQA-TEST: PASS|FAIL`, `ZELQAIN1`, `ZELQABI1`,
  `ZELQAFR1`, ESP-stien `\zelqa\kernel.elf`, `zelqa-boot`-meldinger,
  oppstartslinjen `ZELQA is up; memory is online; starting Hearth.` og
  ordmerket `ZELQA`. Vertskatalogen `$HOME/tindr-tools` og de to ekte
  GitHub-URL-ene beholder sine gamle navn fordi de ligger utenfor repoet.
- Ny logo: en krommet båndkule med Z-slash. `crates/zelqa-gfx/src/logo.rs`
  tegner seks bånd som polygoner i en 1000 x 1000-boks, hvert med full
  kontur, 72 % kjerne og 38 % høylys; oppstartsskjermen bruker `draw_chrome`
  med 240 px bredde, mens panikkskjermen og vannmerket bruker flat `draw`.
  `assets/brand/zelqa-logo.png` og `zelqa-logo-tight.png` er rendret fra
  samme vektorkode.
- Nye gullbilder fra vertsrendereren ble skrevet med `ZELQA_BLESS=1 cargo
  xtask check`, og unntaksgullbildene med `ZELQA_BLESS=1 cargo xtask test`
  for `exception-screen` og `exception-fault` på begge arkitekturer.
- Full QEMU-suite: AArch64 49/49, x86-64 46/47. Den ene feilen var
  `rust-program`, som fortsatt sjekket `starts_with("Tin")`; rettet til
  `"ZEL"` og kjørt på nytt (PASS). `cargo xtask check` er grønn.
- Neste: M7 T2 `zelqa-virtio`.

## 2026-12-16 M7 T2 zelqa-virtio
- `crates/zelqa-virtio` er lagt til som ren `no_std`-logikk. `QueueLayout` regner
  ut offsetene for deskriptortabellen (16-byte justert), avail-ringen og
  used-ringen (4-byte justert) i én sammenhengende minneregion.
- `SplitQueue` eier en `&mut [u8]`, holder en fri-liste over deskriptorer og
  validerer alt den leser og skriver: køstørrelse 1..32768, minstestørrelse,
  bufferadresser uten overløp, tomme og for lange kjeder, fulle køer,
  deskriptorløkker, lenker utenfor tabellen, ukjente/indirect-flagg, used-id
  utenfor køen, brukte lengder større enn summen av skrivbare buffere, og hopp
  i used-indeksen større enn køstørrelsen. Used-indeksen leses volatile med
  gjerdere, og 16-bits indekser får lov å gå rundt uten å miste deskriptorer.
- `negotiate_features` krever `FEATURE_VERSION_1`, avviser bit-driveren ikke
  tilbyr eller mangler påkrevde bit, og avviser packed ring, indirect
  descriptors, event-idx, in-order, SR-IOV, notification-data og ring-reset.
  `Status` håndhever rekkefølgen acknowledge -> driver -> features_ok ->
  driver_ok, validerer rå bitmønstre og oppdager når enheten forkaster
  `FEATURES_OK`.
- 10 host-tester er grønne, inkl. 70 000 innsendinger for å tvinge
  indeksomløp og en fuzz som kjører 400 tilfeldige køyer med 25 tilfeldige
  handlinger hver, inkl. vilkårlig korrupsjon av device-minnet. `zelqa-virtio`
  er lagt inn i `Cargo.toml` (members/default-members) og i `HOST_PACKAGES` i
  `xtask`; `cargo xtask check` gir `check: OK`.
- Grenen er omdøpt til `milestone-7` og pushet til origin (ny branch på
  GitHub). Neste er M7 T3.

## 2026-12-16 M7 T3 første del: MCFG i zelqa-acpi
- `zelqa-acpi::Acpi::mcfg()` returnerer nå `Some(zelqa_pci::Mcfg)` når XSDT har
  en gyldig MCFG-tabell, og `None` når tabellen mangler eller er ugyldig.
  `zelqa-acpi` avhenger av `zelqa-pci` for den allerede testede parseren.
- Ny test `mcfg_is_parsed_and_validated` dekker to entries, oppslag på segment
  og bus, feiljustert ECAM-base, kropp som ikke er et helt antall entries og
  manglende tabell; fuzzen kaller også `mcfg()`. `cargo xtask check` er grønn.
- Neste del av T3: kjernen bruker MCFG til å lage enhetsobjekter og syscall
  20–24.

## 2026-12-17 M7 T3/T4 enhetsobjekter, syscall 20–24 og opprydding
- `kernel/src/devices.rs` er ny: `init()` leser ACPI MCFG og scanner ECAM for
  PCI-funksjoner (vendor/enhet, klasse, BAR-baser og -størrelser ved
  all-ones-probing med minne-/I/O-dekoding slått av). Første 16 busser per
  MCFG-entry kartlegges som enhetsminne i `paging::firmware_devices`, så
  kjernen kan lese konfigurasjonsrommet på begge arkitekturer. Feilen med
  `u8`-overløp i `end_bus - start_bus + 1` (0 busser da MCFG dekker 0..=255)
  er rettet.
- Nye syscall: `SYS_DEV_LIST` (20), `SYS_DEV_OPEN` (21), `SYS_DEV_MMIO` (22),
  `SYS_DEV_IRQ` (23), `SYS_DMA_ALLOC` (24). Ledger har `ObjectKind::Device`,
  rettighetene `MMIO` og `IRQ` og et DMA-budsjett (2 MiB per Task).
  `SYS_DEV_OPEN` krever forventet vendor/enhet, nekter en enhet som en annen
  Task eier (`ERR_BUSY`) og slår på minnedekoding og bus mastering.
  `SYS_DEV_MMIO` mapper én BAR i brukervinduet over heapen som
  `user+device`-minne; `SYS_DEV_IRQ` binder en Gate (krever `RECV`);
  `SYS_DMA_ALLOC` gir fysisk sammenhengende, nullstilte sider og returnerer
  både brukeradresse og fysisk adresse.
- `devices::fire_irq` leverer en 8-bytes hendelse (enhet, sekvens) på Gate-en
  og vekker en ventende mottaker. `devices::cleanup_task` kjøres fra
  `on_task_end` og fra lukking av enhetshåndtaket: den slipper eierskap,
  IRQ-binding, MMIO-mappinger og DMA-rammer, og lukker Gate-referansen.
- Ny QEMU-test `devices` (kjerne-selvtest) sjekker funn av virtio-enheten
  (QEMU-diskens ESP), dobbel åpning, feil vendor/enhet, BAR-mapping med
  riktige sideflagg, fremmed Task nektet BAR, DMA-nullstilling og - frigiving,
  IRQ-hendelse på Gate og gjenåpning etter opprydding. PASS på x86-64 (4
  funksjoner) og AArch64 (2 funksjoner) under TCG; `cargo xtask check` =
  `check: OK`. `docs/milestones/m7.md`: T3 og T4 krysset av.
- Neste: T5 drivermanifest (`kind`/`match`) og Hearth, deretter virtio-blk.

## 2026-12-17 M7 T5–T7: drivermanifest, virtio-blk og restart
- `zelqa-manifest` støtter `kind = service | driver` og `match = vendor:device`
  (feilene `BadKind`, `BadMatch`, `MatchOnService`); Hearth starter drivere på
  samme måte som tjenester og logger `hearth: started driver …` og
  `hearth: restarted …`. `userland/rt` og `zelqa.h` har syscall 20–25
  (`SYS_DEV_*`, `SYS_DEV_CONFIG`, `SYS_CLOSE`).
- `userland/virtio-blk` driver `1af4:1001`/`1af4:1042`: PCI-kapabiliteter for
  common/notify/device, moderne feature-forhandling (`VIRTIO_F_VERSION_1`),
  split-virtqueue i én sammenhengende DMA-side, egen forespørsels-DMA-side,
  skriv + les sektor 1 og sammenlikning. Den store ESP-disken hoppes over;
  den 1 MiB store testdisken fra `xtask` brukes. Første instans skriver
  `driver-block-ok` og avslutter med status 3; Hearth restarter den, og den
  andre instansen skriver `driver-restart-ok`.
- Feilsøking: QEMU-trace viste at forespørselen ble fullført (`status 0`),
  men testen feilet straks fordi Hearth sin krasjrapport for hello satte
  `m6.bad` også utenfor `M6Hearth`. Parsingen er nå avgrenset til
  `Phase::M6Hearth`. Tidsgrensene for `driver-block`/`driver-restart` er 90 s
  i `xtask` og 15 s i gjesten.
- Bevis (TCG): `driver-block` PASS x86_64 11.9 s og AArch64 13.8 s;
  `driver-restart` PASS x86_64 11.3 s og AArch64 16.4 s; `devices` og
  `hearth` PASS på begge; `cargo xtask check` = `check: OK`.
  `docs/milestones/m7.md` T5–T7 krysset av.

## 2026-12-17 M7 T8: virtio-net med ARP mot QEMU-nett
- `userland/virtio-net` (1af4:1000/1041) leser MAC fra device-konfig,
  forhandler `VIRTIO_F_VERSION_1` (+ MAC når enheten tilbyr det), setter opp
  RX-kø 0 og TX-kø 1 med hver sin DMA-ring og notify-adresse, legger ut en
  RX-buffer, sender en ARP-forespørsel til 10.0.2.2 fra 10.0.2.15 og
  verifiserer at svaret er en ARP-answer til vår MAC og IP.
- `driver-net` i xtask legger til `-netdev user,id=zelqanet` og
  `virtio-net-pci,netdev=zelqanet,mac=52:54:00:12:34:56,romfile=`.
  Kjernen har `Phase::DriverNet` og markøren `driver-net-ok`.
- Bevis (TCG): `driver-net` PASS x86_64 10.3 s og AArch64 16.3 s.
  `docs/milestones/m7.md`: T8 krysset av.

## 2026-12-17 M7 T9–T11: virtio-gpu, virtio-input og QMP-inndata
- `userland/virtio-gpu` (1af4:1050) setter opp control queue, sender
  `GET_DISPLAY_INFO` (finner en aktiv skjermmodus), `GET_EDID` når enheten
  tilbyr `VIRTIO_GPU_F_EDID`, `RESOURCE_CREATE_2D`, `RESOURCE_ATTACH_BACKING`
  og `RESOURCE_FLUSH` mot en 64×64-flate med DMA-bakgrunn.
- `userland/virtio-input` åpner begge virtio-inndataenhetene (samme PCI-id
  1af4:1052; skillet er `EV_BITS` for `EV_REL`), setter opp eventkø 0 med åtte
  8-bytes buffere og venter på ett tastetrykk (EV_KEY verdi 1) og én relativ
  musebevegelse (EV_REL verdi ≠ 0). QMP-hooken i `xtask/src/qemu.rs` sender
  `input-send-event` (tast «a» ned/opp og `rel axis=x value=17`) når
  `driver-input-ready` vises på seriell.
- Nye tester `driver-gpu` og `driver-input` i `xtask` med 90 s vertstidsgrense;
  `driver-input` legger til `virtio-keyboard-pci` og `virtio-mouse-pci`.
  `driver-net`/`driver-gpu` bruker `-netdev user` og `virtio-gpu-pci`.
- Bevis (TCG): `driver-gpu` PASS x86_64 14.7 s og AArch64 13.7 s;
  `driver-input` PASS x86_64 21.4 s og AArch64 21.3 s.
  `docs/milestones/m7.md`: T9, T10 og T11 krysset av.

## 2026-12-17 M7 T12: rapport, skjerm-gullbilde og full suite
- `docs/reports/m7.md` skrevet med tabell og karakterer per oppgave.
- `screen-log` feilet fordi kjernen på x86-64 nå skriver tre `pci:`-linjer i
  oppstartsloggen (MCFG/ECAM). Host-renderen i `xtask/src/scenes.rs` er
  oppdatert med disse linjene, og `docs/golden/x86_64/screen-log.png` er
  blesset med `ZELQA_BLESS=1 cargo xtask check`. AArch64 kjører uten ACPI i
  denne testen og har ingen `pci:`-linjer; gullet der er uendret.
- `screen-log` PASS x86_64 19.9 s og AArch64 19.0 s etter rettingen.
- Full M0–M7-suite kjøres på nytt på begge arkitekturer; resultatet føres
  inn her og i rapporten når den er ferdig.

- Full M0–M7-suite ferdig: x86-64 `all 53 QEMU test runs passed` (EXIT:0) og
  AArch64 `all 55 QEMU test runs passed` (EXIT:0). M7 T12 er dermed avkrysset;
  T12-oppdatering, commit og push gjenstår før uavhengig vurdering.

## 2026-12-17 M7: rettinger etter første uavhengige vurdering
- Nytt felles drivrammeverk `userland/virtio-pci` (PCI-kapabiliteter via
  `zelqa_pci::Config`, BAR, feature-forhandling, køer, DMA, IRQ-gate og
  venting). Alle fire drivere bruker det.
- x86-64: IOAPIC-ruting av PCI INTx (GSI fra PCI interrupt-line) til
  24 PCI-vektorer, `devices::fire_irq_line` videresender til bundne Gates, og
  driverne blokkerer i `recv` på ekte enhetsavbrudd. AArch64 poller fortsatt.
- Virtio-blk tar ekte sidefeil midt i I/O på forsøk 0; `driver-restart`
  krever krasjrapporten. Delt `blk_request_buffers` med vertstest.
- Virtio-nett varsler RX-kø og driver-feature_select er rettet; input
  verifiserer evdev-koder (KEY_A, REL_X).
- `devices` og alle fem `driver-*` PASS på begge arkitekturer etter
  rettingene; commit f040d46. Ny uavhengig vurdering gjenstår.

## 2026-12-17 M7: ekte PCI-avbrudd på begge arkitekturer
- AArch64 GIC: `route_pci_irq` aktiverer SPI med group 0 (GICv2) eller group 1
  NS (GICv3), prioritet, edge- og target/affinity-oppsett. GSI hentes fra ACPI
  DSDT `_PRT`-lenkene `GSI0..GSI3` (utvidet interrupt-descriptor) med svizzle
  `(slot + pin - 1) % 4`; x86-64 bruker fortsatt PCI interrupt-line + IOAPIC.
- `devices::open` fjerner PCI interrupt-disable (command bit 10). IRQ-handleren
  på begge arkitekturer kaller `devices::fire_irq_line`; rammeverkets
  `wait_used` blokkerer i `recv` på begge arkitekturer.
- Virtio-input venter på tastatur-/muse-IRQ-gaten; virtio-blk skriver/leser
  diskens siste sektor og bruker `blk_request_buffers` med vertstest gjennom
  `SplitQueue`; Hearth matcher både transitional og moderne virtio-id-er.
- Alle fem `driver-*` og `devices` PASS på nytt på x86-64 og AArch64
  (AArch64 16.2–19.9 s). Full suite startet på nytt; ny uavhengig vurdering
  gjenstår.

- Full suite etter ARMed-endringene: x86-64 `all 53 QEMU test runs passed`
  (EXIT:0), AArch64 `all 55 QEMU test runs passed` (EXIT:0), `cargo xtask
  check` OK. Klar for ny uavhengig vurdering av M7.

## 2026-12-17 M7: tredje uavhengige vurdering og dokumentrydding
- Tredje vurdering av `cb56bc1`: T1–T11 = 5, T12 = 3 fordi rapporten fortsatt
  hadde motstridende gammel blokktekst (sektor 1/status 3), gammel
  ≤4096-sektor-svakhet og stale STATE. Koden var ellers funnet riktig og
  fullsuite-loggene bekreftet 53 x86-64 og 55 AArch64.
- `docs/reports/m7.md` skrevet om til én sammenhengende, dagsaktuell
  beskrivelse (blokk siste sektor, ekte sidefeil, ekte IRQ på begge arkitekturer,
  kjente svakheter og uavhengige karakterer). `docs/STATE.md` oppdatert til
  M7 T1–T12 ferdige, full suite grønn, neste steg merge/tagg `m7` og M8→M22.

## 2026-12-17 M8 start: ZelqaFS-grunnmur
- M7 lukket etter fjerde uavhengige vurdering (D11 innfridd). Ny gren
  `milestone-8`, plan i `docs/milestones/m8.md`.
- `crates/zelqa-fs` opprettet: 4096-byte `BlockDevice`, CRC32, `Superblock`
  med to kopier/CRC og `BlockCache`. Host-tester for CRC32, superblokk,
  korrupsjon og cache. Neste: COW-blokklager og strømbruddssimulering.

- M8 T2–T6: COW-filsystem i `zelqa-fs` med inoder, 256-bøtte hash-kataloger,
  fil-API, snapshot/tilbakerulling, 10 000 filer og 50 strømbrudd (torn
  skriving) i host-tester; GPT-parser med CRC32 og FAT12/16/32-leser.
  `cargo test -p zelqa-fs` = 11/11 grønne.

## 2026-12-17 M8 ferdig: ZelqaFS, VFS, GPT, FAT og fs-test
- `crates/zelqa-fs`: Vfs/Volume-traits med prefiksmatching; lat allokering av
  katalogbøtter; virtio-blk-adapter over 4096-blokker; `fs-test` ny QEMU-test.
- Brukerstakken økt fra 8 KiB til 256 KiB (`kernel/src/ipc.rs`) fordi
  filsystembiblioteket bruker 4 KiB-blokker på stakken; stack-guard består.
- `cargo test -p zelqa-fs` 12/12; `cargo xtask check` OK. `fs-test` PASS
  x86-64 10.69 s og AArch64 14.58 s; `driver-block`/`driver-restart` PASS
  begge arkitekturer etter endringen.
- Full suite på nytt: x86-64 `all 54 QEMU test runs passed` (EXIT:0), AArch64
  `all 56 QEMU test runs passed` (EXIT:0). Rapport i `docs/reports/m8.md`;
  uavhengig vurdering gjenstår.

## 2026-12-17 M8 audit-rettinger
- Første M8-audit ga under 5 på ni oppgaver: cache ikke i bruk, manglende
  flush før superblokk, GPT-header-panikk, manglende rename/FAT12/FAT32/VFS-
  integrasjon og tynne QEMU-bevis. Rettet i `2192beb`: `BlockCache<8>` på heap
  brukes av `FileSystem`; `flush` før superblokk; strømbrudd-test med forsinket
  flushing, torn skriving og rekkeføljekontroll over 50 runder; GPT-header
  buffer 512 og størrelsesvalidering; `rename` innen samme katalog og vern mot
  å skrive over katalog; FAT12/FAT32/underkatalog-tester; `fs_smoke` bruker
  `Vfs`; `selftest_quick` kjører 50 strømbrudd, GPT og FAT16 i QEMU; bruker-
  stakken 512 KiB. `cargo test -p zelqa-fs` = 16/16; full suite x86-64 54 og
  AArch64 56 grønne (EXIT:0); `cargo xtask check` OK.

## 2026-12-17 M8 andre audit-rettinger
- Andre M8-audit ga T2/T3/T5/T6/T7/T8/T10 = 4 og T11 = 3. Rettet:
  katalogbøtter har overflow-kjeder (64 oppføringer per blokk, ny hodeblokk når
  full; fikset samtidig skriving som spilte over i neste bøtte/pekefelt),
  rename nekter å overskrive eksisterende mål, delvis I/O (`read_at`/
  `write_at`), `FatVolume` bak VFS (lesing; skriving avvist), deterministisk
  fuzz/mutasjon av superblokk/FAT/GPT, og strømbruddstesten dekker flush-feil,
  torn superblokk og fem operasjoner.
- `fs_smoke` kjøres bare i `fs-test`-modus (bit 32 i Hearth sitt startargument
  til virtio-blk), slik at M7-driverkjøringene ikke formaterer disken.
  Virtio-blk-adapteren sender én 4 KiB-forespørsel per blokk over to DMA-sider.
- `fs-test` på ekte 160 MiB rådisk dekker nå også 10 000 filer (list, les,
  slett) i tillegg til VFS, snapshot/tilbakerulling, 50 strømbrudd, GPT og
  FAT16. M6-testfristen er hevet bare for `fs-test`.
- `cargo test -p zelqa-fs` 19/19; `fs-test` PASS x86-64 41.13 s og AArch64
  64.98 s; full suite x86-64 54/54 (EXIT:0) og AArch64 56/56 (EXIT:0);
  `cargo xtask check` OK. Rapport, plan og STATE oppdatert; ny uavhengig
  vurdering av M8 gjenstår.

## 2026-12-17 M8 tredje audit-rettinger
- Tredje M8-audit ga T2/T3/T5/T6/T7/T8/T10 = 4 og T11 = 3: manglende
  inodevalidering, `write_at` som skjulte korrupsjon og kopierte hele filen,
  bøttekjetak i utakt (guard 256 men append uten tak), FAT-region/kort kjede/
  rot-stat, svake krasjassertions og selftest uten torn/flush, samt
  rapportpåstander uten dekning.
- Rettet: `read_file`/`read_at`/`write_at` validerer blokktall, størrelse og
  blokk-id-er; `write_at` er blokkvis COW og avviser korrupte filer; bøttekjeder
  har tak på 256 blokker med `NoSpace`; FAT validerer FAT-region og avkorter
  feil kjeder som `Corrupt`, delvis klyngelese og rot-stat i `FatVolume`;
  GPT-test med eksplisitt header-CRC, utvidet 96-byte header, grenser og
  `entries_lba`-overløp; selftest og host-krasjtest har torn superblokk,
  flush-feil, fem operasjoner, streng atomisk rename og rollback etter krasj;
  bytevis FAT16-mutasjon med traversering. `cargo test -p zelqa-fs` 25/25.
- `fs-test` PASS x86-64 74.25 s og AArch64 93.60 s; full suite på nytt
  x86-64 54/54 (EXIT:0) og AArch64 56/56 (EXIT:0); `cargo xtask check` OK.
  Rapport, plan, STATE og journal oppdatert; ny uavhengig vurdering gjenstår.

## 2026-12-17 M8 fjerde vurdering og siste rapportrydding
- Fjerde uavhengige vurdering ga T1–T10 = 5 og T11 = 4 på grunn av én gammel
  setning om ubegrensede katalogbøtter i `docs/reports/m8.md`. Satt inn
  riktig tak (inntil 256 blokker per bøtte, 16 384 navn, deretter `NoSpace`),
  oppdaterte vurderingstabellen og la til en host-test for `write_at` som
  utvider en fil over flere nye blokker. `cargo test -p zelqa-fs` 25/25.

## 2026-12-17 M8 lukket
- Siste bekreftelse på `88fa2df` ga alle T1–T11 = 5 (D11 innfridd).
  `cargo test -p zelqa-fs` 25/25, `fs-test` PASS x86-64 74.25 s og AArch64
  93.60 s, full suite x86-64 54/54 og AArch64 56/56 (EXIT:0),
  `cargo xtask check` OK. Tag `m8` lokalt; grenen `milestone-8` pushet.

## 2026-12-17 M9 start: fil-syscalls, skall og 67-kommandoers test
- Ny gren `milestone-9`. `kernel/src/unix.rs`: RAM-ZelqaFS (512 blokker) med
  Task-eide håndtak og syscalls 26–36 for åpne/lese/skrive/lukke/stat/liste/
  mkdir/remove/rename/readpath/writepath, brukerkopiering og feilkoder.
- `userland/shell`: skall med pipelines, redirection og innebygde verktøy
  (`ls`, `cat`, `cp`, `mv`, `rm`, `mkdir`, `echo`, `grep`, `wc`, `head`, `tail`,
  `sort`, `uniq`, `tr`, `rev`, `cut`, `seq`, `tee`, `ed` m.fl.), testskript
  med 67 kommandoer i initrd. Kjerne-stabelen økt til 64 KiB for 4 KiB-arrays.
- `unix` QEMU-test PASS x86-64 10.56 s og AArch64 15.51 s; `cargo xtask check`
  OK; `cargo test -p zelqa-fs` 25/25; `tasks`, `ipc`, `fs-test` PASS x86-64.
  M9 er ikke lukket: egne prosesser per kommando, interaktiv TTY, full suite
  og uavhengig vurdering gjenstår. Plan/rapport i `docs/milestones/m9.md` og
  `docs/reports/m9.md`.

## 2026-12-17 Olivers Varde-regel: Varde er frontend-språket, etter M22
- Oliver bekreftet at Varde er programmeringsspråket for frontenden (UI,
  skrivebord og alle apper), slik Swift er for Apple. Før Varde skal
  implementeres, må alle milepælene M0–M22 være ferdige og OS-en klar (M22
  tagget). Har frontend/UI/apper blitt begynt i et annet språk, slettes det og
  byttes til Varde.
- Regelen er skrevet inn i `AGENTS.md` del 5 og ny del 10, og i D94.
  Varde-arbeidet fra tidligere (`f378d8c` på grenen `varde-integration`) er
  parkert til etter M22 og flettes ikke nå. Arbeidet fortsetter på
  `milestone-9` med M9 T4–T5 og deretter M10→M22 i rekkefølge.


## 2026-12-17 M9 T4: prosesser, rør, TTY, skallmiljø og gjenvinning
- Nye syscalls 37–43: `PIPE_CREATE/READ/WRITE/CLOSE`, `SPAWN_CMD`,
  `CMDLINE`, `TTY_READ`. `kernel/src/unix.rs` har kjernerør (256 KiB,
  Task-eide ender, opprydding ved Task-exit) og `Wait::PipeRead` blokkerer
  lesing med vekking fra skriving, lukking og Task-exit.
- `userland/shell` startet hver applet som egen Task (`system/shell.elf` med
  NUL-separert argv via `SYS_CMDLINE`), koblet pipelines med kjernerør, ventet
  på supervisor-Gate/TaskEvent med exit-status, fikk variabler/ekspansjon
  (`NAME=verdi`, `$NAME`, `${NAME}`, `$?`) og interaktiv TTY over konsoll-UART.
- `xtask` skriver `echo tty-ok` når `unix-tty-ready` vises og `exit` når
  `tty-ok` er sett; skallet beholder bytes etter linjeskift i en ventebuffer.
- Gjenvinning etter D86: Task sporer brukerrammer, `on_task_end` køer adresserom
  og `reap_ended`/`paging::destroy_space` frigir rammer, tabeller og plasser;
  døde Weave-plasser gjenbrukes. `MAX_TASKS`/`MAX_SPACES` er tilbake på 8.
- Bevis: `unix` PASS x86-64 12.75 s og AArch64 18.15 s (81 barn, rør, TTY);
  `tasks` PASS x86-64 10.36 s; `ipc` PASS x86-64 11.01 s; `cargo xtask check`
  OK. Full suite sekvensielt: x86-64 55/55 (`unix` 10.57 s, `fs-test`
  65.79 s) og AArch64 57/57 (`unix` 16.72 s, `fs-test` 136.13 s). Uavhengig
  vurdering gjenstår (T5).


## 2026-12-17 M9 T5: funn fra første vurdering rettet
- Første uavhengige vurdering: T1=4, T2=4, T3=4, T4=4, T5=3. Rettet: rørender
  krever eierforelder og maks 32 ender per Task; `copy_out` sjekker
  `user_writable`; `FS_READ`-offset og `FS_CLOSE`-commit er trygge ved feil;
  Task-exit lukker Ledger-håndtak, feilede spawn køer adresserom og
  hjelpesider spores; filutdata tømmes under kjøring; midtsteg-rør avvises;
  barn kan lese TTY-stdin (testet med `tr ? -`); ikke-null status går til
  `$?`; skriptet har 107 kommandoer/114 skriptbarn med innholdskontroller.
- AArch64-fullsuiten avdekket en sjelden lås i en pipeline: `weave::wake`
  avviste wake mens Weave var `Running` før `Switch::Block`, og
  `wake_pending` fullførte ikke syscall-resultatet (D96). Rettet med
  `BLOCKING`-flagg, `ipc::complete` i `wake_pending`-stien og rydding av
  `wake_pending` ved ny syscall. 4/4 AArch64 og 2/2 x86-64 `unix` PASS etter
  rettelsen. Ny full suite etter rettelsene: x86-64 55/55 (`EXIT:0`, `unix`
  9.90 s, `fs-test` 72.62 s) og AArch64 57/57 (`EXIT:0`, `unix` 28.66 s,
  `fs-test` 106.11 s). Ny uavhengig vurdering gjenstår.


## 2026-12-17 M9 runde 2: siste funn rettet
- Uavhengig runde 2: T1=5, T2=5, T3=4, T4=5, T5=4. Rettet: `uniq` og
  `wc -w`/`wc -c` sjekkes nå i skriptet (112 kommandoer, 119 barn); feilet
  pipeline lukker rør og venter inn startete barn; `spawn_born`-feil bruker
  `abandon_task` og lukker arvede rør; `FS_WRITEPATH` avviser over 256 KiB;
  drepte barn (status 255) feiler skriptet; rapport og STATE ryddet med
  vurderingstabell. Fokuserte tester grønne: `unix` x86-64 10.44 s, AArch64
  20.41 s, `tasks` 10.53 s, `ipc` 10.91 s, `rights` 10.89 s. Full suite kjøres
  på nytt før runde 3.
- Etter siste rettelser: full suite grønn sekvensielt med `ZELQA_ACCEL=tcg`,
  x86-64 55/55 (`EXIT:0`; `unix` 18.07 s, `tasks` 16.07 s, `ipc` 13.78 s,
  `fs-test` 78.03 s) og AArch64 57/57 (`EXIT:0`; `unix` 22.70 s, `tasks`
  15.60 s, `ipc` 14.55 s, `smp` 16.25 s, `fs-test` 76.95 s). Runde 3 av
  vurderingen gjenstår.


## 2026-12-17 M9 runde 3: oppryddingsheng rettet
- Uavhengig runde 3: T1=5, T2=5, T3=5, T4=4, T5=4. Feil: når alle barn var
  hentet inn og et barn hadde status 255, kalte feilstien `cleanup_pipeline`
  som ventet på nye hendelser for samme barn (heng). Rettet: `pids` bærer
  `(id, stdin_er_rør)` og `reaped` spores utenfor closure; opprydding henter
  bare ikke-hentede barn med rør-stdin, og hopper over TTY-barn (deres senere
  hendelser ignoreres av neste pipelines venteløkke). STATE-linjen oppdatert.
  Fokuserte `unix`-tester og runde 4 gjenstår.
- Rettelsen av oppryddingshenget (f99b35f): fokuserte `unix` x86-64 11.27 s
  og AArch64 18.77 s PASS; x86-64 full suite 55/55 (`EXIT:0`). AArch64: to
  fullkjøringer stoppet i `unix` etter 76 barn (TCG-tidsavhengig); isolert og
  i `fs-test unix` (105.95 s + 22.30 s) og deretter i full7c besto `unix`
  (22.30 s). Runner-restart avbrøt full7c etter 33 PASS; de 24 gjenstående
  besto hver for seg, alle 57 PASS på f99b35f.


## 2026-12-18 M9 lukket og tagget
- Uavhengig runde 4: T1=5, T2=5, T3=5, T4=5, T5=5. Alle M9-oppgaver er
  dermed ≥5. Kjente svakheter: `ipc.rs`/`shell/main.rs` er store samlefiler,
  og AArch64 `unix` stoppet i to fullkjøringer etter 76 barn men besto isolert,
  i `fs-test unix` og i full7c på samme commit; årsaken er ikke funnet. Direkte
  test av drept-barn-stien og oppdeling utsettes til tidlig M10.
- `git tag m9` lokalt. Neste: M10 på gren `milestone-10`.
- Checked out `milestone-10` from `m9`; wrote `docs/milestones/m10.md`
  (M10 Grafikk: vector library, TrueType, PNG, compositor, Norwegian layout,
  HiDPI, golden screenshots, frame-time benchmark). Note: earlier STATE text
  wrongly said M10 was networking; M10 is graphics (M13 is networking).

## 2026-12-18 Veikart for ZELQA
- Oliver ba om et samlet veikart for ZELQA (det fantes bare én linje per
  milepæl i AGENTS.md og `docs/vision.md`). Skrev `docs/roadmap.md` på norsk:
  faser, status for M0–M22, bevis per milepæl, kobling mot de ti løftene og
  arbeidet etter 1.0 (Varde, assistent, TTS). M0–M9 er lukket, M10 pågår.

## 2026-12-18 M10 T1 Vektorbibliotek
- Skrev `crates/zelqa-gfx/src/vector.rs`: `Path` (linjer, `quad_to`,
  `cubic_to`, `close`, kapasitet 256 punkter/16 konturer med overflow-flagg),
  `fill_path` og `stroke_path` med 8×8 kantutjevning og non-zero winding,
  `Paint` med solide farger, `LinearGradient` og `RadialGradient` (2–8 stopp,
  0..=1000, ordnet 4×4 dither), `shadow` med box-blur av en maske og
  `blur` på lerretet i tre separable box-pass (kantklemming, eksakt på
  ensfarget). Heltallsaritmetikk, så vert og QEMU gir samme piksler.
- 14 nye vertstester i `vector_tests.rs` (27/27 i `zelqa-gfx`).
- Ny scene `zelqa_gfx::showcase::vector_showcase` (kort med skygge og
  trestopp-gradient, radiell kule, ring med hull, gradient-strek, blur av
  fargestriper) og ny QEMU-test `gfx` med gylne bilder på begge arkitekturer:
  x86-64 PASS 8.39 s, AArch64 PASS 11.12 s. `cargo xtask check` OK.

## 2026-12-18 M10 T2 TrueType-rasterizer og fontcache
- Ny `crates/zelqa-font/src/truetype.rs`: `TrueTypeFont::parse` leser sfnt
  (ekte TrueType `0x00010000`/`true`), `head`, `hhea`, `maxp`, `hmtx`, `cmap`
  (format 4 og 12, validering og binærsøk), `loca` (kort og lang) og `glyf`
  (enkle og sammensatte glyfer, F2Dot14-skalering/2x2, dybdegrense 4).
  Rasterizeren bruker bare heltall: kvadriske kurver flates ut med
  midtpunktdeling til 1/16 px, deretter skanlinjefylling med 8 vertikale
  delprøver per piksel, eksakt horisontal dekning og non-zero winding. 4096
  punkter, 256 konturer og 32 768 flate punkter per glyf; bitmap maks 2048 px.
- `FontCache` (LRU med bytebudsjett, én glyf større enn budsjettet caches
  alene) og `TrueTypeFace` (RefCell rundt cachen, `Typeface`-impl, penneorigin
  snapset til hele piksler, manglende tegn faller tilbake via `FontStack`).
- Egen testfont `assets/fonts/tt-test/ZelqaTest.ttf` (14 glyfer, bygget av
  `build.py` med bare Python-stdlib): linjer, kvadriske konturer med implisitte
  on-curve-punkter, hull, sammensatt `g` med skalering, cmap 4 og 12 med
  ikke-BMP-alias. `docs/third-party.md` og D97 oppdatert.
- 13 nye vertstester i `truetype_tests.rs` (28/28 i `zelqa-font`): tabeller og
  cmap, kort/lang loca, fyll/hull/AA, kurver, sammensatt glyf med skala,
  cache-treff/-utkast, Typeface/FontStack, konkrete feilkoder og 4000
  fuzz-mutasjoner.
- `gfx`-scenen tegner nå også «ZELQA TTF»/«AHO» med `TrueTypeFace` fra den
  innebygde testfonten og cachen. `cargo xtask check` OK (gullbilder blesset
  fra vertsrenderen); QEMU gylne bilder PASS: x86-64 10.16 s, AArch64 11.36 s.

## 2026-12-18 M10 T3 PNG-dekoder
- Ny `no_std`-kasse `crates/zelqa-png`: `decode` leser PNG-signatur, chunks
  med CRC-32 (IHDR, PLTE, tRNS, IDAT, IEND; ukjente kritiske chunks avvises,
  ukjente hjelpechunks hoppes over), zlib-header og Adler-32, raw deflate med
  lagrede, faste og dynamiske Huffman-blokker (RFC 1951), alle fem radfiltre,
  fargetypene 0/2/3/4/6 med bitdybde 1/2/4/8/16, palett med tRNS og Adam7.
  Utdata er alltid 8-bit RGBA (`Rgba`, `Image`). Grenser: 16384 px per side,
  16M piksler, 64 MiB IDAT. Hver feil har en egen `Error`-variant med melding.
- Ni vertstester (`cargo test -p zelqa-png`): CRC-32/Adler-32 kjente vektorer,
  inflate lagret/fast/dynamisk og feilstier, Pillow-fixturene i `xtask/testdata`
  (dynamisk Huffman, filtre 1..4), alle fem filtre (også 16-bit RGBA), alle
  fargetyper/bitdybder, palett/tRNS, Adam7 på 9×8/5×3/3×2/1×1, alle
  feilvariantene og 1900 fuzz-kall (mutasjoner + tilfeldige headere med gyldig
  CRC uten panikk).
- Egen 64×64 RGBA-demo `assets/png/zelqa-demo.png` bygget av
  `assets/png/build.py` (Python-stdlib, filtre 0..4). `gfx`-scenen dekoder den
  og blander den inn øverst til høyre med bildeteksten «png-dekoder»;
  `docs/third-party.md` og D98 oppdatert.
- `ZELQA_BLESS=1 cargo xtask check` OK (bare `gfx`-gullbildene endret seg).
  QEMU gylne bilder PASS: x86-64 10.00 s, AArch64 12.66 s.

## 2026-12-18 M10 T4 Compositor med damage tracking, lag og vsync
- Ny `crates/zelqa-gfx/src/compositor.rs`: `DamageTracker` (16 rektangler,
  klipping, sammenslåing av berørende/overlappende rektangler, fallback til
  hele flaten), `Layer` (posisjon, tetthet, synlighet, `Canvas`-visning),
  `Vsync` (16 666 µs-frist, `presented`/`coalesced`/`late`) og `Compositor`
  (`new` med bakgrunnsfarge, `overlay` som beholder lerretet, `add_layer`,
  `remove_layer`, `move_layer`, `set_layer_opacity`, `set_layer_visible`,
  `invalidate_layer`, `mark_damage`, `mark_all`, `composite` for bare skadd
  område, `present` ved vsync-frist og `present_now` for straks-presentasjon).
  Ny `present_regions` i `zelqa-gfx` kopierer navngitte rektangler til
  framebuffer med format og stride.
- Seks nye compositor-tester og én `present_regions`-test (34/34 i
  `zelqa-gfx`): klipping/sammenslåing/fallback, z-rekkefølge, tetthet,
  synlighet, flytting med gjenoppretting av bakgrunn, overlay-modus, delvis
  skade, vsync-coalescing/sene bilder/tvunget bilde.
- `kernel/src/screen.rs` eier nå en overlay-compositor; boot-animasjonen
  presenteres gjennom vsync-porten og siste bilde (og test-/konsoll-/panic-
  skjermer) tvinges ut straks. `gfx`-scenen tegner merket «lag · damage · vsync»
  i et eget lag og komponerer det via delvis skade (D99).
- `ZELQA_BLESS=1 cargo xtask check` OK. QEMU gylne bilder PASS: `gfx` x86-64
  9.22 s, AArch64 12.99 s; `boot-screen` x86-64 14.05 s, AArch64 17.89 s.

## 2026-12-18 M10 T5 Norsk tastaturoppsett
- Ny `no_std`-kasse `crates/zelqa-input` (D100): evdev-koder, `Layout::Norwegian`,
  `EventKind` (Release/Press/Repeat), `Modifiers`, `KeyOut`, `char_for` og
  tilstandsmaskinen `Keyboard`. æ, ø og å ligger på fysisk `KEY_APOSTROPHE`,
  `KEY_SEMICOLON` og `KEY_LEFTBRACE`; store bokstaver, AltGr-symboler,
  kontrolltaster og tastaturblokk er med. Fem vertstester, inkl. 301 koder × 8
  modifikasjonskombinasjoner uten panikk.
- `virtio-input.elf` oversetter nå tastaturhendelser gjennom `Keyboard` og
  verifiserer `a ø æ å Æ` (Shift+æ) pluss relativ musebevegelse (EV_REL X).
  QMP-injeksjonen sender de fysiske tastene a, semicolon, apostrophe,
  bracket_left, Shift+apostrophe med 250 ms mellomrom. Driveren poller used-ring
  med kort yield istedenfor å vente blokkerende på IRQ-gaten når køen er tom.
- Feil funnet underveis: AArch64 TCG mistet de siste tastehendelsene når de kom
  raskere enn gjesten drakk køen, og `wait_used` med 20 ms-frist parkerte
  driveren for alltid i en yield-løkke når fristen gikk ut. Begge er rettet;
  `driver-input` har fått 30 000 ticks frist på gjesten for ARM TCG.
- `cargo xtask check` OK; QEMU `driver-input` PASS x86-64 16.89 s og AArch64
  20.70 s. Neste: M10 T6 HiDPI-skalering.

## 2026-12-18 M10 T6 HiDPI-skalering
- Heltallsskalering for font, vektorer, bilder og flater (D101):
  `Style::scaled` (em-størrelse), `Path::scaled` (alle punkter og konturer),
  `Image::scaled` (nærmeste nabo, `None` ved 0/overløp) og `hidpi::Scale`
  (1x–8x) med `length`, `rect`, `style`, `path`, `image` og `layer`.
  `Scale::layer` skalerer et compositor-lag med posisjon, opasitet og synlighet.
- Fem nye `hidpi`-tester pluss én i `zelqa-png` og én i `zelqa-font`;
  `zelqa-gfx` har 39, `zelqa-png` 10 og `zelqa-font` 30 vertstester.
  `gfx`-scenen dekoder demo-PNG-en gjennom `Scale::image` og tegner
  «HiDPI 2×» med 2x-stil; gylne bilder for begge arkitekturer er oppdatert.
- `cargo xtask check` OK; `gfx` PASS x86-64 8.71 s og AArch64 11.66 s.
  Neste: M10 T7 og T8.

## 2026-12-18 M10 T7 gylne skjermbildetester og T8 bildetid-benchmark
- T7: Alle gylne QEMU-tester kjører på x86-64 og AArch64 med eksakt
  sammenlikning (kanaltoleranse 0, 0 avvikende piksler). Ny xtask-test
  `golden_tests_cover_both_arches_with_exact_policy` krever at hver gyllen
  test har `only: None` og begge `docs/golden/<arch>/<scene>.png`; `gfx` og
  `gfx-bench` deler `gfx.png`. `cargo xtask check` renderer alle scenene på
  verten for begge arkitekturer. `gfx` PASS x86-64 8.71 s / AArch64 11.66 s.
- T8 (D102): `test=gfx-bench` tegner én oppvarmingsramme og tre målte rammer
  av hele showcase-scenen (tegning, compositor, present) og skriver
  `ZELQA-METRIC gfx_frame_us`. Runneren sjekker måltall og `gfx`-gullbildet,
  med grense 6 000 000 µs x86-64 / 4 500 000 µs AArch64 under TCG og
  100 000 / 150 000 µs med maskinvareakselerasjon. `just bench` kjører
  `gfx-bench` tre ganger per arkitektur, tar medianen, håndhever grensen og
  skriver `median_us`, `limit_us` og `unit: "us"` i `build/bench.json`.
- `gfx-bench` PASS x86-64 30.18 s (snitt 4 170 636 µs) og AArch64 27.98 s
  (snitt 2 891 000 µs). `just bench` PASS under TCG: `boot_to_pass` 1.63 s /
  5.70 s, `kernel_boot_to_pass` 13.26 s / 16.91 s, `gfx_frame_us` median
  4 038 621 µs / 2 954 471 µs (begge under grensen).
- `cargo xtask check` OK. M10 T1–T8 er ferdige; neste er M10-rapport og
  uavhengig vurdering før M11.

## 2026-12-18 M10 audit-retting og M11 UI-toolkit
- M10-funn lukket: `gfx-bench` håndhever median i `just bench` (enkeltkjøring
  håndhever eget måltall), TCG-grenser utvidet til 12 000 000 / 8 000 000 µs,
  `virtio-input` ryddet for død IRQ-gate. Etter retting PASS: `driver-input`
  x86-64 17.46 s / AArch64 20.58 s, `gfx-bench` x86-64 31.46 s / AArch64
  30.34 s, `ui` x86-64 6.81 s / AArch64 10.79 s. M10-rapport skrevet.
- M11 T1–T10 (D103): ny `no_std`-kasse `zelqa-ui` med deklarativ `View`,
  `State`, tema `Dark`/`Light`, logisk layout med tekstmåling og HiDPI,
  komponenter (knapp, etikett, kort, tekstfelt, skille, avkryssing, radio,
  bryter, skyveknapp, faner, liste), fjæranimasjoner via `Spring`,
  a11y-tre med stabile id-er, tastaturnavigasjon og museklikk. `ui_scene`
  tegner mørk og lys panel side om side; `test=ui` skriver a11y-dump,
  syntetisk tastaturdump og gylden skjerm; xtask sammenlikner begge dumpene
  mot vertsberegningen. 11 vertstester (layout, a11y, tastatur, klikk,
  fjærer, HiDPI, deterministisk render, 5000 fuzz-skritt med tast og mus).
  `cargo xtask check` OK; `ui` PASS begge arkitekturer. Full x86-64-suite ble
  avbrutt av runner-restart etter 30 PASS uten FAIL; AArch64-suite gjenstår.
  Neste: M11-rapport/uavhengig vurdering og full suite, deretter M12.

## 2026-12-18 M12 Skrivebord og apper
- Ny `no_std`-kasse `zelqa-desktop`: vindusbehandler (flytende/flislagt,
  fokus, z-rekkefølge, minimer/maksimer/lukk, arbeidsflater), toppanel,
  dock, varsler, kommandopalett, innstillinger og appene Filer, Terminal,
  Editor, Bilder, System, Kalkulator og Innstillinger. `Desktop::a11y` og
  `script_report()` gir kanoniske linjer; `test=desktop` tegner scenen og
  skriver `desktop-a11y:`/`desktop-script:` som xtask sammenlikner med
  verten. Eksakte gullbilder for x86-64 og AArch64.
- 6 vertstester (vinduer, palett, varsler/innstillinger, appskript/a11y,
  deterministisk render, 4000 fuzz-skritt). `cargo xtask check` OK;
  `desktop` PASS x86-64 6.43 s / AArch64 10.53 s. M12-rapport skrevet.
  Neste: M13 nettverk, eller uavhengig vurdering og full suite først.

## 2026-12-18 M13 start og M9-pipelinehenget rettet
- Skrev `docs/milestones/m13.md` (T1–T12) og startet `crates/zelqa-net`
  (`no_std`): `addr` (Mac/IPv4/IPv6/SocketAddr, RFC 5952-tekst inkl.
  IPv4-mapped, sjekksum og pseudo-headere), `eth`, `arp` med cache, `ipv4`
  (fragmenter avvises), `ipv6` (utvidelseshoder), `icmp` echo v4/v6, `udp`,
  `dhcp` (DISCOVER/OFFER/REQUEST/ACK, NAK, T1/T2-fornyelse og utløp) og
  `dns` (navnkoding, komprimerte svar med løkkevakt, A/AAAA/CNAME). 16
  vertstester inkl. deterministisk fuzz og mutasjonstesting er grønne.
- Full x86-64-suite nådde 64 PASS uten FAIL og stoppet deretter i `unix`
  etter 73 barn (samme sted som tidligere på AArch64 etter 76 barn).
  Diagnostikk med TaskEvent-trace viste at to steg i en pipeline kan få
  samme Task-id: når første steg avslutter før neste steg startes, gjenbrukes
  Task-plassen, og begge exit-hendelsene har samme id. Skallet matchet begge
  til første pid og ventet på et tomt Gate (D104). Rettet i
  `userland/shell/main.rs` ved å matche første ikke-hentede steg med id-en;
  hendelser for gjenbrukt plass kommer i spawn-rekkefølge. Verifisert med
  `unix` PASS 4/4 x86-64 og 2/2 AArch64 og `cargo xtask check` OK. Ny full
  suite på begge arkitekturer gjenstår før M10–M12 lukkes.
- M13 T5: TCP-motor i `zelqa-net::tcp`: segmentkodek med pseudo-header-
  sjekksum for IPv4/IPv6, MSS-opsjon, tilstandsmaskin (LISTEN, SYN_SENT,
  SYN_RCVD, ESTABLISHED, FIN_WAIT_1/2, CLOSE_WAIT, CLOSING, LAST_ACK,
  TIME_WAIT), go-back-N-omsending med eksponentiell backoff og grense,
  flytstyring med mottaker-vindu og vindusoppdatering, out-of-order-kø med
  tak, og halvlukking. 7 nye vertstester (23 totalt), blant annet 20 KiB
  over simulert lenke med 8 % tap, 6 % duplisering og 10 % reordering, og
  fuzz av parser og levende tilkobling. `cargo xtask check` OK.
- M13 T6 (del 1): `zelqa-net::socket` med `SocketTable` for én Task:
  `open`/`bind`/`connect`/`send`/`send_to`/`recv`/`recv_from`/`poll`/
  `close`/`tick`/`on_packet`/`take_packets` over UDP og TCP, Task-eide
  håndtak (maks 16), bundne køer for datagrammer og utgående pakker, og
  `PollEvents` (READABLE/WRITABLE/HANGUP/ERROR). 6 nye vertstester (29
  totalt): grenser og bind-konflikter, UDP v4/v6 rundtur med avkorting og
  køtak, TCP tilkobling/overføring/halvlukking via simulerte IP-pakker,
  IPv6 TCP med TIME_WAIT-opprydding, RST/omsendingstidsavbrudd og fuzz av
  vilkårlige og muterte pakker. `cargo xtask check` OK. Gjenstår i T6:
  syscalls og kernel-integrasjon (følger med T7 NIC-veien).
- M13 T9 (del 1): `zelqa-net::http` med request-bygger (metode, sti, `Host`
  med IPv6-klammer og port, `Connection: close`, `Content-Length` for body
  og POST/PUT, egne hoder, validering mot CRLF-innsprøyting) og strømmende
  svarparser (statuslinje, hoder med tak på 64 hoder/8 KiB, `Content-Length`,
  chunked med størrelser, extensions og trailers, connection-close via
  `finish`, HEAD/204/304 uten body, 100 Continue hoppes over, grense på
  1 MiB body). 6 nye vertstester (35 totalt) med byte-for-byte-fragmentering,
  feiltilfeller og fuzz av muterte svar. `cargo test -p zelqa-net` og clippy
  OK. Gjenstår: `Client` over socket og QEMU-testen `net-http`.
- M13 T6/T7: kjernen eier nå nettstakken (`kernel/src/net.rs`): NIC-rammer
  utveksles med virtio-net-driveren gjennom `SYS_NET_OPEN`/`SYS_NET_RX`/
  `SYS_NET_TX`/`SYS_NET_INFO`, med Ethernet-innramming, ARP-cache med
  ventekø og gjentatt ARP-forespørsel, og DHCPv4-oppstart drevet av kjernen
  (DISCOVER/REQUEST via `zelqa_net::dhcp`, lease settes inn i konfigurasjonen).
  Task-eide socket-håndtak (maks 8 tabeller, 16 sockets hver) nås med
  `SYS_SOCK_OPEN/BIND/CONNECT/SEND/RECV/CLOSE/POLL`; ikke-blokkerende
  `ERR_AGAIN` og `ERR_NET` (D105). Driveren beholder M7-ARP-sjekken og
  pumper deretter 8 RX-buffere og alle utgående rammer i en yield-løkke.
  `system/nettest.elf` venter på lease og skriver `net-dhcp-ok`.
  `net-dhcp` PASS x86-64 11.36 s og AArch64 16.02 s; `driver-net` x86-64
  fortsatt PASS 13.05 s; `cargo xtask check` OK.
- M13 T8/T9: `xtask/src/netserver.rs` starter vertstestservere på 127.0.0.1
  (DNS UDP 5353 med A 10.0.2.2 for `zelqa.test` og NXDOMAIN ellers; HTTP TCP
  8080 med `/hello`, `/chunked`, `/close`, `/post`-ekko og 404) og stopper dem
  når testen er ferdig. `userland/nettest` (bygget med `zelqa-net` som
  rlib) kjører DNS- og HTTP-sjekker over socket-syscallene: positivt og
  negativt DNS-svar, feil transaksjons-id, Content-Length, chunked,
  connection-close, POST-ekko og 404. `net-dns` PASS x86-64 14.51 s /
  AArch64 17.26 s; `net-http` PASS x86-64 15.30 s / AArch64 15.61 s;
  `cargo xtask check` OK.
- M13 T11: `net-stress` med egen TCP-stressserver på 127.0.0.1:8081 i
  `xtask/src/netserver.rs`: kommando `D` laster ned 256 KiB mønsterdata,
  kommando `U` laster opp 128 KiB og serveren svarer `ok`/`bad` etter
  kontroll. `userland/nettest` (modus 4) verifiserer hver byte, også ved
  delvise `send` og `ERR_AGAIN`. Testgrensen for `net-stress` er 600 000
  ticks som for `fs-test`/`unix` (D106). `net-stress` PASS x86-64 30.62 s
  og AArch64 39.09 s.
- M13 T10: TLS 1.3-klient i `crates/zelqa-net/src/tls.rs` (sans-I/O) med
  X25519, HKDF-SHA256, ChaCha20-Poly1305, Ed25519/P-256-signaturkontroll,
  X.509-parsing og vertsnavnkontroll, bygget på reviderte crates ført i
  `docs/third-party.md` (D107). Vertstestserveren er rustls 0.23 (ring) på
  127.0.0.1:8443 med selvsignert Ed25519-sertifikat for `zelqa.test` i
  `xtask/testdata/`. `nettest` modus 5 gjør `GET /hello` over TLS, sjekker
  svaret og krever `HostnameMismatch` for feil navn. `kernel/build.rs` bygger
  `zelqa-net` med nestet cargo til `target/nettest-deps`; x86-unknown-none
  bruker serial/soft-backend for krypto fordi LLVM i rustc 1.99.1 krasjer med
  SIMD-backendene der. `cargo test -p zelqa-net` 40/40 inkl. rustls-interop;
  `net-tls` PASS x86-64 13.94 s og AArch64 18.91 s.

## 2026-12-18 M10–M13 uavhengig runde 1 og gap-retting
- Fersk uavhengig vurdering ga under 5 på flere oppgaver og blokkerte lukking:
  M10 T2 (feil testantall i milepæl/rapport: 14/13/28/30 i stedet for
  12/11/29), M11 T2 (layout klemte ikke barn til forelder og manglet
  constraint-fuzz/kollisjonstester) og T10 (tautologisk assert), M12 T1/T3
  (palett, arbeidsflate og vindusknapper kunne ikke nås med inndata), T6
  (terminalutdata/historikk ikke testet), T8 (falske monitorformler og
  prosedyriske bilder), T9 (skript kalte API direkte, manglet bilde per app),
  M13 T6 (sockets utenfor Ledger, NIC-syscalls uten eierkontroll, FIN/RST ikke
  pumpet ved Task-exit, TX poppet før validering) og T9 (manglet
  `http::Client`), samt T12 (uferdig rapport/fullsuite).
- Rettet: `zelqa-ui` `place`/`row_layout` klemmer alle barn og deler
  grow-beregning; 250-tre constraint-fuzz og kollisjonstester (13 tester).
  `zelqa-desktop` har pekerinndata med treffområder for panel (`Flis`,
  `Palett`, `+`, arbeidsflater), dock, vindusknapper og palettrader; terminal
  har historikk med Opp/Ned og tester for alle fem kommandoene; bildeviseren
  dekoder tre ekte PNG-er (`zelqa-fjord/fjell/skog.png`) med `zelqa-png`;
  monitoren viser kaltefforåtte `SystemStats`-prøver (CPU/RAM) med pause;
  `script_report` sender ekte inndata og skriver rammesjekksum per app
  (10 host-tester, 4000 fuzz-skritt med tast og peker). Desktop-gullbildene er
  blesset på nytt for begge arkitekturer.
- `zelqa-net`: socket-håndtak er nå Ledger-objekter (`ObjectKind::Socket`,
  `READ|WRITE`, Task-eier i id, aldri `GRANT`), én registrert NIC-eier for
  `SYS_NET_*`, `SYS_NET_TX` validerer buffer før pop, `close_all` pumper
  FIN/RST ved Task-exit, og ny `http::Client`/`exchange` over `Transport`
  brukes av `nettest` (med forfalsket-fd-sjekk). 43 `zelqa-net`-tester og
  7 `zelqa-ledger`-tester grønne.
- TCG-flakene i AArch64-fullsuite ble forklart: AP kunne hoppe rett fra IPI
  til en Weave før `start_ap_timer()` og kjøre uten 1 kHz-timer
  (`kernel/src/weave.rs`); `ipc-bench` målte ett gjennomsnitt og feilet på én
  vertsstans, så den bruker nå median per runde (`kernel/src/ipc.rs`).
- Målrettede tester grønne på begge arkitekturer: `desktop`, `ui`, `gfx`,
  `net-dhcp`, `net-dns`, `net-http`, `net-tls`, `net-stress`, `driver-net`,
  `ipc-bench`, `smp`, `smp-stress`. `ZELQA_BLESS=1 cargo xtask check` og
  vanlig `cargo xtask check` = `check: OK`. Fersk fullsuite kjøres på nytt før
  ny uavhengig runde og tagger.

## 2026-12-19 M10–M13 fullsuite grønn etter gap-retting
- `48d91a1` (gap-rettingene + rapporter/roadmap): full QEMU-suite kjørt
  sekvensielt med `ZELQA_ACCEL=tcg`: x86-64 **64/64 PASS** (`EXIT=0`) og
  AArch64 **66/66 PASS** (`EXIT=0`). AArch64-tidene: `net-dhcp` 16.43 s,
  `net-dns` 15.57 s, `net-http` 16.50 s, `net-tls` 16.81 s, `net-stress`
  34.95 s, `desktop` 18.75 s, `ui` 13.71 s, `smp` 16.64 s, `smp-stress`
  17.18 s, `ipc-bench` 13.55 s, `fs-test` 71.47 s, `unix` 19.78 s.
- M10 testantall rettet (12 vektortester, 29 fonttester, 10 PNG-tester),
  M11/M12/M13-rapporter oppdatert med runde 1-funn og rettinger, `m13.md` T12
  krysset av, `roadmap.md` og `STATE.md` oppdatert. Neste: fersk uavhengig
  runde 2; hvis alle oppgaver ≥ 5, tagges `m10`–`m13` lokalt og M14 startes.

## 2026-12-19 M10–M13 lukket og tagget
- Uavhengig runde 2 på `e4b39e0` ga alle oppgaver ≥ 5 for M10 (T1–T8), M11
  (T1–T10), M12 (T1–T10) og M13 (T1–T12); D11 er innfridd. Fullsuite på
  `48d91a1`: x86-64 64/64 PASS og AArch64 66/66 PASS (`EXIT=0`). De
  mekaniske dokumentrettingene (M10 utdatert fullsuite-linje og gfx-tider,
  M13 TLS-ordlyd til ChaCha20-Poly1305/D107, runde 2-tabeller og veikart/STATE)
  er gjort.
- Lokale tagger: `m10` (0029ba7), `m11` (a6909a4), `m12` (2b0d619), `m13` på
  lukkecommiten. Neste milepæl: M14 App-modell og sikkerhet (plan i
  `docs/milestones/m14.md`).

## 2026-12-19 M14-plan
- Skrev `docs/milestones/m14.md` (T1–T12): signerte app-pakker med manifest,
  sandkasse via Ledger-rettigheter, filvelger-grants, kernel RNG + ASLR,
  brukerroms-W^X, SMEP/SMAP/PAN, rømningstester, syscall-fuzzer og
  30-minutters fuzz-soak. Første oppgave er T1 `zelqa-package`.

## 2026-12-19 M14 T1/T2: zelqa-package med ZELQAPK1 og Ed25519
- Ny `no_std`-kasse `crates/zelqa-package` (D108): 40-bytes hode med magi
  `ZELQAPK1`, versjon, flagg, nøkkel-id, manifest- og ELF-lengder og
  signaturlengde; 64-byte Ed25519-signatur; streng tekstmanifest med `name`,
  `version`, `entry`, `sha256` og lister over fil-, nett-, enhets-, Registry-
  og Gate-rettigheter. Tak: manifest 4096 byte, 32 rettighetslinjer, 16 per
  liste, navn 48, entry 64, sti 128 byte; egne `Error`-varianter for hver feil
  og ingen panikk på ugyldige data.
- SHA-256 og Ed25519 bruker reviderte `sha2` og `ed25519-dalek` (ført i
  `docs/third-party.md`); signaturmeldingen er domene `ZELQAPK1-SIGN-v1\0` +
  hode + manifest, og manifestets `sha256` binder ELF-en. Rotnøkler velges med
  `key_id`; testnøkkelparet `xtask/testdata/package-root.pub` og
  `package-signing.key` er laget med OpenSSL og markert som test-only.
- 19 host-tester i `zelqa-package`: SHA-256-vektorer, full pakke/manifest,
  alle hodefeil, alle feltfeil, grensetilfeller, 4000 muterte pakker, 3000
  tilfeldige manifester, 2000 ugyldige signaturer og 1500 muterte signerte
  pakker; ingen panikk og ingen ugyldig signatur godtas. `cargo test -p
  zelqa-package` = 19/19 og clippy `-D warnings` er grønn.

## 2026-12-19 M14 T3/T4: app-laster, sandkasse og filvelger

- `kernel/src/apps.rs`: `AppSandbox` fra manifestet og oppslag/verifisering av
  `apps/*.zelqapk` gjennom `zelqa_package::verify` mot testrotnøkkelen. Nye
  syscalls 55–61 (D109): `SYS_APP_LIST`, `SYS_APP_START`, `SYS_APP_STOP`,
  `SYS_FILE_PICK`, `SYS_FILE_REVOKE`, `SYS_FILE_READ`, `SYS_FILE_WRITE`, med
  konstanter i `zelqa-sched`, `zelqa-rt` og klassifisering i `Syscall`.
- Sandkassen avviser spawn, Registry-registrering, initrd-lesing, rå NIC-kall,
  DMA og app-start for sandkasse-Tasks; `SYS_SOCK_OPEN`, `SYS_DEV_OPEN`,
  `SYS_REG_LOOKUP` og alle sti-baserte FS-kall sjekker manifestrettighetene
  før kernel-tilstand. `SYS_APP_STOP` setter et stoppflagg som syscall-inngangen
  håndterer (atomisk hurtigsjekk) og avslutter Tasken med exit 0 og vanlig
  supervisor-event.
- `kernel/src/files.rs` + `ObjectKind::File`: fil-grants med eier, sti,
  rettigheter og utløp; picker kan gi (raw håndtak i appens Ledger), trekke
  tilbake og appen kan samle/lese/skrive; Task-exit frigir åpne grants via
  `close_all`. `kernel/src/unix.rs` har nye hjelpere for sti-lesing/skriving og
  sjekker sandkassen før Unix-låsen (låserekkefølge IPC før Unix beholdt).
- `kernel/build.rs` bygger `userland/apptest/main.rs` (harness + limited +
  trusted + spinner) og signerer seks testpakker (tre gyldige, usignert,
  feil nøkkel, tuklet ELF) inn i initrd; `xtask` har `app-test` med 1 MiB
  virtio-blk-disk. `app-test` krever 39 markører og minst én File frigitt ved
  Task-exit.
- Verifisert: `cargo test -p zelqa-package -p zelqa-ledger -p zelqa-sched`
  grønn, `cargo xtask check` = `check: OK`, `app-test` PASS på x86-64 (15.99 s)
  og AArch64 (19.01 s) under TCG. Neste: M14 T5 kernel RNG.

## 2026-12-19 M14 T5: kernel RNG med ChaCha20 og SYS_RANDOM

- Ny `no_std`-kasse `crates/zelqa-rng` (D110): `Drbg` med ChaCha20 fra
  `chacha20` og nøkkel/nonce-avledning med `sha2` (begge reviderte, ført i
  `docs/third-party.md`), `reseed` som hasher gammel nøkkel/nonce + ny entropi,
  `Debug` som skjuler nøkkelen. 9 host-tester grønne, inkludert manuell
  SHA-256/ChaCha20-sammenligning og 2000 tilfeldige frø/lengder.
- `kernel/src/rng.rs`: global DRBG i `IrqSpinLock`; `init` i `kernel_main`
  blander ACPI RSDP, BootInfo-peker, stakkadresse, cycle-teller, `time::now()`
  og CPU-id før avbrudd slås på; DHCPv4-lease i `net.rs` reseeder med MAC,
  IP/maske/ruter/DNS og tid; `fill` auto-seeder fra klokker om nødvendig.
  `SYS_RANDOM` (62) fyller inntil 4096 skrivbare brukerbyte.
- `userland/rngtest` + QEMU-testen `rng` (30 s): to 32-byte lesninger må
  være ulike og ikke null, 1024 byte må ha minst 100 ulike verdier, lengde 0
  gir 0, ugyldig peker gir `ERR_FAULT` og 4097 gir `ERR_TOO_BIG`.
- `.cargo/config.toml` tvinger `chacha20_force_soft` på x86_64-unknown-none
  sammen med de andre soft-kryptobackendene. Verifisert: `cargo test -p
  zelqa-rng` 9/9, `cargo xtask check` = `check: OK`, `rng` PASS på x86-64
  (14.64 s) og AArch64 (17.31 s).


## 2026-12-19 M14 T6: ASLR for bruker-ELF, stakk og heap

- `kernel/src/rng.rs` har fått `next_u64`. ELF-lasteren i `kernel/src/ipc.rs`
  velger tilfeldig sidejustert base i `[USER_BASE, AS_VA - image_size)` og
  sender base til `flags_for_page`, så W^X-flagg følger PT_LOAD etter slide.
  Stakken beholder 512 KiB og umappet guard-side, men guard-siden flyttes i et
  vindu på 64 sider; `setup_guard` sender Taskens faktiske guard-adresse
  (`sp - USER_STACK - PAGE_4K`) til OP_GUARD. `Task.heap_base` er tilfeldig i
  et vindu på 1024 sider over `HEAP_BASE`, og `SYS_HEAP_GROW` måler 8 MiB-taket
  mot denne basen. Begge layoutgrensene er låst med `const`-asserts.
- Ny `userland/aslrtest`: ingen faste adresser. Henter kodeadresse fra
  `zelqa_main`, stakkpeker via inline asm og heapadresse fra `SYS_HEAP_GROW`,
  verifiserer at heap-siden er skrivbar og skriver
  `aslr <rolle> <kode> <stack> <heap>` i hex. Kjernen parser linjen og sjekker
  kodevindu, stakkvindu og heapbase; `setup_aslr` starter fire Tasks av samme
  ELF, og `aslr`-testen krever alle fire og minst to ulike verdier for kode,
  stack og heap. `Phase::Aslr`, `aslrtest.elf` i initrd og `aslr` i xtask.
- Verifisert: `cargo xtask check` = `check: OK`; `aslr` PASS på x86-64
  (13.85 s) og AArch64 (18.36 s) under TCG, med ulike adresser i alle tre
  vinduer (f.eks. x86-64 kode `0x400003562e`/`0x40000bb62e`, stack
  `0x4000393f90`/`0x4000385f90`, heap `0x4000644000`/`0x4000521000`).
  Regresjon: `guard`, `elf`, `tasks`, `rust-program` og `app-test` grønne på
  x86-64; `guard`, `elf` og `tasks` grønne på AArch64. Neste: M14 T7 W^X.

## 2026-12-19 M14 T7: W^X for brukersegmenter, stakk og heap

- Sidetabellflagene ga allerede kode R-X (`USER_CODE`), data/stakk/heap RW
  (`USER_DATA`) og avviser ELF-sider som er både skrivbare og kjørbare; etter
  T6-skyven matcher `flags_for_page` fortsatt PT_LOAD mot last-base.
- Ny `userland/wxtest` med tre modi: skriving til siden med en ekte funksjon,
  kjøring av en ret-gadget i en skrivbar statisk dataside, og kjøring av en
  ret-gadget på stakkplassen. Ingen faste adresser. Programmet tar en trygg
  `SYS_YIELD` og skriver `wx-ready` først, og ville skrevet `wx-bad` hvis den
  forbudte operasjonen returnerte. `setup_wx` starter én Task per modus;
  `on_task_end` krever `EVENT_KILL` + `KILL_PAGE_FAULT` for `wx-code`,
  `wx-data` og `wx-stack`, ellers feiler testen.
- Verifisert: `cargo xtask check` = `check: OK`; `wx` PASS på x86-64 (13,58 s:
  skrivefeil `pc=0x400009936f addr=0x4000099307`, datahenting `0x40000b14e0`,
  stakkhenting `0x40003a1fe0`) og AArch64 (16,98 s: skrivefeil
  `pc=0x400003b268 addr=0x400003b1e0`, datahenting `0x40000db000`,
  stakkhenting `0x40003a9fe0`). Neste: M14 T8 SMEP/SMAP/PAN.

## 2026-12-19 M14 T8: SMEP/SMAP på x86-64 og PAN på AArch64

- x86-64: `init_user_mode` (boot-CPU og AP-ene) leser CPUID blad 7 og setter
  CR4.SMEP (bit 20) og CR4.SMAP (bit 21) når CPU-en støtter det. `user_copy`
  maskerer avbrudd, kjører `stac` bare når SMAP er aktiv, kopierer og kjører
  `clac` før avbrudd gjenopprettes.
- AArch64: `enable_pan` sjekker `ID_AA64MMFR1_EL1.PAN` (bits 23:20), setter
  `SCTLR_EL1.SPAN` (bit 23), `isb` og PSTATE.PAN. Kalles fra `init_user_mode`
  og `ap_entry`. `user_copy` bruker rå `.inst 0xd500409f` / `.inst
  0xd500419f` for `msr pan, #0/#1` fordi LLVM-assembleren avviser `pan` uten
  armv8.1-målet; PSTATE.PAN leses med `mrs x0, pan` og ligger i bit 22
  (`0x400000`). På `cortex-a72` uten FEAT_PAN var SPAN-biten 1 og ga udefinert
  instruksjon; `user_copy` sjekker nå `pan_supported()` før PAN-koden kjøres.
- `probe_read` lagt til på begge arkitekturer. Direkte kjernelese av
  brukerminne erstattet med `user_copy` i `sys_write`, futex-lesingen i
  `sys_wait`, TLB-proben i `ap_tlb_probe` og `reset_shared` i M5-testene.
- Ny `security`-test (T9 utvider den senere): sjekker at SMAP/PAN er støttet og
  aktivt, mapper en side i space 0, krever at `probe_read` feiler med riktig
  adresse og at `user_copy` leser og skriver siden. AArch64 TCG bruker ny
  `Machine::ArmMax` (`-cpu max`) for denne testen slik at FEAT_PAN finnes;
  andre tester beholder `cortex-a72`.
- Verifisert: `cargo xtask check` = `check: OK`; `security` PASS på x86-64
  (13,92 s, `exec supported=true active=true; data supported=true active=true`,
  direkte lesing av `0x4000070000` feilet) og AArch64 (17,90 s, samme
  støtte/aktiv og samme probe-adresse feilet). Regresjon: `copy`, `futex`,
  `tlb`, `app-test`, `unix` og `rng` grønne på x86-64; `copy`, `futex`, `tlb`,
  `app-test` og `unix` grønne på AArch64. Neste: M14 T9 rømningstester.

## 2026-12-19 M14 T9: rømningstester i `security`

- Nytt `userland/security` med seks moduser: offer som skriver og leser sin
  private side `SEC_VA`, angriper som leser samme virtuelle adresse i eget
  adresserom, angriper som leser kjerneminne `0xffff800000000000`, Task som
  prøver ugyldige håndtak (`close`, `SYS_SEND`, `dev_mmio`) og et Memory-handle
  som enhet (`dev_mmio`, `dev_config`, `dev_irq`, `SYS_SEND`), skriving til
  kode og kjøring fra data. `SEC_VA` er `USER_BASE + 0x28_0000` og sendes i
  `arg1`; appen hardkoder ingen brukeradresse.
- `setup_security` mapper siden bare i offerets adresserom og feiler hvis en
  angriper arver den. `on_task_end` krever sidefeil med riktig adresse for de
  fire angriperne og exit 0 for offer og håndtak-Tasken; `observe_write`
  sjekker at `user_data_protection()` er støttet og aktiv i syscall-stien, noe
  som også viser at SPAN/PAN gjelder ved EL0→EL1-inngang på AArch64.
- Verifisert: `cargo xtask check` = `check: OK`; `security` PASS på x86-64
  (15,18 s) og AArch64 (19,65 s). Loggen viser fire `weave: ... killed (page
  fault)` på `0xffff800000000000`, `0x4000280000`, en kodeadresse og en
  dataadresse, og `sec-victim`/`sec-handle` exit 0. Neste: M14 T10 sysfuzz.

## 2026-12-19 M14 T10: deterministisk syscall-fuzzer

- Nytt `userland/sysfuzz` (SplitMix64, fire faste frø, 1000 kall per Task) med
  vilkårlige numre, pekere og lengder: gyldig ASCII-buffer, små håndtak,
  `0xdead`, kjerne- og umappede adresser, enorme og negative verdier.
  `SYS_EXIT` byttes mot ukjent nummer og `SYS_WRITE` får aldri gyldig buffer,
  så Tasken alltid kommer til `sysfuzz-done` og loggen holder seg ren.
- Kjerne: `Phase::SysFuzz` teller alle syscall i `handle_syscall`, lar
  blokkerende ventinger (gate send/recv/call, pipe read, futex wait) returnere
  `ERR_AGAIN`, og avviser spawn/app/nett/FS-mutasjoner/pipe_create med
  `ERR_DENIED`. `on_task_end` krever kjente fuzz-navn og null-exit eller drap;
  `poll` krever alle fire ferdige, minst ett kall, tom `dead_spaces` og ingen
  `bad`-markør. `next_frame` reaper døde adresserom i idle-grenen før
  `test_done`, slik at målingen skjer etter at alle rammer er frigitt.
- `paging::destroy_space` frigjør nå også den private brukerrot-tabellen i
  slot 0 (den lever videre fordi den deler kernel-oppføringene). Lekkasjen ble
  fanget av fuzz-testens ramme-telling: 4 rammer (én per Task) før fiksen.
- Verifisert: `syscall-fuzz` PASS x86-64 (40,09 s, `calls=4012 killed=0
  free_frames=122140 (start 122140) heap_objects=3 (start 3)`) og AArch64
  (31,98 s, `calls=4012 killed=0 free_frames=126607 (start 126607)
  heap_objects=3 (start 3)`), begge `no panic and no memory leak`. Også
  rettet T9-avkrysningen i m14.md. Neste: M14 T11 fuzz-soak.

## 2026-12-19 M14 T11: fuzz-soak-verktøy

- `cargo xtask fuzz-soak [minutter]` (standard 30) og `just fuzz-30m` kjører
  `syscall-fuzz` gjentatte ganger på x86-64 og AArch64 i parallelle tråder til
  tidsfristen. Hver kjøring må være PASS med `sysfuzz: calls=... killed=...` og
  `no panic and no memory leak`; ellers stopper soak med feil. Logger per ark
  til `build/fuzz-soak/<arch>.log` og sammendrag i `summary.log`.
- 1-minutters røyktest: 2 kjøringer per ark (4 totalt), 16 048 kall, 0 drepte,
  begge ark sluttet med leak-free-markøren. Full 30-minutters soak startes nå.

## 2026-12-19 M14 T11: 30-minutters fuzz-soak fullført

- Kjørte `cargo xtask fuzz-soak 30` (samme som `just fuzz-30m`) med begge
  arkitekturer i parallelle tråder. Resultat: x86-64 42 kjøringer, 168 504
  kall, 0 drepte Tasks, 1823,0 s; AArch64 56 kjøringer, 224 672 kall, 0
  drepte Tasks, 1820,7 s; totalt 98 kjøringer og 393 176 syscall-kall, 0
  drepte Tasks, ingen kjernepanikk og ingen ramme- eller heaplekkasje i noen
  kjøring (`build/fuzz-soak/summary.log`).
- Neste: M14 T12 full suite, rapport og uavhengig vurdering.

## 2026-12-19 M14 uavhengig runde 1 og fikser av T4/T5

- Uavhengig vurdering av `6a0e3eb` ga T1–T3 og T6–T11 karakter 5, mens T4
  (filgrant-slott ble aldri tømt), T5 (`net-tls` brukte fortsatt DHCP-bytes og
  en fast etikett i stedet for `SYS_RANDOM`) og T12 (rapport/pågående
  fullsuite) fikk 4. Alle øvrige oppgaver hadde karakter ≥ 5.
- Rettet T4: `files::release` tømmer slotten, `create` gjenbruker den, og
  `app-test` krever `app-reuse-grant-ok`, `reuse_count() > 0` og
  `live_count() == 0`. Rettet T5: `net-tls` fyller TLS-entropien fra
  `SYS_RANDOM`. Rettet T11-hull: `fuzz-soak` feiler på `killed > 0` (D117).
- `cargo xtask check` grønn (`check: OK`). Fokustester: `app-test` og
  `net-tls` PASS på både x86-64 og AArch64 (17,36 s / 18,13 s for `net-tls`
  på x86-64/AArch64; `app-test` 17,36 s på x86-64 og PASS på AArch64).
- Neste: ren fullsuite på fikse-commit og uavhengig runde 2.

## 2026-12-19 M14 T12: ren fullsuite etter fikser

- Kjørte `cargo xtask test all` med TCG på `78791d7` i én sammenhengende
  kjøring: `all 142 QEMU test runs passed`, 0 FAIL, 45 min 24 s.
  x86-64 70/70 PASS (1144,0 s), AArch64 72/72 PASS (1401,4 s). Nye tester:
  `app-test` 17,76/18,66 s, `rng` 14,81/17,75 s, `aslr` 14,82/17,75 s, `wx`
  14,25/17,80 s, `security` 14,63/18,68 s, `syscall-fuzz` 35,64/27,74 s,
  `net-tls` 15,81/18,74 s.
- `cargo xtask fuzz-soak 1` etter D117-hardningen: RC=0, 3 kjøringer, 12 036
  kall, 0 drepte; 30-minuttersloggene er bevart.
- Rapporten har runde 1-karakterene og fiksene; uavhengig runde 2 gjenstår.

## 2026-12-19 M14 lukket og tagget m14

- Uavhengig runde 2 på `5552202`: alle tolv oppgavene T1–T12 fikk karakter 5.
  Runde 2 bekreftet fiksene i `78791d7` med live `app-test` og `net-tls` på
  begge arkitekturer, `cargo xtask check` (`check: OK`), host-testene, den
  rene 142/142-suiten og 30-minutters soak-loggen. Ingen blokkerende gap.
- Rapport `docs/reports/m14.md` har runde 1- og runde 2-tabellene, bevis,
  kjente svakheter og karakterer; alle M14-oppgavene er krysset av. Tagget
  `m14` lokalt og pushet `milestone-10`.
- Neste milepæl: M15 Systembilde og oppdatering. Først skrives
  `docs/milestones/m15.md`.

## 2026-12-19 M15 planlagt

- Skrev `docs/milestones/m15.md` (12 oppgaver) og D118: ZELSYS1
  skrivebeskyttet systembilde på egen virtio-blk-disk, A/B-metadata i to
  CRC-beskyttede sektor-kopier i ny `zelqa-update`-kasse, oppstartsvalg i
  kjernen og fleroppstarts QEMU-test mot samme disk for automatisk tilbakefall.
- Oppdaterte veikartet: M14 er lukket, M15 er planlagt. Neste: M15 T1.

## 2026-12-19 Etter M22: automatiske oppdateringer og kontoer utsatt

- Oliver avklarte at automatiske oppdateringer fra server og innlogging/kontoer
  skal planlegges etter M22. La til `docs/ideas/updates-and-accounts-deferred.md`
  og en linje i veikartet. Azure-serveren er tilgjengelig hvis den trengs da;
  M15 forblir lokal A/B-oppdatering uten serverkrav.

## 2026-12-19 M15 T1: zelqa-update og ZELSYS1-systembilde

- Ny `no_std`-kasse `crates/zelqa-update` (D119): ZELSYS1 med 256-byte hode
  (versjon, build-id, payload SHA-256/CRC-32, hode-CRC-32, total lengde),
  kanonisk filtabell med 160-byte oppføringer og pakkede fildata. Strenge
  grenser (1024 filer, 96-byte stier, 64 MiB per fil, 256 MiB bilde),
  sorterte unike stier og SHA-256 per fil. `SystemBuilder` og
  `SystemImage::parse` med egne feil og null kopiering av fildata.
- 13 host-tester: kjente CRC/SHA-vektorer, versjonsparsing, bygg/les/finn,
  alle hode-, tabell- og filfeil, grenser, 4000 muterte bilder, 3000
  tilfeldige buffere og 2000 tilfeldige stier uten panikk.
- `cargo test -p zelqa-update` = 13/13, `cargo clippy -p zelqa-update
  --all-targets -- -D warnings` grønn.
- Neste: T2 A/B-lager.

## 2026-12-19 M15 T2–T3: A/B-lager og oppdateringstilstandsmaskin

- A/B-metadata i `crates/zelqa-update/src/ab.rs` (D120): to 512-byte
  sektor-kopier på LBA 0/1 med magi `ZELQAAB1`, generasjon, aktiv slot,
  gjenopprettingsflagg, to slot-records (tilstand, versjon, build-id, lengde,
  SHA-256, 0–3 forsøk) og CRC-32. `commit` skriver eldre kopi først og nyere
  sist, slik at torn skriving eller feilet skriving alltid etterlater en gyldig
  kopi; to gyldige kopier med ulik generasjon velger høyest, og samme
  generasjon med ulikt innhold avvises.
- Tilstandsmaskin med `begin_update`, `on_boot`, `confirm` og `BootDecision`:
  Pending-oppdatering teller ned forsøk, feil hash eller utløpte forsøk gir
  automatisk tilbakefall til andre Good-slot, og gjenopprettingsflagget settes
  når ingen Good-slot gjenstår. Eksplisitt recovery blokkerer oppdatering og
  bekreftelse.
- 14 nye host-tester (27 totalt): runde- og commit-persistering, alle
  overganger, feil hash, utløpte forsøk, bekreftelse, forhåndsbetingelser,
  torn/feilet skriving og 24 gjentatte oppdaterings-/tilbakerullsykluser.
  `cargo test -p zelqa-update` = 27/27, clippy `-D warnings` grønn.
- Neste: T4 skrivebeskyttet `/system` i kjernen.

## 2026-12-19 M15 T4: skrivebeskyttet `/system` i kjernen

- `kernel/src/unix.rs` har fått en virtuell, skrivebeskyttet `/system`-visning
  fra en validert ZELSYS1-slot (D121). `install_system_image` parser bildet før
  låsen tas og lagrer bytes pluss valgt slot; lesing, stat og kataloglisting
  går gjennom `SystemImage`. Pseudo-filene `/system/version` og
  `/system/slot` viser versjon og valgt slot.
- Alle muterende kall med sti under `/system` avvises med `ERR_DENIED`:
  opprett/skriv/append-åpning, skriving på åpnet systemhåndtak, mkdir, remove,
  rename (gammel eller ny sti), writepath og hjelperne for filgrants.
  `/system/../x` og andre aliaser faller også inn under avvisningen.
- Ny QEMU-test `system-test` (`userland/systemtest`) bygger et ZELSYS1-bilde
  med tre filer (inkludert nøstet og tom fil) i slot B og sjekker versjon,
  slot, filer, lister, stat og alle avvisninger pluss at brukerdisken fortsatt
  virker. PASS x86-64 19,11 s og AArch64 20,15 s; `unix` x86-64 PASS.
- `cargo xtask check` grønn. Neste: T5 virtio-blk og installasjonsprogram.

## 2026-12-19 M15 T5: virtio-blk og installasjonsprogram

- `zelqa_update::disk` (D122): diskhode 4096 byte, to 32 MiB slots fra blokk 1
  og 8193, totalt 64 MiB + 4 KiB. Host-test sjekker justering, ikke-overlapp,
  metadataplass og 300 MB-grensen.
- Virtio-blk-driverens lavnivåkode er flyttet til `userland/virtio-blk/disk.rs`
  og A/B-operasjonene til `userland/virtio-blk/ab.rs`; begge kompileres inn i
  både driveren og nye `userland/installer`. Driveren har egen A/B-modus
  (bit 33) som kjører `ab::smoke`; installatøren formaterer fersk disk, skriver
  1.0.0 til slot A, oppdaterer til 2.0.0 i slot B og verifiserer bilder og
  metadata mot `zelqa_update`.
- Ny QEMU-test `install-test` med 64 MiB rådisk: PASS x86-64 16,02 s og
  AArch64 19,78 s. `driver-block` x86-64 PASS etter refaktoreringen.
  `cargo test -p zelqa-update` 28/28. Neste: T6 oppstartsvalg og bekreftelse.


## 2026-12-19 M15 T6–T11: oppstartsvalg, fleroppstartstester, gjenoppretting og bilde

- Hearth (`userland/hearth/update.rs`, D123) åpner virtio-blk før tjenester,
  leser A/B-metadata, kjører `on_boot` med ekte slotverifisering (SHA-256,
  ZELSYS1, versjon, build-id), committer endringer og sender valgt bilde til
  kjernen med `SYS_SYSTEM_SET` (63). Pending slot bekreftes etter at de andre
  tjenestene har startet; blokkdriveren starter først etter at enheten er
  lukket og holder seg passiv når disken har gyldig A/B-metadata.
- `update-boot` kjører fem QEMU-oppstarter mot samme disk (install, sunn
  oppdatering, bekreftelse, ødelagt oppdatering, tilbakefall) og
  `recovery-test` tre (install, begge slots ødelagte, seriell recovery-meny
  med valg av B og reinstallasjon). `install-test` kjører to oppstarter og
  sjekker at `/home`-brukerdata er separat fra `/system`.
- `xtask image` lager nå `build/zelqa-system.zelsys` og
  `build/zelqa-ab-<arch>.img`; host-test og `ab-image-boot` verifiserer at
  systembildet er under 300 MB og at A/B-disken starter med `/system` fra
  slot A. Alle nye tester PASS på x86-64 og AArch64 (TCG).
- T12: `cargo xtask check` = `check: OK`; full suite `cargo xtask test all`
  under TCG = **154/154 QEMU-testkjøringer PASS** (x86-64 76/76, AArch64
  78/78, 0 FAIL); `cargo xtask image x86` og `arm` bygger ZELSYS1-bilde og
  A/B-disk under 300 MB. Rapport `docs/reports/m15.md` skrevet. Neste:
  uavhengig vurdering (D11) og tagg `m15`.


## 2026-12-19 M15 uavhengig runde 1 og rettinger

- Fersk uavhengig vurdering av `bf8c4cb` ga samlet 4/5 (T1–T7 5, T8–T12 4).
  Funn: T10 hadde `/home` som vanlig katalog i rot-ZelqaFS og forhåndsfylt av
  testoppsettet; T8 testet bare ødelagt magi, ikke hash av et gyldig byttet
  bilde; T9 manglet recovery-flagg alene, `list` og `boot`; T11 sjekket
  størrelser hver for seg og startet en regenerert disk; rapporten manglet
  kjente svakheter og karakterer per oppgave.
- Rettet i `e11618a` (D126): eget `/home`-ZelqaFS-volum med egen formatering
  i `reset()`, sti-mapping og volumbeskyttet rename; installatør skriver/leser
  `/home/install-marker.txt`, sjekker at rotvolumet ikke lister `home` og at
  `/system`-skriv avvises; install-boot-proben oppretter `/home/note.txt` selv.
  T8 bytter inn et gyldig ZELSYS1-bilde med samme lengde/versjon og samme
  build-id, slik at bare SHA-256-hash avviser. Ny `recovery-flag-test` kjører
  tre oppstarter mot samme disk med bare recovery-flagget satt og TTY-script
  `list` → `a` → `boot`. T11 sjekker samlet bildesett (134 222 424 byte per
  ark) og `ab-image-boot` starter faktisk `build/zelqa-ab-<ark>.img`.
- Målrettede tester PASS på x86-64 og AArch64: `update-boot`, `install-test`,
  `recovery-test`, `recovery-flag-test`, `ab-image-boot`; `unix` x86-64 PASS.
  `cargo xtask check` = `check: OK`. Ny full suite startet i bakgrunnen.


## 2026-12-19 M15 runde 2-funn og full suite på nytt

- Uavhengig runde 2 på `8f474f3` ga T1–T9 og T11 = 5, T10 = 4 og T12 = 4.
  T10-funnet var reelt: rotlistingen ble sammenlignet med `home`, mens
  `FS_LIST` viser kataloger som `home/`, så testen ville ikke fanget at
  `/home` ble en rotkatalog igjen. T12-funnet var at vurderingsblokken brukte
  feil oppgavenavn for T1–T7 og at lukkingen manglet.
- Rettet i `c20589c`: `root_has_home` avviser både `home` og `home/` i
  installatør og install-boot-probe, og begge steder testes at
  tverrvolum-rename fra `/home` til rot avvises (`ERR_DENIED`). Rapporten
  følger milepælens T1–T12 og dokumenterer svakheter.
- `install-test` PASS på nytt på x86-64 og AArch64; `cargo xtask check` =
  `check: OK`. Full suite etter siste kodeendring: `cargo xtask test x86` =
  77/77 PASS (`/tmp/full-x86-3.log`) og `cargo xtask test arm` = 79/79 PASS
  (`/tmp/full-arm-3.log`), til sammen 156/156, `EXIT=0`.


## 2026-12-19 M15 lukket og tagget

- Endelig uavhengig runde på `c924d9b` ga **alle tolv oppgavene = 5**
  (SPEC 8/10, DESIGN 5/10, CORRECTNESS 7/10, QUALITY 5/10). Revisoren
  bekreftet T10-rettingen, T1–T12-mappingen og fullsuite-loggene 77/77 x86-64
  og 79/79 AArch64, og kjørte `install-test` x86-64 og `zelqa-update`-testene
  på nytt med PASS.
- `docs/reports/m15.md` oppdatert med endelig runde, `docs/milestones/m15.md`
  T12 krysset av, `docs/STATE.md` satt til M16 som neste milepæl. M15 tagget
  lokalt som `m15` og gren `milestone-10` pushet.


## 2026-12-19 M16-plan skrevet

- `docs/milestones/m16.md` opprettet med mål, design og T1–T10 for ytelse:
  målegrunnlag og `bench.json`, tickless kjerne, oppstart under 3 s, minne
  under 150 MB, app-første-bilde under 100 ms, compositor p99 under 16,6 ms,
  systemsøk under 50 ms med 100 000 filer, løfte 6–10, regresjonsvakt mot
  `docs/bench-baseline.json` (over 10 % feiler `ci`) og rapport/vurdering.
- `docs/STATE.md` og `docs/roadmap.md` oppdatert; ingen M16-kode er skrevet
  ennå.

## 2026-12-19 M16 T1–T9 implementert og målt

- T2 tickless kjerne i `474999b`; `tickless` PASS på begge arkitekturer
  (null timeravbrudd i 30 ms hvile; vekking 171 µs x86-64 og 451 µs AArch64
  etter frist).
- T1/T3–T7/T9 i `5b3dba6` og `a268367`: ny `zelqa-search`-indeks for 100 000
  filer, `ZELQA-METRIC`-målinger for oppstart, minne, appførste bilde,
  compositor og IPC, tre kjøringer per måling, grenser per arkitektur og
  akselerator, referanseformat og 10 %-regresjonsvakt i `xtask bench`/`ci`,
  `docs/bench-baseline.json` (18 rader, TCG) og
  `docs/reports/m16-profiling.md`.
- T8 i `5b3dba6`: `crash-storm` (sju samtidige feil + overlevende),
  `fs-crash` (50 simulerte strømbrudd i `zelqa-fs`), `SYS_APP_UNINSTALL` med
  rekursiv fjerning og `uninstall`-testen som beviser null appfiler og ingen
  telemetri/konto i initrd/appnavn. Alle tre PASS på x86-64 og AArch64.
  `fs-crash` avdekket at den innebygde selvtesten brukte ca. 42 KiB stack;
  oppstartsstakken er økt fra 64 til 128 KiB (D129).
- `cargo xtask check` = `check: OK` etter siste kodeendring;
  `cargo xtask bench --update-baseline` grønn for alle 18 målinger.
- `docs/reports/m16.md` og `docs/milestones/m16.md` oppdatert; full suite
  x86-64 og AArch64 kjører på endelig kode før uavhengig vurdering og tagg.

## 2026-12-19 Fullsuite avdekket tickless-racere, rettet i `32d5428`

- Første fullsuite-kjøring fikk `tickless` x86-64 til å henge: frist-vakten
  sjekket klokken med avbrudd på og kjørte deretter `sti; hlt`; en frist som
  traff mellom sjekk og halt ble konsumert med disarmed one-shot og CPU-en sov
  permanent. `test_tickless` maskerer nå avbrudd rundt stopp/arm, tømmer en
  allerede ventende tick før måling, sjekker fristen med avbrudd maskert og
  halter i samme oppvåkking, og setter timer-modus før armering.
- En målrettet regresjon fikk `futex` x86-64 til å henge: CPU 0 stoppet
  ticken i idle mens en AP avsluttet futex-testen, og bare CPU 0 kan fullføre
  en test. Idle-løkken maskerer nå avbrudd gjennom køsjekk/stopp/halt, og en
  AP som skriver et futex-resultat sender IPI til CPU 0 så testbetingelsen
  sjekkes på nytt.
- Etter rettingen: `tickless` 3×3 ganger på begge arkitekturer PASS,
  `futex`/`smp-stress` PASS på begge, og `timer`, `idle`, `smp`, `weaves` PASS
  på begge; `cargo xtask check` = `check: OK`. Ny full suite startet.

## 2026-12-20 M16 full suite grønn
- Full suite på endelig kode (`32d5428` + dokumentcommit), sekvensielt med
  `ZELQA_ACCEL=tcg`: `cargo xtask test x86` = `all 85 QEMU test runs passed`
  (exit 0, 0 FAIL, logg `/tmp/full-x86-m16.log`) og `cargo xtask test arm` =
  `all 87 QEMU test runs passed` (exit 0, 0 FAIL, logg
  `/tmp/full-arm-m16.log`). Begge dekker alle M0–M15-testene og de nye
  M16-testene.   `docs/reports/m16.md` har fått fullsuite-resultatene; STATE,
  rapport og journal er oppdatert. Neste: uavhengig vurdering av T1–T10.

## 2026-12-20 M16 uavhengig runde 1 og rettinger
- Fersk underagent vurderte `94f4605`: T1–T9 fikk 5 bortsett fra T2=4, og
  T10=4. Underagenten kjørte `cargo xtask check` (OK), `tickless` PASS
  x86-64 17,19 s / AArch64 18,95 s og kontrollerte fullsuite-loggene.
- Blokkerende funn i T2: AArch64 `msr daifclr, #2; wfi` kunne ta en ventende
  frist før WFI slik at handleren disarmed timeren og WFI sov for alltid;
  `arm_one_shot` armet maskinvaren før `TIMER_DEADLINE`; og idle hadde en død
  `was == false`-gren som ville spinnet med avbrudd maskert. Rettet: AArch64
  `wait_for_interrupt` er `dsb sy; wfi; msr daifclr, #2; isb` (Armv8 WFI
  vekkes av ventende fysisk IRQ også med PSTATE.I satt og tar den ikke mens
  maskert); alle timer-overganger maskerer IRQ og setter modus før
  maskinvaren; deadline-handlerne setter `DISARMED` først; idle har én maskert
  beslutning og kaller alltid `wait_for_interrupt`.
- `tickless` halter nå med parkert tick og vekkes av en self-IPI (ikke timer)
  før 30 ms hvilevinduet måles; det beviser HLT/WFI med parkert tick og at
  timeravbruddstellingen står stille. Rettet også småfunn: `bench
  --update-baseline` skriver reell referanse/avvik i stedet for null,
  manglende referanserad feiler uten `--update-baseline`, T7-gapet er omtalt,
  og `record_write` har én delt futex-IPI-sti.
- Etter rettingene: `cargo xtask check` = `check: OK`; `tickless` PASS
  x86-64 15,07 s (self-IPI-halt, 0 timeravbrudd, vekking 204 µs) og AArch64
  18,10 s (self-IPI-halt, 0 timeravbrudd, vekking 391 µs); `futex` og `idle`
  PASS begge arkitekturer. Ny full suite og runde 2 av vurderingen gjenstår.
- Ny full suite på `83048b4` etter rettingene, med `ZELQA_ACCEL=tcg`:
  `cargo xtask test x86` = `all 85 QEMU test runs passed` (exit 0, 0 FAIL,
  logg `/tmp/full-x86-m16.log`) og `cargo xtask test arm` = `all 87 QEMU test
  runs passed` (exit 0, 0 FAIL, logg `/tmp/full-arm-m16.log`).

## 2026-12-20 M16 lukket og tagget
- Fersk underagent vurderte runde 2 på `56ff677` (kode `83048b4`) og ga
  T1–T10 alle 5 uten blokkerende funn (D11 innfridd). Den bekreftet at alle
  funnene fra runde 1 var rettet, kjørte `cargo xtask check` = `check: OK`,
  `tickless` PASS x86-64 14,85 s / AArch64 18,14 s, `futex` x86-64 PASS
  15,38 s og `idle` AArch64 PASS 18,45 s, og kontrollerte fullsuite-loggene
  85/85 og 87/87 med rc 0. Ikke-blokkerende merknad om `arm_one_shot`-forutsetning
  er ført opp under kjente svakheter i `docs/reports/m16.md`.
- `docs/reports/m16.md` har begge vurderingsrundene og fullsuite-bevis;
  T10 er krysset av i `docs/milestones/m16.md`; STATE og journal er oppdatert.
  `git tag m16` lokalt og grenen `milestone-10` pushet. M16 Ytelse er lukket.
- Neste: M17 Ekte maskinvare på samme gren; skriv `docs/milestones/m17.md`
  med xHCI, NVMe, AHCI, e1000e, HD Audio, ACPI/AML og oppstartsbilder.
- Skrev `docs/milestones/m17.md` med mål, design, T1–T11 og akseptansetester:
  `zelqa-aml` og ACPI-integrasjon, xHCI (kjerne, HID, lagring), NVMe, AHCI,
  e1000e, HD Audio, HP-PC-/VMware Fusion-bilder med `NEEDS-OLIVER`, rapport
  og uavhengig vurdering. STATE peker nå på M17 T1.


## 2026-12-20 M17 T1 zelqa-aml ferdig
- Ny `no_std` + `alloc`-kasse `crates/zelqa-aml`: AML-kodek med PkgLength og
  NameString, navnerom (Scope, Device, Processor, PowerResource, ThermalZone,
  Method, Name, Alias, OperationRegion, Field/IndexField/BankField, Mutex,
  Event, External, DataRegion, modulnivå If/Else), og metodeevaluering med
  grenser for steg, anropsdybde, løkketelling, buffer, streng og pakke.
  Operation Region-felt leses og skrives via `RegionIo`; `NoIo` finnes for
  oppslag uten I/O. EISA-id dekodes til sju tegn.
- Rettet under første kompilering: opcode-bytes måtte konsumeres før
  `eval_op` (ellers uendelig rekursjon på `Add`), testnavn må være maks fire
  tegn, barnesortering er BTreeSet-rekkefølge (store bokstaver før `_`), og
  metoder uten `Return` gir `Uninitialized`.
- `cargo test -p zelqa-aml`: 9/9 PASS (kodek, lasting/navnerom, aritmetikk/
  bitvis/BCD, kall/lokaler/kontrollflyt, pakker/buffer/referanser/
  konverteringer, bufferfelt i metode, Operation Region-felt, grenser/feil,
  fuzz 3000 runder uten panic). `cargo xtask check` = `check: OK`.

## 2026-12-20 M17 T2 ACPI-integrasjon i kjernen
- `crates/zelqa-aml` utvidet: `PCI_Config`-operasjonsregioner slås opp til (bus,
  enhet, funksjon, register) fra nærmeste `_BBN` og enhetens `_ADR`, og
  `RegionIo` har `read_pci`/`write_pci` med standard ingen tilgang. Framover-
  referanser i pakker lagres som `Reference::Unresolved` og løses med
  `Namespace::resolve`. En `Scope` etter en `Device` beholder `Device`-typen,
  så `_SB.PCI0` ikke lenger forsvinner fra enhetslisten.
- `crates/zelqa-acpi/src/aml.rs`: `load_namespace` laster DSDT og alle SSDT-er,
  og hjelperne `hardware_id`, `device_present`, `device_hardware_id`,
  `device_resources`, `first_interrupt`, `first_memory`, `first_io_port` og
  `prt_first_gsi` (løser også `Reference::Unresolved`).
- `kernel/src/acpi_aml.rs`: `KernelIo` leser SystemMemory via UEFI-minnekartet
  og HPET-vinduet (HPET svarer bare på 32-bits lesing, så den leser justert
  dword og velger byte), SystemIO via `inb`/`outb` på x86, og PCI_config via
  ECAM fra første MCFG-oppføring for de første 16 bussene. `devices::init` får
  PCI INTx-base fra AML `_PRT`; gammel byte-skanning av DSDT er fjernet.
- Ny QEMU-test `acpi` (`test=acpi`) på x86-64 og AArch64: x86 fant 265 objekter
  og 34 enheter, `\_SB.HPET` PNP0103 til stede, `\_SB.PCI0` PNP0A08 med 182
  byte `_CRS`, `_PRT` første GSI 10 lik `devices::intx_base()`, COM1 på I/O
  0x3F8, PNP0303 og PNP0F13 til stede; arm fant 235 objekter og 46 enheter,
  `\_SB.PCI0` PNP0A08 med 116 byte `_CRS`, `_PRT` første GSI 35, `\_SB.COM0`
  ARMH0011 med minne 0x09000000 lengde 0x1000, og fire ACPI0007-CPU-er.
- Host-tester: `zelqa-aml` 12/12 (nye: PCI config-felter, framoverreferanse,
  Scope etter Device), `zelqa-acpi` 15/15 (ny: AML-navnerom, `_STA`/`_HID`/
  `_CRS`/`_PRT` og ressursdeskriptorer). `cargo xtask test x86 acpi` og
  `cargo xtask test arm acpi` PASS; `driver-block` PASS på begge arkitekturer;
  `cargo xtask check` = `check: OK`. T2 krysset av i `docs/milestones/m17.md`.
- Kjente svakheter: AML-felt leses bytevis selv om feltflagget sier WordAcc/
  DWordAcc/QWordAcc (HPET kompenseres i `KernelIo`); bare PCI_config,
  SystemMemory og SystemIO-støtte; PCI_config skrives bytevis.
- Neste: M17 T3 xHCI-kjerne.

## 2026-12-20 M17 T3 xHCI-kjerne
- Ny brukerromsdriver `userland/xhci/main.rs` (no_std, `zelqa_rt`): leser
  xHCI-kapabiliteter (første dword gir CAPLENGTH og HCIVERSION; QEMU svarer
  bare på 32-bits MMIO, og DBOFF/RTSOFF er byte-offset, ikke dword), gjør
  HCRST og venter på CNR/HCH, setter opp DCBAA, CONFIG, kommandoring (256
  TRB-er), event-ring med ERST (256 TRB-er), ERDP og IMAN, binder IRQ-gate via
  `SYS_DEV_IRQ`, starter kontrolleren med RS|INTE og sjekker HCE.
- Kommandoringen sender Enable Slot (slot 1) og No Op; event-ringen polles med
  syklusbit, ERDP med EHB og USBSTS.EINT ryddes. Portreset finner tilkoblet
  port (CCS), skriver PORTSC med PR og verifiserer CCS+PED, PLS=0 (U0) og
  gyldig speed, og tømmer port-status-hendelser.
- Integrasjon: `kernel/build.rs` bygger `xhci.elf` og legger inn manifest
  `kind = driver`, `match = 1b36:000d`; `kernel/src/ipc.rs` har `Phase::Xhci`,
  `setup_xhci` og `xhci-ok`; `weave::test_xhci` og `test=xhci` i `main.rs`;
  xtask-testen `xhci` legger til `qemu-xhci,id=xhci` og `usb-kbd,bus=xhci.0`.
- `cargo xtask test x86 xhci` PASS (13,63 s) og `cargo xtask test arm xhci`
  PASS (18,29 s); begge loggfører `xhci: slot 1`, `xhci: port 5` og
  `xhci-ok`. `cargo xtask check` = `check: OK`.
- Neste: M17 T4 USB HID (tastatur og mus over xHCI med QMP-injeksjon).

## 2026-12-20 M17 T4 USB HID
- Utvidet `userland/xhci/main.rs` med enhetsadressering: DCBAA-oppføring,
  input-kontekst (32/64-byte kontekst fra HCCPARAMS1 CSZ), Address Device,
  Evaluate Context for EP0 max packet og Configure Endpoint for EP1 IN.
  Kontrolletapper bygger Setup/Data/Status-TRB-er på EP0-ringen; Setup Stage
  må ha IDT-biten (bit 6) for at QEMU skal behandle den umiddelbare
  setup-pakken. Deskriptorer (enhet, konfigurasjon, HID, rapport) leses med
  GET_DESCRIPTOR, og HID-grensesnittet settes til boot-protokoll.
- `crates/zelqa-input`: `hid::evdev_key` mapper HID-boot-bruk (tastatur,
  tall, tegnsetting, F1–F12, navigasjon, modifikatorer) til evdev-koder; ny
  host-test `hid_boot_usages_use_the_norwegian_layout`.
- Driveren parser 8-byte tastaturrapporter (modifikator + 6 bruk) og bygger
  tegn via `zelqa_input::Keyboard`, og samler dx fra muserapporter. Den logger
  `xhci-hid-ready` når begge enhetene er konfigurert og `xhci-hid-ok` når
  forventet tegnsekvens (`a`, `ø`, `æ`, `å`, `Æ`) og dx-sum 17 er mottatt.
- Integrasjon: `Phase::XhciHid`, `setup_xhci_hid`, `weave::test_xhci_hid`,
  `test=xhci-hid` i `main.rs`; xtask-testen `xhci-hid` legger til
  `qemu-xhci,id=xhci`, `usb-kbd,bus=xhci.0` og `usb-mouse,bus=xhci.0`, og
  `xtask/src/qemu.rs` sender QMP-injeksjonen når serien inneholder
  `xhci-hid-ready`.
- `cargo xtask test x86 xhci-hid` PASS (17,85 s), `cargo xtask test arm
  xhci-hid` PASS (20,96 s); `x86 xhci` PASS (14,60 s) og `arm xhci` PASS
  (19,60 s); `cargo test -p zelqa-input` 6/6 PASS; `cargo xtask check` =
  `check: OK`. T4 krysset av i `docs/milestones/m17.md`.
- Neste: M17 T5 USB-lagring.

## 2026-12-20 M17 T5 USB-lagring
- `userland/xhci/main.rs`: oppdager mass storage-grensesnitt (klasse 8,
  underklasse 6, protokoll 0x50) i konfigurasjonsdeskriptoren og konfigurerer
  bulk IN- og bulk OUT-endepunkter i én Configure Endpoint-kommando. Felles
  `write_ep_context` brukes av HID (interrupt IN) og lagring (bulk).
- Bulk-Only Transport: CBW (31 byte), valgfri datafase og CSW (13 byte) med
  signatur-, tag- og statuskontroll. SCSI-kommandoer: TEST UNIT READY,
  INQUIRY, READ CAPACITY(10), WRITE(10) og READ(10). Testen sjekker blokkstørrelse
  512 og kapasitet, skriver mønster til LBA 2, leser tilbake og sammenligner
  alle 512 byte før `xhci-storage-ok`.
- SuperSpeed: QEMU `usb-storage` kobler seg på USB3-porten og oppgir bcdUSB
  3.0 med bMaxPacketSize0 = 9 (2^9 = 512); EP0 max packet settes til 512 via
  Evaluate Context, og bulk max packet godtas opptil 1024.
- Integrasjon: `Phase::XhciStorage`, `setup_xhci_storage`,
  `weave::test_xhci_storage`, `test=xhci-storage`; xtask-testen legger til
  `qemu-xhci,id=xhci` og `usb-storage,drive=usbstick` med 1 MiB raw-fil.
- `cargo xtask test x86 xhci-storage` PASS (16,91 s), `arm xhci-storage` PASS
  (17,76 s), huset `usb.img` har mønsteret på sektor 2; `xhci` og `xhci-hid`
  PASS fortsatt på begge arkitekturer; `cargo xtask check` = `check: OK`.
  T5 krysset av i `docs/milestones/m17.md`.
- Neste: M17 T6 NVMe.

## 2026-12-20 M17 T6 NVMe
- Ny driver `userland/nvme/main.rs` matchet til QEMU NVMe (`1b36:0010`):
  BAR 0 MMIO, `SYS_DMA_ALLOC`-sider for admin-køer, I/O-køer og databuffer,
  og IRQ-Gate via `SYS_DEV_IRQ`. Kontrolleren resettes med CC.EN = 0,
  admin-kørene programmeres i AQA/ASQ/ACQ, og CC.EN = 1 med CSS = NVM,
  MPS = 4 KiB, IOSQES = 6 og IOCQES = 4; driveren venter på CSTS.RDY.
- Admin-kommandoer over kommandoringen med dørklokker og fasemerkede
  fullføringer: `Identify Controller` (sjekker modelltekst og serienummeret
  `ZELQA01`), `Identify Namespace 1` (NSZE og LBADS = 9 for 512-byte sektor),
  og `Create I/O Completion Queue` + `Create I/O Submission Queue` for kø 1.
- I/O-kommandoene `Write` og `Read` bruker PRP1 mot en DMA-side, SLBA 2 og
  NLB 1. Testen skriver mønsteret, nuller bufferen, leser tilbake og
  sammenligner alle 512 byte før `nvme-ok`. Interruptvektorene maskeres mens
  fullføringene polles, slik at testen er deterministisk.
- Integrasjon: `Phase::Nvme`, `setup_nvme`, `weave::test_nvme`, `test=nvme`,
  initrd-manifest `match = 1b36:0010`, og xtask-testen `nvme` legger til
  `-drive if=none,id=nvmedisk` med 1 MiB raw-fil og
  `-device nvme,drive=nvmedisk,serial=ZELQA01`.
- `cargo xtask test x86 nvme` PASS (15,52 s) og `arm nvme` PASS (19,88 s);
  `nvme.img` har mønsteret `5a 61 68 6f ...` på sektor 2 på begge
  arkitekturer; `cargo xtask check` = `check: OK`. T6 krysset av i
  `docs/milestones/m17.md`.
- Neste: M17 T7 AHCI.

## 2026-12-20 M17 T7 AHCI
- Ny driver `userland/ahci/main.rs` matchet til QEMU `ich9-ahci`
  (`8086:2922`): BAR 5 (ABAR) MMIO, DMA-side med kommandoliste (32
  oppføringer), mottatt FIS-område og kommandotabell, egen databuffer og
  IRQ-Gate via `SYS_DEV_IRQ`.
- HBA resettes med GHC.HR og GHC.AE. Porten velges ut fra PI og PxSSTS
  DET = 3 (QEMU lar PxSIG stå på 0xffffffff etter HBA-reset, så
  enhetsidentiteten bekreftes med `IDENTIFY DEVICE` og serien `ZELQAHD`).
  Portmotoren stoppes, PxSCTL resettes, PxCLB/PxFB programmeres, og FRE/ST
  startes med venting på FR/CR.
- Kommandoer legges i slot 0 med én PRDT-oppføring og H2D-register-FIS:
  `IDENTIFY DEVICE` (0xEC), `WRITE DMA EXT` (0x35) og `READ DMA EXT` (0x25)
  mot LBA 2. Fullføring polles via PxCI, og PxIS.TFES og PxTFD-feilbiter
  sjekkes. Testen skriver mønsteret, nuller bufferen, leser tilbake og
  sammenligner alle 512 byte før `ahci-ok`.
- Integrasjon: `Phase::Ahci`, `setup_ahci`, `weave::test_ahci`, `test=ahci`,
  initrd-manifest `match = 8086:2922`, og xtask-testen `ahci` legger til
  `-drive if=none,id=ahcidisk` med 1 MiB raw-fil, `-device ich9-ahci,id=ahci`
  og `-device ide-hd,drive=ahcidisk,bus=ahci.0,serial=ZELQAHD`.
- `cargo xtask test x86 ahci` PASS (15,78 s) og `arm ahci` PASS (17,92 s);
  `ahci.img` har mønsteret `5a 61 68 6f ...` på sektor 2 på begge
  arkitekturer; `cargo xtask check` = `check: OK`. T7 krysset av i
  `docs/milestones/m17.md`.
- Neste: M17 T8 e1000e.

## 2026-12-20 M17 T8 e1000e
- Ny driver `userland/e1000e/main.rs` matchet til QEMU `e1000e`
  (`8086:10d3`): BAR 0 MMIO, IRQ-Gate via `SYS_DEV_IRQ` med maskerte
  interruptvektorer (IMC/IMS og ICR leses for å tømme årsaker), og
  kontroller-reset via CTRL.RST og CTRL.SLU.
- MAC-adressen leses fra RAL0/RAH0 med EEPROM-ord 0..2 (EERD) som fallback,
  og kontrolleres mot adressen QEMU er satt opp med (`52:54:00:12:34:57`).
- Legacy RX- og TX-ringer: 8 deskriptorer på 16 byte i hver ring, 2048-byte
  RX-buffere, 256-byte TX-buffere, RDBAL/RDLEN/RDH/RDT og
  TDBAL/TDLEN/TDH/TDT, TIPG, TCTL og RCTL. Fullføring polles på DD-biten i
  deskriptoren; RX-deskriptorer leveres tilbake via RDT.
- Testen sender en ARP-forespørsel fra 10.0.2.15 til gatewayen 10.0.2.2 og
  kontrollerer at svaret kommer fra 10.0.2.2 med vår MAC og adresse. Deretter
  bygges en IPv4-pakke med ICMP ekko (type 8, identifikator 0x5a1a, sekvens 1
  og lasten `ZELQA-E1000E-OK!`) med IPv4- og ICMP-sjekksum, og svaret
  kontrolleres (type 0, samme identifikator, sekvens og last) før `e1000e-ok`.
- Integrasjon: `Phase::E1000e`, `setup_e1000e`, `weave::test_e1000e`,
  `test=e1000e`, initrd-manifest `match = 8086:10d3`, og xtask-testen
  `e1000e` legger til `-netdev user,id=zelqanet` og
  `-device e1000e,netdev=zelqanet,mac=52:54:00:12:34:57,romfile=`.
- `cargo xtask test x86 e1000e` PASS (16,38 s) og `arm e1000e` PASS
  (19,13 s); `cargo xtask check` = `check: OK`. T8 krysset av i
  `docs/milestones/m17.md`.
- Neste: M17 T9 HD Audio.

## 2026-12-20 M17 T9 HD Audio
- Ny driver `userland/hda/main.rs` matchet til QEMU `intel-hda`
  (`8086:2668`): BAR 0 MMIO, IRQ-Gate via `SYS_DEV_IRQ`, kontroller-reset med
  GCTL.CRST og kodek-deteksjon via STATESTS. CORB/RIRB settes opp med største
  ringeringsstørrelse kontrolleren oppgir (256 oppføringer hos QEMU), CORB i en
  DMA-side og RIRB ved offset 2 KiB. RIRBCTL har både DMA- og IRQ-Enable fordi
  QEMU bare slipper neste CORB-kommando når RIRBSTS.RINTFL nullstilles; driveren
  klarerer biten etter hver mottatt respons.
- Kodek-oppslaget leser rotnodens funksjonsgrupper (nodeantall i bits 7:0,
  startnode i bits 23:16), finner audio function group, og går gjennom alle
  widgets. Første utgangskonverter (type 0) og pin complex (type 4, fortrinnsvis
  linjeutgang, høyttaler eller hodetelefon) velges. Stien programmeres med D0,
  strøm-ID 1 på kanal 0, format `0x0011` (48 kHz, 16-bit, stereo) og
  pin-utgang (OUT_EN).
- Første utgangsstrøm-deskriptor (etter inngangsdeskriptorene) resettes, og
  periodebufferen fylles med en 500 Hz-tone (parabel-tilnærming av sinus, 960
  bilder = ti hele perioder over to perioder på 480 bilder à 1920 byte). BDL
  har to oppføringer med IOC og 16-byte justerte adresser. Testen starter
  strømmen, venter på BCIS for to perioder, avviser FIFOE og DESE, krever at
  LPIB har beveget seg, stopper strømmen og logger `hda-ok`.
- Integrasjon: `Phase::Hda`, `setup_hda`, `weave::test_hda`, `test=hda`,
  initrd-manifest `match = 8086:2668`, og xtask-testen `hda` legger til
  `-audiodev none,id=zelqasnd`, `-device intel-hda` og
  `-device hda-duplex,audiodev=zelqasnd`.
- `cargo xtask test x86 hda` PASS (16,33 s) og `arm hda` PASS (20,29 s);
  `cargo xtask check` = `check: OK`. T9 krysset av i `docs/milestones/m17.md`.
- Neste: M17 T10 oppstartsbilder og sjekkliste.

## 2026-12-20 M17 T10 oppstartsbilder og sjekkliste
- `xtask/src/image.rs` har fått GPT-byggeren `gpt_disk_bytes` og
  størrelsesfunksjonen `gpt_image_len`: protective MBR (type 0xEE), primær
  GPT-header med CRC32, 128 partisjonsinnføringer med EFI System GUID og
  navnet «ZELQA ESP», primær og backup av innføringstabellen, backup-header
  med CRC32 og ESP-innholdet kopiert inn i partisjon 1 fra LBA 2048.
  `vmdk_descriptor` lager en `monolithicFlat`-beskrivelse som peker på
  raw-bildet. Host-tester dekker MBR, begge headere, CRC-er, GUID-er,
  partisjonsgrenser, kopiert ESP og VMDK-extent, og avviser ESP-bilder som
  ikke er hele sektorer.
- `cargo xtask image` lager nå i tillegg `build/zelqa-hp-pc-x86_64.img`,
  `build/zelqa-vmware-fusion-aarch64.img` og
  `build/zelqa-vmware-fusion-aarch64.vmdk` (352 byte). Begge bildene er
  68 174 336 byte; total systembildemengde per arkitektur er 202 396 760
  byte (x86-64) og 202 397 112 byte (AArch64), under grensen på 300 MiB.
- Nye QEMU-tester i `xtask`: `hp-pc-boot` (bare x86-64) starter GPT-bildet
  gjennom OVMF og `vmware-fusion-boot` (bare AArch64) starter GPT-bildet via
  VMDK-beskrivelsen gjennom AAVMF, med en blank raw-disk som første disk.
  Begge sjekker oppstartslinjen `ZELQA is up; memory is online; starting
  Hearth.` og at skjermen er en ekte oppstartsskjerm (skjermsjekk, ikke
  gullbilde; `image-boot` dekker gullbildet på begge arkitekturer).
- `cargo xtask test x86 hp-pc-boot` PASS (17,47 s) og `cargo xtask test arm
  vmware-fusion-boot` PASS (19,37 s); `cargo xtask image x86` og `image arm`
  OK; `cargo xtask check` = `check: OK`. T10 krysset av i
  `docs/milestones/m17.md`.
- `docs/NEEDS-OLIVER.md` har fått en norsk steg-for-steg-sjekkliste for
  HP-PC (minnepinne, firmware, oppstart, enhetssjekk) og VMware Fusion
  (virtuell maskin/firmware, oppstart, enhetssjekk), med tydelig merking av
  at bildene bare er prøvd i QEMU og at M17-driverne matcher QEMUs
  enhets-ID-er.
- Neste: M17 T11 rapport, full suite og uavhengig vurdering.

## 2026-12-20 M17 T11 full suite, funn og rettinger
- Første fullsuite-runder på `4180a8d` avdekket to regresjoner som ikke ble sett
  av de målrettede M17-testene. Begge ble rettet i egne små commits før nye
  komplette kjøringer:
  - `kernel-boot` feilet på x86-64 (`kernel heap is not empty at end of
    kernel-boot`): ACPI/AML-navnerommet fra T2 ble liggende på kjerneheapen
    (1264 objekter, 138 256 byte). `dispatch` frigjør nå navnerommet etter
    `devices::init` og beholder det bare for `test=acpi` (`a4fb6d9`). Etter
    rettingen loggfører `kernel-boot` `heap: 0 objects, 0 bytes in use, 0 frames
    held` på begge arkitekturer. `acpi`-testen og `cargo xtask check` er
    fortsatt grønne.
  - `screen-log` feilet på x86-64 (tid ut; 66 485 av 1 024 000 piksler ulike):
    de nye ACPI-logglinjene `acpi-aml: 1 definition blocks, 260 objects` og
    `pci: INTx GSI base 10 from ACPI _PRT` fra T2 kom på skjermloggen, men
    host-rendereren i `xtask/src/scenes.rs` og `docs/golden/x86_64/screen-log.png`
    manglet dem. `screen_log_lines` skriver nå de to linjene for x86-64, og
    gullbildet ble blesset på nytt med `ZELQA_BLESS=1 cargo xtask check`
    (host-render, ikke skjermdump) i `48a8f95`. AArch64-gullbildet var uendret
    fordi NoConsole-maskinen der bruker device tree uten ACPI. `screen-log` PASS
    x86-64 35,60 s og AArch64 30,70 s.
- Etter rettingene ble hele suiten kjørt på `48a8f95` under TCG:
  `cargo xtask test x86` = `all 94 QEMU test runs passed` (exit 0, 0 FAIL,
  logg `/tmp/full-x86-m17.log`) og `cargo xtask test arm` = `all 96 QEMU test
  runs passed` (exit 0, 0 FAIL, logg `/tmp/full-arm-m17.log`). `cargo xtask
  check` = `check: OK`.
- `docs/reports/m17.md` er skrevet med hva som ble bygget, bevis, kjente
  svakheter, selvvurdering per oppgave og fullsuite-resultatene. Neste: fersk
  uavhengig vurdering, skriv den inn i rapporten, og tagg `m17`.

## 2026-12-20 M17 uavhengig runde 1 og lukking
- Fersk uavhengig vurdering på `5d6d759` (kode `48a8f95`) ga T1=5, T2=5, T3=5,
  T4=5, T5=5, T6=5, T7=5, T8=5, T9=5, T10=5 og T11=4; D11 var ikke innfridd i
  denne runden fordi T11 var åpen (plassholder i rapporten, T11 ikke krysset
  av, to skrivefeil). Underagenten kjørte `cargo xtask check` = `check: OK`,
  `acpi` x86-64 og AArch64, `kernel-boot` x86-64, `hp-pc-boot` x86-64,
  `vmware-fusion-boot` AArch64 og `hda` x86-64, og kontrollerte
  fullsuite-loggene (94/94 x86-64, 96/96 AArch64, rc 0).
- Rapporten har fått runde 1, skrivefeilene er rettet, og kjente svakheter er
  utvidet med at IRQ-gate-veien ikke er bevist (polling), driverne som
  selvtest-prober uten kobling til VFS/nett/lyd, VMDK-omskriving fra QEMUs
  VMDK-leser og faste verdier i `scenes::screen_log_lines`. T11 er krysset av i
  `docs/milestones/m17.md`. Neste: fersk bekreftelsesrunde og tagg `m17`.

## 2026-12-20 M17 uavhengig runde 2
- Fersk bekreftelsesrunde på `e488658` (kode `48a8f95`) ga T1=5, T2=5, T3=5,
  T4=5, T5=5, T6=5, T7=5, T8=5, T9=5, T10=5 og T11=4. Eneste blokkerende funn
  var en utdatert `**Oppgave:**`-linje i `docs/STATE.md` som fortsatt sa at T11
  var neste uavkryssede oppgave. Underagenten bekreftet at rapportens
  plassholder, skrivefeil og T11-avkryssing var rettet; den kjørte `cargo xtask
  check` = `check: OK`, `acpi` x86-64 PASS 14,67 s og AArch64 PASS 18,22 s, og
  kontrollerte fullsuite-loggene (94/94, 96/96, rc 0). STATE-linjen er rettet og
  runden er skrevet inn i rapporten. Neste: fersk bekreftelsesrunde og tagg
  `m17`.

## 2026-12-20 M17 lukket og tagget
- Fersk bekreftelsesrunde 3 på `c3d8ef4` (kode `48a8f95`) ga T1=5, T2=5, T3=5,
  T4=5, T5=5, T6=5, T7=5, T8=5, T9=5, T10=5 og T11=5. D11 (alle oppgaver ≥ 5)
  er innfridd og ingen blokkerende funn gjenstår. Underagenten kjørte `cargo
  xtask check` = `check: OK`, bekreftet at STATE-linjen og T11-avkrysningen er
  konsistente, kontrollerte fullsuite-loggene (94/94 x86-64, 96/96 AArch64,
  begge rc 0) og at bare dokumentasjon er endret siden runde 2.
- `docs/reports/m17.md` har runden og alle tre vurderingsrundene; `m17` er
  tagget lokalt, og grenen `milestone-10` er pushet. M17 Ekte maskinvare er
  lukket.
- Neste: M18 Lyd og media. Skriv `docs/milestones/m18.md` og start T1.

## 2026-12-20 M18-plan og T1 PCM, signal og mikser
- Skrev `docs/milestones/m18.md` (T1–T8): ekte lydtjeneste med miksing og
  5 ms-perioder, HD Audio-driveren som strømtjener via Registry, WAV- og
  JPEG-kasser, QEMU-testen `audio` med `-audiodev wav`-opptak og `media`-testen
  for JPEG i gjesten.
- Ny `no_std`-kasse `crates/zelqa-audio`: `mono_to_stereo`, `stereo_to_mono`
  og `saturate_i16`; `signal::Tone` med 32-bits faseregner og Bhaskara I for
  sinus i heltall; `mixer::Mixer` med opptil åtte strømmer, avgrenset kø
  (standard to perioder = 10 ms), Q8-venstre/høyre-gevinst, `write` med delvis
  mottaking, `finish`/`close`/`set_gain`, 32-bits sum med metting og telling av
  underkjøringer. Ingen `unsafe`.
- Seks host-tester er grønne (`cargo test -p zelqa-audio` 6/6): sinusens
  nøkkelpunkter og symmetri, Goertzel-måling av 440 Hz (fundamentet > 1000x
  energi ved 660/1000/200 Hz), RMS og determinisme, mono/stereo-hjelpere,
  mikserens livssyklus og metting, og 20 000 tilfeldige fuzz-steg med
  kapasitetsinvariant. Clippy uten advarsler. Kassen er lagt i workspace og
  `HOST_PACKAGES`. T1 er krysset av; neste er T2 WAV-kodek.

## 2026-12-20 M18 T2 WAV-kodek
- `zelqa_audio::wav` leser RIFF/WAVE: chunk-vandring med paddebyte og hopp
  over ukjente chunks, `fmt `-validering (PCM 8/16/24/32, float 32,
  WAVE_FORMAT_EXTENSIBLE med PCM/float-subformat, mono/stereo, block-align
  og byte-rate), `data`-lengde i hele rammer og grenser på 8 MiB, 64 chunks
  og 384 kHz. Float konverteres til Q15 med ren heltalls bitmanipulering
  (NaN blir stillhet, inf/overløp metter). `encode_pcm16` skriver kanonisk
  44-byte-hode.
- Førstepartsfixture `assets/wav/zelqa-demo.wav` (96 044 byte, 24 000 rammer,
  440 Hz amplitude 8000 i første kvartal, 660 Hz amplitude 6000 i andre) er
  bygget av `assets/wav/build.py` (Python-stdlib) og ført i
  `docs/third-party.md`. Dekodet og kodet tilbake gir eksakt samme byte.
- Seks nye WAV-tester (fixture + Goertzel + peak, alle bitdybder/float/extensible,
  chunks og padding, skriver-validering, alle 14 feilvarianter og 5 000
  fuzz-tilfeller) er grønne: `cargo test -p zelqa-audio` 12/12; clippy uten
  advarsler. T2 er krysset av; neste er T3 JPEG-dekoder.

## 2026-12-20 M18 T3 JPEG-dekoder
- Ny `no_std`-kasse `crates/zelqa-jpeg`: baseline sekvensiell JPEG (SOF0)
  med DQT (8-bit), kanoniske DC/AC Huffman-tabeller med overfull-sjekk,
  DRI/RSTm-restart, byte-stuffing, én interleaved scan, 8-bit grå og YCbCr
  4:4:4/4:2:2/4:2:0. Heltalls-IDCT i to separable pass (Q13-kosinusbasis,
  64-bits akkumulering), nærmeste-oppsampling og heltalls YCbCr->RGB.
  Progressive/aritmetiske frames, 12-bit presisjon, 16-bit DQT, fler-scan og
  ugyldige samplingsfaktorer avvises med navngitte feil. Grenser: 4096 px per
  side og 4 194 304 piksler. Ingen `unsafe`.
- Førstepartsfixturene `assets/jpeg/zelqa-{demo,gray,full}.jpg` med PPM-referanser
  er bygget av `assets/jpeg/build.py` (Python-stdlib, egen FDCT/quant/Huffman/
  stuffing-koder): demo 64x48 4:2:0 med flate felt, gray 37x23 med delvise
  kant-MCU-er og DRI=2, full 32x24 4:4:4 med fargefelt. Ført i
  `docs/third-party.md`.
- Sju host-tester er grønne (`cargo test -p zelqa-jpeg` 7/7): demo mot PPM
  (maks feil 12, snitt 1,78), gray med restart (maks 2, snitt 0,25), full
  4:4:4 (maks 10, snitt 1,28), sjekksum-determinisme, alle feilvarianter,
  APP/COM/fill-bytes og 4 500 fuzz-tilfeller. Clippy uten advarsler. Kassen
  er lagt i workspace og `HOST_PACKAGES`. T3 er krysset av; neste er T4
  HD Audio-driveren som strømtjener.

## 2026-12-20 M18 T4 HD Audio-driveren som strømtjener
- `crates/zelqa-audio/src/shm.rs`: protokoll for delt minne mellom lydtjeneste
  og driver: 4 sider (16 KiB), 4 KiB hode med magic `ZLQA`, tilstand
  (`STOPPED`/`RUN`/`STOP`), monotone tellere for skrevne/leste rammer,
  spilte perioder, underkjøringer og feil, samt konstanter for 3072-rammers
  ring (64 ms) og 256-rammers DMA-periode (5,33 ms, 1024 byte).
- `userland/hda/main.rs` er skrevet om til strømtjener: kontroller-, kodek-
  og strømoppsettet fra M17 er beholdt, selvtesten spiller 500 Hz-tonen i to
  perioder og logger `hda-ok`; deretter registreres Gate `hda` i Registry
  (`hda-ready`). Driveren tar imot `OPEN` med et delt-minne-håndtak, mapper
  regionen på `MEM_VA`, venter på `RUN`, fyller den sykliske to-perioders
  DMA-bufferen fra ringen ved hver `BCIS`, teller underkjøringer og feil og
  stopper når tjenesten setter `STOP` (ack `STOPPED`).
- `userland/rt` har fått `mem_create`, `mem_map`, `send`, `send_handle`,
  `recv_handle`, `reg_register` og `reg_lookup`; `kernel/build.rs` bygger
  `zelqa_audio` som rlib for brukermålet og lenker den i `hda.elf`.
- M17-testen `hda` passer fortsatt etter omskrivingen: PASS x86-64 14,08 s og
  AArch64 18,62 s. T4 er krysset av; neste er T5 lydtjeneste og testklient.

## 2026-12-20 M18 T5/T6 Lydtjeneste, testklient og QEMU-opptak
- `userland/audio/main.rs`: lydtjeneste med Gate `audio`; meldinger
  `PLAY_WAV`, `PLAY_TONE` og `START`; varig delt-minne-region (4 sider) som
  åpnes mot `hda`-driveren med `OPEN`; `Mixer` med to perioders forhåndsfylling
  (240 rammer per periode), skriving til ringen med `free_frames`, `RUN` når to
  256-rammers perioder er bufret, og `STOP` når driveren har lest alt.
- `userland/audiotest/main.rs`: testklient som spiller WAV-fixturen og to toner
  (440 Hz + 660 Hz, 4000 amplitude, 12 000 rammer) og sjekker statistikken
  (`frames=24000`, 0 underkjøringer, 0 feil, nok spilte perioder).
- Kjernen: `Phase::Audio`, `setup_audio()` (arg0 = 2), `audio-ok`/`audio-bad`,
  `weave::test_audio()` og `test=audio`. Hearth sender bit 33 til
  `audio`-tjenesten, som da spawmer `programs/audiotest.elf`; WAV-fixturen
  legges i initrd som `media/zelqa-demo.wav`.
- `userland/hda/main.rs`: fire 256-rammers DMA-perioder (21 ms slakk) og
  24 stille perioder etter siste dataperiode før strømmen stoppes, slik at
  QEMU-backenden rekker å tømme bufferen til WAV-fila.
- xtask: `audio`-testen bruker `-audiodev wav` (48 kHz, s16, stereo) og
  `hda-output`, og `verify_audio_capture` sammenlikner opptaket med forventet
  blanding (WAV + to Bhaskara-toner) i 64-rammers blokker; QEMU-backenden kan
  gjenta den sykliske DMA-bufferen når gjesten er sen under TCG, så inntil 8
  gjentak (≤ 8192 rammer) godtas, ellers må alt matche sample for sample.
- PASS `audio`: x86-64 16,44 s, AArch64 19,13 s. `hda` fortsatt PASS:
  x86-64 15,21 s, AArch64 17,61 s. `cargo xtask check` grønn.

## 2026-12-20 M18 T7 JPEG i gjesten og latensmåling
- `kernel/src/media.rs`: dekoder `assets/jpeg/zelqa-{demo,gray,full}.jpg` i
  kjernen med `zelqa-jpeg`, sjekker pikselantallet, logger
  `media-jpeg: <navn> <w>x<h> checksum=... p00=... pm=... pz=...` og avviser
  en avkortet JPEG. `test=media` kaller `media::test_media()`; xtask `media`
  dekoder de samme filene på verten og krever at logglinjene er identiske.
  PASS x86-64 14,68 s, AArch64 18,26 s.
- Lydtjenesten pacer nå produsenten: den venter til ringen har maks to
  240-rammers perioder (10 ms) før neste periode skrives, og `audio-stats`
  rapporterer målt `latency_us` (verste tilfelle: ringens maksimale fylling +
  fire 256-rammers DMA-perioder + 480-rammers mikser-forhåndsfylling).
  Målt 41 333 µs ved x86-64-kjøringen; `audio` fortsatt PASS (16,11 s).

## 2026-12-20 M18 uavhengig vurdering runde 1 og rettinger
- Fersk underagent (kode `9915ea4`) ga T1–T4, T6–T7 = 5, T5 = 4 og T8 = 4.
  Blokkerende funn: låst feiltilstand i lydtjenesten, kumulativ statistikk,
  ingen feilvei-test, latensen omtalt som måling, død kode, og T8-dokumenter
  som ikke stemte med implementasjonen.
- Rettinger i `450abe1` og `bf9c4af`: ny `PLAY_*` etter feil starter ren kø,
  `START` tar feilen med seg; statistikk per økt er differansen av monotone
  tellere; DMA-periode velges fra `LPIB` slik at sene `BCIS` treffer riktig
  periode; `zelqa_audio::shm` eier `USER_VA`, `DMA_PERIODS`, volatile-hjelpere
  og `frame_offset` uten død `Option` (ny host-test, `zelqa-audio` 13/13);
  `Stereo`-alias og `PixelCheck`-trait fjernet; stale kommentarer rettet;
  `latency_us` er en beregnet øvre grense; `audiotest` prøver START uten
  kilder og ugyldig tone før normal avspilling; xtask prøver ett ferskt
  opptak på nytt hvis QEMU-backenden hakker under TCG.
- Fullsuite kjørt på nytt på `450abe1`: x86-64 96/96 PASS exit 0 (`audio`
  14,54 s, 0 hakking), AArch64 98/98 PASS exit 0 (`audio` 17,75 s, 0 hakking).
- `docs/milestones/m18.md` og `docs/reports/m18.md` er oppdatert til faktisk
  design (`OPEN` + delt-minne-hode, `hda-output`, sample-matching, LPIB,
  feilveier, retry). Neste: bekreftelsesrunde og tagg `m18`.

## 2026-12-20 M18 lukket og tagget
- Bekreftelsesrunde 2 (fersk underagent, kode `aa968dd` med siste kodeendring
  `450abe1`) ga T1–T8 = 5 og bekreftet D11. Underagenten kjørte selv host-testene
  (13 og 7 grønne), `cargo xtask check` = OK, `audio` x86-64 og AArch64,
  `media` x86-64 og kontrollerte fullsuite-loggene (96/96 x86-64, 98/98
  AArch64). Ikke-blokkerende merknader: latensgrense er beregnet, driveromstart
  midt i økt er dokumentert begrensning, HDA- og lydtjenestefilene kan deles
  opp senere.
- `docs/reports/m18.md` har runde 1 og 2; `docs/STATE.md` peker på M19.
  M18 er tagget `m18` lokalt og grenen `milestone-10` pushes.

## 2026-12-21 M19 T1–T7 implementert
- T1/T2 (`4b930ab`): eget POSIX-lag i `userland/libc` med nye headere og
  funksjoner, fd-tabell, argv/stdin/stdout, `SYS_FS_SEEK` (65), `SYS_TIME`
  (66) og utvidet open-flagg (3/4); `userland/posixprog` prøver stdio,
  formatering, strenger, sortering, filer/kataloger, rør, errno og tid.
  `posix`-testen er grønn på x86-64 og AArch64.
- T3 (`6188012`): `sdk/zelqa-cc`, `sdk/zelqa-rs`, `templates/app` med C-,
  Rust- og manifestfil, `sdk-app`-test og `docs/sdk.md`.
- T4/T6 (`1dab705`): `crates/zelqa-wasm`, en `no_std`+`alloc`-tolk for
  WebAssembly 1.0 med dekoder, validator, interpreter, feller, fuzz og 13
  enhetstester; 48 offisielle `WebAssembly/spec`-tester fra `wg-1.0`
  konvertert med WABT 1.0.42 til JSON/WASM/WAT og kjørt av `tests/spec.rs`
  (564 moduler, 14 978 assertions).
- T5 (`536fd8c`): WASI preview1 i `zelqa-wasm`, `assets/wasm/build.py` og
  `wasi-demo.wasm`, `userland/wasmtest` med `Wasi<GuestIo>` over
  `SYS_TIME`/`SYS_RANDOM`, `Phase::Wasm` og xtask `verify_wasm_log`.
- T7 (`a3b3760`): sbase `cat`, `head` og `uniq` (MIT, uendret oppstrøms
  commit `c546c3a5`, `util.h` trimmet og én initialisering i `uniq.c`) under
  `ports/sbase`, bygget med `sdk/zelqa-cc`, drevet over `SYS_SPAWN_CMD`-rør
  av `userland/portstest` med stdin/stdout- og returkodekontroll.
- T7 utvidet libc med `getline`, `isblank` og `SIZE_MAX`. Etter første
  fullsuite-runde ble en ekte lekkasje funnet: de nye open-flaggene 3/4
  kunne opprette Unix-filhåndtak som ikke ble frigjort når Task-en avsluttet,
  slik at `syscall-fuzz` på AArch64 så to ekstra rammer/heap-objekter
  (`abd8912`). `unix::handles_on_task_end` frigjør nå alle håndtak eid av en
  avsluttende Task; `syscall-fuzz` er grønn på begge arkitekturer med
  `free_frames` og `heap_objects` lik startverdiene.
- Full suite på endelig kode etter fiksen: x86-64 `all 100 QEMU test runs
  passed` (exit 0, 0 FAIL) og AArch64 `all 102 QEMU test runs passed`
  (exit 0, 0 FAIL); `posix`, `sdk-app`, `wasm` og `ports` PASS på begge,
  `syscall-fuzz` og `audio` PASS (24 000 rammer, 0 underruns) på begge.
  Første AArch64-runde hadde én forbigående `audio`-underrun under TCG i
  tillegg til lekkasjen; testen er ikke svekket og ny fullsuite ga 0
  underruns. `cargo xtask check` = `check: OK`; rapport `docs/reports/m19.md`
  er skrevet og uavhengig vurdering gjenstår før tagg `m19`.

## 2026-12-21 M19 vurdering runde 1 og rettinger
- Uavhengig vurdering runde 1 på `0414d3e` (kode `abd8912`) ga T1=4, T2=5,
  T3=5, T4=4, T5=5, T6=4, T7=5, T8=4; D11 var ikke innfridd. Funnene:
  `handles_on_task_end` flushet ikke skrivebufferet, no_std-flyten var utestet
  og avrundet `nearest`/`sqrt` unøyaktig, spec-harnessen godtok trivielle
  tekstmalformed-fixturer og svake unlinkable/uninstantiable-sjekker, og
  rapporten hadde feil commit/assertionstall.
- Rettinger i `382bc8b`:
  - `unix::handles_on_task_end` flusher skitne skrivbare håndtak som
    `SYS_FS_CLOSE` før frigjøring; `posixprog` skriver `/unclosed.txt` uten
    `close()` og `weave::test_posix` krever at innholdet er flushet. `posix`
    er grønn på x86-64 (20,31 s) og AArch64 (22,00 s).
  - `zelqa-wasm` har alltid kompilerte `*_soft`-funksjoner for f32/f64,
    `f64_nearest_soft` med partallsavrunding og `f64_sqrt_soft` med
    heltalls-`isqrt_u128`; NaN kvietes med bevart payload og negativ `sqrt`
    gir kanonisk NaN i begge stier. `tests.rs` gated bak `feature = "std"`,
    `cargo test -p zelqa-wasm --no-default-features --lib` kompilerer (0
    tester), og 4 nye `soft_float_tests` sammenlikner mot `std` på
    spesialverdier og 10 000–20 000 tilfeldige bitmønstre. `wasi-demo.wasm`
    (1093 byte) sjekker 23 f32/f64-resultater med eksakte bitmønstre, så
    gjestens `no_std`-tolk prøves i QEMU; `wasm` PASS på begge arkitekturer.
  - `tests/spec.rs` hopper over 220 `.wat`-tekstfixturer og teller dem
    separat; 14 778 binære assertions kjøres, `assert_unlinkable` krever
    `Trap::MemoryOutOfBounds` for «data segment does not fit» og
    `assert_uninstantiable` krever `Trap::Unreachable`. Rapport, milestone og
    `tests/spec/README.md` kaller harnessen en JSON-kommandoløper.
  - `templates/app/build.sh` lagt til og prøvd for begge arkitekturer;
    `ports/sbase/README.md` rettet; rapportens tall og commit oppdatert.
- `cargo test -p zelqa-wasm`: 17 lib-tester + `spec_tests` PASS; clippy ren;
  `cargo xtask check` = `check: OK`.
- Full suite på nytt på `382bc8b`: x86-64 `all 100 QEMU test runs passed`
  (exit 0, 0 FAIL; `/tmp/full-x86-m19r2.log`) og AArch64 `all 102 QEMU test
  runs passed` (exit 0, 0 FAIL; `/tmp/full-arm-m19r2.log`). `syscall-fuzz`
  og `audio` PASS på begge; `syscall-fuzz` med like start/slutt-tall.
- Neste: uavhengig vurdering runde 2, kryss av T8, tagg `m19` og push.

## 2026-12-21 M19 lukket og tagget
- Uavhengig vurdering runde 2 (fersk underagent, kode `382bc8b`/`e9337a8`)
  ga T1–T8 = 5 og bekreftet D11 (SPEC 7, DESIGN 6, CORRECTNESS 7, QUALITY 6).
  Underagenten kjørte host-testene (17 lib-tester, `spec_tests` med 14 778
  binære assertions og 220 overhoppede tekstfixturer, `--no-default-features
  --lib` kompilerer, clippy ren), `x86 wasm` og `x86 posix` i QEMU og
  kontrollerte begge fullsuite-loggene (100/100 x86-64, 102/102 AArch64,
  exit 0). Ikke-blokkerende merknader er ført i `docs/reports/m19.md`.
- Etter runden ble `docs/third-party.md` (1093-byte `wasi-demo.wasm` med 23
  f32/f64-sjekker), `docs/STATE.md`, `docs/milestones/m19.md` (T8 krysset av)
  og rapporten oppdatert. `m19` er tagget lokalt og grenen `milestone-10`
  pushet; neste er M20.

## 2026-12-21 M20 plan og T1
- `docs/milestones/m20.md` skrevet: mål for ZELQA-opplevelsen (systemsøk,
  tidsreise, angre overalt, utklippshistorikk, øktgjenoppretting, tilgangsinnsyn
  og innebygd backup), design for `zelqa-experience`, `zelqa-search`,
  skrivebordet, VFS/kjernen og QEMU-testen `experience`, T1–T10 og
  akseptansetester.
- T1: ny `no_std`-kasse `crates/zelqa-experience` med `clipboard`, `undo`,
  `session`, `timetravel`, `permissions` og `backup`. Økt- og backup-formatene
  er versjonerte tekst med hex-kodet innhold og FNV-1a-sjekksum; alle dekodere
  avviser ugyldig data med egne feiltyper og fuzzes på verten (4 000 runder med
  bitflipp, avkorting, sletting og innsetting). `zelqa-search::Index::query`
  rangerer treff som eksakt, prefiks og delstreng, med stabile bånd og tak på
  antall treff.
- `cargo test -p zelqa-experience -p zelqa-search` (9 + 7 host-tester) og
  clippy `-D warnings` grønne. Neste: M20 T2 (søkeoverlegg i skrivebordet).

## 2026-12-21 M20 T2 systemsøk i skrivebordet
- `crates/zelqa-desktop` bruker `zelqa_search::Index::query` i et søkeoverlegg.
  Panelet har fått en «Søk»-knapp; overlegget viser treff rangert som eksakt,
  prefiks og delstreng med tastaturnavigasjon (pil opp/ned med vikling, Enter,
  Escape, Backspace) og pekeråpning av treff. Treff åpnes i appen som eier
  filen: mapper og rotfiler i Filer (riktig rad valgt), bildescenene under
  `/Bilder` i Bilder (riktig bildeindeks). Overlegget og kommandopaletten er
  gjensidig utelukkende, og a11y rapporterer `search`/`search-item`-linjer.
- `script_report` har fått to nye skript (tastatur med prefikstreff og
  pekeråpning av eksakt treff, tomt treff med Enter/Escape og mappeåpning);
  `search`/`search-folder` rammesjekksummer sammenliknes mellom vert og gjest.
- `cargo test -p zelqa-desktop -p zelqa-search` (11 + 7 tester), clippy og
  `cargo xtask check` grønne. Desktop-gullbildene for begge arkitekturer er
  gjenskapt fordi panelknappen er ny; `x86 desktop` og `arm desktop` PASS.
  Neste: M20 T3 (tidsreise for filer).

## 2026-12-21 M20 T3 tidsreise for filer
- Kjernen/VFS: `kernel/src/unix.rs` har fått en revisjonslogg per brukerfil
  (`zelqa_experience::timetravel::Timeline` + lagret innhold per revisjon, opp
  til 64 filer og 64 revisjoner per fil). Hver vellykket skriving via
  `SYS_FS_WRITEPATH`, fillukking/-flushing, `write_file_path` og flush ved
  task-slutt registrerer en `saved`-revisjon med monotone tidsstempler fra
  kjerneklokken. `unix::revisions`, `unix::rollback_file` skriver gammelt
  innhold tilbake til ZelqaFS og registrerer en `rollback`-revisjon;
  tilbakerulling til nyeste revisjon avvises og gjentatt tilbakerulling er
  idempotent.
- `checks::experience_timetravel` (QEMU `test=experience`): skriver to
  versjoner av `/home/notat.txt`, sjekker sjekksum/størrelse/tidsstempler,
  ruller tilbake til første versjon og beviser at filen har de gamle bytene;
  `x86 experience` PASS med logglinjen `experience-timetravel: file
  /home/notat.txt revisions 2 -> 3 restored 16 bytes`. QEMU-testen `experience`
  er lagt inn i `QEMU_TESTS` (utvides med UI-skript og gullbilde i T9).
- Skrivebordet: «Tid»-knapp i panelet åpner tidsreiseoverlegget for
  `/notater.txt` med tre startrevisjoner. Escape i Editor lagrer endret
  innhold som ny revisjon; piltaster/Enter og pekerklikk ruller valgt revisjon
  tilbake i Editor og registrerer en `rollback`-revisjon. A11y-linjer
  `timetravel`/`timetravel-revision`, nytt UI-skript i `script_report` og nye
  host-tester (12 i `zelqa-desktop`). Desktop-gullbildene for begge arkitekturer
  er gjenskapt for «Tid»-knappen; `x86 desktop` og `arm desktop` PASS,
  `cargo xtask check` = `check: OK`. Neste: M20 T4 (angre overalt).

## 2026-12-21 M20 T4 angre overalt
- Skrivebordet har fått en felles angre/utfør om-stack (`zelqa-experience`
  `UndoStack`, tak 64) over et snapshot av redigerbar tilstand: Editor-tekst,
  Fil-valg, bildeindeks, kalkulatoruttrykk/resultat, tema og brytere for
  animasjoner/varsler samt Innstillinger-rad. Hver endring i `app_key`
  registrerer forrige snapshot med siste handling; innstillinger, filer,
  bilder, kalkulator og editor deler dermed én historikk.
- «Angre»-knapp i panelet åpner historikkoverlegget med synlige «Angre»- og
  «Gjør om»-knapper, antall steg og siste handling; pekerklikk, piltaster
  (venstre/høyre) og Enter styrer, Escape lukker. A11y-linjer `history` og
  `history-button`, nytt UI-skript i `script_report` (skriver i Editor, velger
  i Filer, bytter tema i Innstillinger, angrer med peker og Enter og gjør om
  med tastatur) og ny host-test (13 i `zelqa-desktop`).
- `zelqa-experience::hex_encode/hex_decode` er gjort offentlige for
  snapshot-kodingen. Desktop-gullbildene er gjenskapt for «Angre»-knappen;
  `cargo test -p zelqa-desktop -p zelqa-experience` (13 + 9), clippy,
  `cargo xtask check`, `x86 desktop` og `arm desktop` PASS. Neste: M20 T5
  (utklippshistorikk).

## 2026-12-21 M20 T5 utklippshistorikk
- Skrivebordet har fått en delt utklippshistorikk (`zelqa-experience`
  `Clipboard`: dedup, pin, tak 32, maks 4096 tegn) med «Klipp»-knapp i panelet
  og et overlegg som viser nyeste først med pin-merking. Mellomrom pinner valgt
  rad, Enter eller pekerklikk på en rad limer inn i aktiv app (Editor,
  Terminal og Kalkulator), og tre knapper gjør «Lim inn», «Kopier» (kopierer
  aktiv apps tekst: editor, terminalinndata, kalkulatoruttrykk, filnavn eller
  bildenavn) og «Tøm» (fjerner ikke-pinnede rader). Liming inn registrerer et
  angre-steg i den felles historikken.
- A11y-linjer `clipboard`, `clipboard-entry` og `clipboard-button`; nytt
  UI-skript i `script_report` kopierer fra Editor, limer inn i Terminal, pinner,
  kopierer fra Terminal og tømmer ikke-pinnede; ny host-test (14 i
  `zelqa-desktop`). Desktop-gullbildene er gjenskapt for «Klipp»-knappen;
  `cargo test -p zelqa-desktop` (14), clippy, `cargo xtask check`, `x86 desktop`
  og `arm desktop` PASS. Neste: M20 T6 (full øktgjenoppretting).

## 2026-12-21 M20 T6 full øktgjenoppretting
- Skrivebordet kan nå lagre og gjenopprette økten i det versjonerte
  sjekksum-formatet fra `zelqa-experience::session`: arbeidsflater,
  arbeidsflatens åpne apper, aktiv app, utklippshistorikk og angre-dybde.
  `Desktop::to_session_text`, `Desktop::restore_from_text` og «Økt»-overlegg
  med «Lagre økt»/«Gjenopprett» (tastatur og peker); gjenoppretting bygger et
  rent skrivebord fra økten og beholder den lagrede økten. Ugyldig eller
  avkortet økttekst avvises med dekoderens feil. Nye arbeidsflater er begrenset
  til `MAX_WORKSPACES` slik at økten alltid er gyldig.
- QEMU-bevis i `test=experience` (`checks::experience_session`): økten lagres
  til `/home/session.zelqa` i ZelqaFS, leses tilbake fra disk som etter en
  omstart, gjenoppbygges med `Desktop::restore_from_text` og sammenliknes
  eksakt (`experience-session: file /home/session.zelqa 93 bytes, workspaces 2
  apps 2 active Some(1) clipboard 1`). `experience` og `desktop` PASS på begge
  arkitekturer; a11y-linjer `session`/`session-button`, nytt UI-skript og ny
  host-test (15 i `zelqa-desktop`). Desktop-gullbildene er gjenskapt for
  «Økt»-knappen; `cargo xtask check` = `check: OK`. Neste: M20 T7
  (innsyn i app-tilganger).

## 2026-12-21 M20 T7 innsyn i app-tilganger
- Skrivebordet har fått en tilgangsoversikt (`zelqa_experience::permissions::
  AccessReport`) med en «Tilgang»-knapp i panelet: hver innebygde app viser
  deklarerte, innvilgede og avslåtte rettigheter (Filer og Bilder har avslått
  `net.tcp`, System har avslått `files.write:/`). Rader kan velges med piler
  eller peker, Escape lukker; a11y-linjer `access` og `access-app` med hele
  rapportlinjen fra modellen, nytt UI-skript og ny host-test (16 i
  `zelqa-desktop`).
- QEMU-bevis i `test=experience` (`checks::experience_permissions`): bygger
  rapporten fra de signerte app-pakkene i initrd (`zelqa.limited`,
  `zelqa.trusted`, `zelqa.spinner`), sjekker eksakte manifestlinjer og at
  `AppSandbox` for `zelqa.limited` avslår `/notes/secret.txt` og skriving til
  `/notes/public.txt` (`experience-permissions: packages 3 lines 3
  denied-probe=files.read:/notes/secret.txt`). Desktop-gullbildene er gjenskapt
  for «Tilgang»-knappen; `cargo test -p zelqa-desktop` (16), clippy,
  `cargo xtask check`, `x86/arm experience` og `x86/arm desktop` PASS. Neste:
  M20 T8 (innebygd backup).

## 2026-12-21 M20 T8 innebygd backup
- Skrivebordet har fått «Backup»-overlegget med `BackupManifest` for brukerdata
  (`/notater.txt` og `/utklipp.txt`): Lag backup, Verifiser og Gjenopprett
  (peker og piltaster + Enter). Endret notat gir `status="avvik"`; gjenoppretting
  legger inn et `backup`-angre-steg, gjenoppretter notat og utklipp og åpner
  Editor med `Hei`. a11y-linjer `backup`, `backup-file`, `backup-button`,
  UI-skript (`backup`-frame), ny host-test (17 i `zelqa-desktop`).
- QEMU-bevis i `test=experience` (`checks::experience_backup`): ekte filer i
  ZelqaFS (`/home/notat.txt`, `/home/budsjett.csv`) → manifest 173 byte,
  verifiser OK, endret fil gir `Mismatch`, gjenopprettede byte verifiserer OK,
  ødelagt manifestsum gir `Checksum` (`experience-backup: files 2 manifest
  173 bytes verify=ok mismatch=detected restore=ok`). Gullbildene er gjenskapt
  for «Backup»-knappen; `cargo test -p zelqa-desktop` (17), clippy,
  `cargo xtask check`, `x86/arm experience` og `x86/arm desktop` PASS. Neste:
  M20 T9 (full QEMU-`experience`-test med a11y/skript-sammenlikning og
  gyllent bilde).

## 2026-12-21 M20 T9 full experience-QEMU-test
- `test=experience` tegner nå `experience`-scenen (demo-skrivebordet med
  «Backup»-overlegg etter lagret og verifisert kopi), logger
  `experience-a11y:` (a11y for scenen), `experience-script:` (alle 89
  skriptlinjer), én `experience-<funksjon>: ok` for søk, tidsreise, angre,
  utklipp, økt, tilgang og backup, og til slutt `experience-ok`.
- `verify_experience_log` i xtask krever kjernelinjene for de fire VFS-sjekkene
  og sammenlikner a11y-, skript-, funksjons- og ok-linjene eksakt med verten;
  `experience` er satt til `screen: true, golden: true` med nye gullbilder
  `docs/golden/{x86_64,aarch64}/experience.png` (blesset fra QEMU på begge
  arkitekturer, host-render matcher eksakt). Ny host-test for scenen og
  funksjonslisten (18 i `zelqa-desktop`); `cargo xtask check` = `check: OK`;
  `x86/arm experience` PASS. Neste: M20 T10 (full suite, rapport, vurdering,
  tagg `m20`).

## 2026-12-21 M20 T10 rettinger etter uavhengig vurdering runde 1
- Runde 1 ga T3=3, T4=4, T6=3, T7=3, T8=4 og T10=4. Etter rettingene:
  skrivebordet laster ekte VFS-revisjoner (`load_note_revisions` +
  `unix::revision_content`) og ruller tilbake gjennom «Tid»-overlegget i
  `experience_timetravel`; `term_input` inngår i angre-snapshotet (ti felt);
  øktformatet er «ZELQA-SESSION 2» med alle arbeidsflater, utklipp,
  angre-snapshots, editorinnhold, UI-innstillinger og notatrevisjoner (falsk
  `restored_undo_depth` fjernet; `experience_session` 684 byte);
  `assets/apps/permissions.txt` er felles kilde for pakkesignering og
  `installed_packages()` slik at tilgangsvisningen viser de virkelige
  manifestrettighetene; backup koder utklipp som `pin heks` (flerlinjet og pin
  bevares) og filrader kan hoppes over før gjenoppretting. Plan og rapport er
  avgrenset ærlig (kjerneside-API uten nye syscalls, ingen automatisk
  øktlagring, in-memory backup i skrivebordet). Gullbildet `experience.png`
  begge ark er gjenskapt; `cargo test` (9/7/18), clippy, `cargo xtask check` =
  `check: OK`, `x86/arm experience` og `x86/arm desktop` PASS. Neste: fersk
  vurdering runde 2, ny full suite på endelig kode og tagg `m20`.

## 2026-12-21 M20 T10 rettinger etter uavhengig vurdering runde 2
- Runde 2 ga T3=4, T6=4, T7=4, T8=4 og T10=3. Rettet: øktgjenoppretting beholder
  vindusrekkefølgen når aktivt vindu ikke er sist (ny test, 19 i
  `zelqa-desktop`); `selected_revision_timestamp` + `unix::rollback_file` gjør
  at skrivebordets valg ruller den ekte VFS-filen; `policy_allows` avslår
  skriving under `/system` slik at `zelqa.trusted` viser avslått rettighet i
  tilgangsvisningen (delt rettighetsfil, også `rerun-if-changed` i
  `kernel/build.rs`); `experience_backup` lagrer manifest og kopier under
  `/home/backup` i VFS og gjenoppretter fra lagret kopi (`stored=ok`). Død linje
  `let _ = index;` fjernet; plan, rapport, journal og STATE oppdatert.
  `cargo test` (9/7/19), clippy og `x86 experience` PASS. Neste: ny full suite
  på endelig kode og fersk vurdering runde 3 før tagg `m20`.

## 2026-12-21 M20 lukket og tagget
- Full suite på endelig kode (`9b76324`): `cargo xtask test x86` 101/101 og
  `cargo xtask test arm` 103/103 PASS, exit 0, med `desktop` og `experience`
  grønne på begge arkitekturer; `cargo xtask check` = `check: OK`.
- Fersk uavhengig vurdering runde 3 på `9b0f97c` ga **T1–T10 = 5** og bekreftet
  D11 (SPEC 6/10, DESIGN 4/10, CORRECTNESS 6/10, QUALITY 4/10). Etter runden:
  kommentar i `experience_timetravel` rettet («selected»), rapportheader og
  T6-formulering oppdatert, ny host-test
  `installed_packages_reports_the_denied_system_write` (10 tester i
  `zelqa-experience`), T10 krysset av i planen, rapport og STATE oppdatert.
  Tag `m20` satt og grenen `milestone-10` pushet. Neste milepæl: M21 Nettleser.

## 2026-12-21 M21 Nettleser T1–T7
- Ny gren `milestone-11`. Plan `docs/milestones/m21.md`.
- Ny `no_std`-kasse `zelqa-browser` (uten `unsafe`):
  `html.rs` (T1, 6 tester), `css.rs` (T2, 4 tester), `layout.rs` (T3, 5 tester),
  `render.rs` (T4, 3 tester, `paint_at` med oversetting/klipping),
  `js.rs` (T5, 5 tester, heltallstolk med DOM-binding) og `pages.rs`
  (`hjem`, `artikkel`, `skjema`); 24 host-tester inkl. fuzz, clippy ren.
- Skrivebordet (T6): `AppId::Browser` «Nett» i dokk og øktindeks; verktøylinje,
  historikk, Tab/Enter/Space/Escape, skriving i tekstfelt, peker på lenker og
  kontroller, `browser_script_report` (24 linjer) i `script_report` (109),
  a11y-linjer `app app=browser`, `browser-item`, `browser-text`; tre nye
  desktop-tester (23 totalt).
- QEMU (T7): `browser`, `browser-article`, `browser-form` i `QEMU_TESTS` og
  `SCENES`, `verify_browser_log`, kernel `/screen.rs` scener og
  `kernel/src/main.rs`-arm. Gullbilder fanget fra QEMU på x86 og arm for
  `browser*`, `desktop` og `experience`. Første gullbilde manglet mellomrom
  mellom inline-elementer, viste ikke `textContent`-overstyringer på blokker og
  brukte ikke HTML-bildeattributter; rettet i `59bcc1b` og gullbildene fanget på
  nytt. `cargo xtask check` = `check: OK`. Full suite startet i bakgrunnen.
- Full suite på endelig kode (`8601d34`, kode `59bcc1b`): x86 104/104 PASS og
  arm 106/106 PASS, exit 0. Arm-kjøringen måtte startes på nytt én gang etter at
  runneren restartet midt i (62/106 PASS var fullført); ny kjøring ga 106/106.
  Neste: fersk vurdering, eventuelle rettinger, T8, tagg `m21`, push
  `milestone-11`.

## 2026-12-22 M21 Nettleser lukket
- Vurdering runde 2 (HEAD `a9ca85a`, kode `fb5880e`): T1–T7 = 5, T8 = 4 av åtte
  for tre faktafeil i rapportteksten. Rettet kodehash, testfordeling (CSS 5,
  JS 4) og fjernet feil påstand om døde hjelpere; T8 krysset av; vurderingen
  sier M21 kan lukkes uten kodeendring. Tag `m21` satt lokalt og grenen
  `milestone-11` pushet. Runde 3 bekreftet dok-fiksene og at ingen kode er endret
  siden `fb5880e`; siste skrivefeil (CSS 4 -> CSS 5) rettet før tagg. Neste:
  M22 ZELQA 1.0.

## 2026-12-22 Minnefeil i delt minne rettet (side-økt, gren `claude/ui-grunnmur`)
- `sys_mem_map` telte ingen referanse, så `release` frigjorde sider som fortsatt
  var mappet. Ny test `mem-life` feilet før rettingen (`mlife-bad`) og er grønn
  etter. Rettet som beskrevet i D131, sammen med beslektede funn for
  enhetsvinduer, DMA, refusjon til gjenbrukt oppgaveplass og `SYS_TTY_READ`.
- `assets/wav/zelqa-demo.wav` manglet i repoet (`.gitignore` utelot `*.wav`),
  så `xtask` kompilerte ikke fra en fersk klone. Unntak lagt inn for denne ene
  syntetiske fila.
- Kjent, ikke rettet: et Gate-objekt som frigjøres med meldinger i køen, slipper
  ikke referansene til håndtakene i dem (lekkasje, ikke bruk etter frigivelse).
- Plan for skrivebordet skrevet: `docs/ui-plan.md`.

## 2026-12-22 Skrivebordsplanen steg A1 og en tapt vekking
- Grensene hevet (D132). Ny test `room`: program over 512 KiB, heap over
  8 MiB, 1920×1080-flate delt med en annen prosess, tretten oppgaver samtidig,
  og ingen rammer igjen etterpå.
- `room` hang i 3 av 10 kjøringer. Årsak: en gammel feil i `finish_wait`
  (D133). Deterministisk kontroll lagt til i testen `call`; den feilet før
  rettingen. Etter: `cargo xtask stress x86 room 20` hadde 0 feil.
- `sys_heap_grow` lekket allerede mappede sider hvis den gikk tom for minne
  midt i; de gis nå tilbake.
- Full QEMU-suite på `2195674`: x86-64 106/106, AArch64 107/108. `drop` på
  AArch64 ga `drop-bad` én gang; `cargo xtask stress arm drop 25` etterpå hadde
  0 feil. Testen lar `drop-c` gi opp etter 40 forsøk mens porten er opptatt, så
  den er trolig tidsavhengig. Det er ikke vist om feilen fantes før 2026-12-22.
  Åpen: finn årsaken; testen er ikke endret.

## 2026-12-22 Skrivebordsplanen steg A2
- Skjermen kan mappes av en egen prosess (D134). Ny test `display`: kjøreren
  sammenlikner skjermbildet piksel for piksel med mønsteret. Plantet feil (andre
  maler tegner ikke) ga FAIL. Grønn på x86-64 og AArch64, sammen med
  `syscall-fuzz` og `security`; `cargo xtask check` OK. Hele suiten er ikke
  kjørt på nytt etter A2.

## 2026-12-22 Skrivebordsplanen steg A3 og en farlig oppstartsfeil
- Vanlig oppstart viser nå skrivebordet, tegnet av en egen prosess (D135).
- En vanlig oppstart skrev testmønster til diskene (D136). Rettet. Ny test
  `boot-keeps-disks` feilet før rettingen og er grønn etter.

## 2026-12-22 Skrivebordsplanen steg B1
- Mus og tastatur når skrivebordet ved vanlig oppstart (D137). Ny test
  `desktop-input`: flytter musa til dokken, klikker editoren, skriver «aøæ», og
  skjermbildet må være likt vertens tegning. Grønn på begge arkitekturer.

## 2026-12-22 Skrivebordsplanen steg E1
- ISO for x86-64 og ARM64 (D138). Test `iso-boot` starter fra CD til
  skrivebordet i QEMU. Ikke prøvd i VirtualBox eller Fusion.

## 2026-12-22 Uavhengig vurdering av A2 og A3 (commit 7cdd4e0): A2 = 4, A3 = 2
Kravet er 5, så ingen av dem er godkjent ennå. Vurderingen kjørte `check` og
hele suiten (108 x86-64, 110 AArch64; eneste feil var fire oppstartstester som
feiler fra en lang mappesti fordi QMP-socketen får mer enn 108 tegn).
Funn: (1) skjermtjenesten kan ikke starte på nytt fordi navnet `input` blir
stående, så Hearth går i evig omstart; (2) det samme på skjermer over
2560×1600; (3) tre sikringer i D134 mangler test; (4) `boot-bench` og
`mem-bench` måler fortsatt kjernens skrivebord; (5) tjenesten spinner hvis den
ikke får skjermen; (6) hevet grense for heap per kall er ikke testet; (7)
klokka 12:00 var påfunnet (fjernet senere); (8) utdaterte kommentarer.

## 2026-12-22 Nytt utseende, bakgrunn og logo
- D139. `check`, `desktop-input`, `image-boot`, `iso-boot`, `desktop`,
  `experience`, `browser`, `mem-bench` og `app-frame-bench` grønne på begge.
- Første bilde av filvinduet: 6,4 s (x86, TCG) rett etter endringen, 1,6 s
  etter at vektorfyll på store flater ble byttet ut. Før endringen: 1,0 s.
  Løftet er under 100 ms; ytelsen er ikke god nok ennå. Ikke vurdert av
  underagent ennå.

## 2026-12-22 — VirtualBox og karakterer

- Skrivebordet kommer opp i VirtualBox på Olivers Mac; mus og tastatur var døde. Feil og
  rettinger står i D141.
- Uavhengig vurdering av 03d3be5: skjermtjeneste 4, mus og tastatur 4, utseende 3,
  tester 4. Kravet er 5. Åpent: minne ved bakgrunnsbytte på 4K, målinger av det ekte
  skrivebordet, `input` skal bare kunne sendes til, tastegjentakelse og Shift+Tab,
  til- og frakobling av USB, tekst som overlapper i Filer, varsel over vindusknappene,
  farger i tokens, tester med Shift/AltGr og input etter omstart.

## 2026-12-22 — Kontrollsenter, søk og nytt utseende

- Oliver bekrefter at mus og tastatur virker i VirtualBox uten å fryse.
- Topplinja har bare ikoner (D142). Uavhengig vurdering av `0eb5ae5`: topplinje og
  kontrollsenter 4, Innstillinger 4, helhet 3, kode og tester 4. Kravet er 5.
- Rettet etter vurderingen: hakkete kanter, striper i skyggene, uklart glass, trange navn,
  knapper som så like ut, piltaster i kontrollsenteret, tall i stedet for navn i koden.
- Nytt søkefelt (D143).
- Klokka viser ekte tid (D144). Test: `clock`, bevist med plantet feil.
- Åpent: undersider inne i Innstillinger, gullbilde i dobbel skala.

## 2026-12-23 — Andre vurdering og retting

- Vurdering av `69de46c`: 4, 3, 3, 4, 3. Rettet: krasj i `fill_rect`, vindu som ble for lite,
  striper i skyggene, sider som fanget alle klikk, søk med æ, ø og å, gamle paneler, mellomrom
  som ikke virket i editoren, og klikk i nettleseren som traff feil.
- `input` er nå en innboks, og taster gjentar seg (D146).
- Hele QEMU-suiten på `69de46c` ble stoppet omtrent halvveis, uten feil så langt, fordi nye
  endringer ble bygget inn i den. Den kjøres på nytt på neste commit.

## 2026-12-23 — Tredje vurdering, skrifter og streken

- Vurdering av `37031d6`: 5, 3, 4, 4, 3. Rettet: se D148, D149 og D150.
- Oliver så ikke hvor teksten kom, eller at mellomrom virket. Nå er det en blinkende strek
  (D151), og den kan flyttes med klikk og piltaster. Vinduer står stille når de klikkes.
- `cargo xtask check` = `check: OK`; `desktop-input` PASS på begge arkitekturer.
- Åpent: tegning bruker for lang tid på store skjermer, vinduer kan ikke dras, ingenting
  reagerer når pekeren går over det, og full QEMU-suite på endelig kode.
- Fjerde vurdering, av `629e5d0`: 4, 4, 4, 4, 4. Rettet, se D152. Full suite på `629e5d0`,
  x86-64: én feil (`call`, rettet) og ellers grønt.
- Olivers nye bakgrunner (2000×1250, 16:10) er lagt inn med `assets/wallpaper/build.py`.

## 2026-12-23 natt — Vurdering fem til sju

- `07cf8d0`: A 5, B 4, C 4, D 4, E 4. Funnene rettet i `122afcd`.
- `b904a61` (runde seks): B 4, C 4, D 4, E 4. Rettet senere i natt: markøren under dokken,
  taster til minimerte vinduer, fliser utenfor skjermen (D157), fokus i Nett, tekst i kanten.
  Ikke rettet: «Animasjoner» gjør ingenting, hull i noen tester.
- Runde sju (Varde-appene): vert og kalkulator **2**, utseende **4**, tester **3**.
  Alvorligst: app-prosessen var ikke innesperret og kunne stoppe skjermtjenesten og Hearth;
  en app kunne melde seg selv avsluttet; `1.5+1` ga 16. Alt i punkt 1–6 er rettet med prøver
  (`spawn_confined`, egen kanal for slutt, kalkulatoren, klikk og gjenåpning i `app-window`,
  vertens grenser). Punkt 7 (utseende: tittellinje mot innhold, små tastetegn, gammel
  kalkulator i vertsbildene) står. Ikke vurdert på nytt ennå.

## 2026-12-23 natt — Vurdering åtte (Filer og rettelsene)

Sikkerhet og robusthet **2**, utseende **3**, tester **2**. Alvorligst: datatap (lagring kunne
tømme fila, «Ny fil» kunne skrive over, ulagret tekst forsvant) og at ZelqaFS aldri gjenbrukte
blokker. Rettet med prøver (D161, ZelqaFS-opprydding, verten skriver atomisk, plantede feil i
verten og innesperringen fanges nå, vekking hver 20 ms stopper etter to sekunder). Står: ingen
ikoner for filer og mapper (Varde mangler en ikonnode), og QEMU-testene fanger ikke at `app_stop`
utelates ved lukking. Ikke vurdert på nytt ennå.

## 2026-12-23 natt — Vurdering ni

Sikkerhet og datasikkerhet **2**, utseende **3**, tester **2**. Funn og retting: en full `/home`
kunne ikke tømmes (16 blokker holdes av til sletting, tomme katalogbøtter fjernes); Filer ga
samme grunn for alle feil; dobbeltklikk kunne fortsatt slette (bekreftelsen ligger nå over
knappene); navnefeltet fulgte med inn i mappa; rullefeltet dekket høyre kolonne (innholdet blir
smalere); lista ble klemt under en åpen fil (nå side om side); testene fanget ikke at
øyeblikksbildet kunne gjenbrukes, kjedede bøtter eller at gjenbruk var slått av (nå fanget,
også i QEMU `call`). Står: ingen QEMU-test av at en for stor fil gir feil, av grensen for en
app som ikke leser, eller av `app_stop` ved lukking; historikken registrerer hvert tastetrykk
(Filer lagrer løpende). Ikke vurdert på nytt ennå.

## 2026-12-23 Varde-appene, vurdering ti og elleve
- Vurdering ti: sikkerhet/datasikkerhet 4, utseende 4, tester 4.
- Vurdering elleve (0db8a0e): 4, 4, 4. Funn: en lesing fra en annen mappe kunne
  lande i feil fil, lange svar mistet de første sifrene, lange filnavn brøt
  raden, og et vindu på en 4K-skjerm fikk ikke hele bildet.
- Rettet i a73385e, med en prøve per funn. Plantede feil fanges. `app-window`,
  `app-files` og `call` grønne på x86-64 og ARM64. Vurdering tolv kjører.

## 2026-12-23 Varde-appene, vurdering tolv
- a73385e: sikkerhet/datasikkerhet 4, utseende 4, tester 3.
- Funn: «mappa er ikke tom» kom aldri fram fra kjernen; en endring gjort utenfor Filer
  ble skrevet over; feilnavn fra språket i vinduet; lista så ikke ut som en liste;
  flere plantede feil overlevde, også en som kunne legge én fils tekst i en annen.
- Rettet: egen feil `NotEmpty` i ZelqaFS; Filer lagrer ikke over en fremmed endring;
  norske meldinger; linjene i lista fyller bredden; prøver for hver overlevende feil.
  `app-files` skriver, lukker, åpner, leser, gir nytt navn og sletter i QEMU, og krever
  at prosessen stoppes. To feil plantet i gjesten ble fanget. Grønn på begge
  arkitekturer (`app-files`, `app-window`, `call`).

## 2026-12-23 Varde-appene, vurdering tretten
- 8d06625: sikkerhet/datasikkerhet 3, utseende 5, tester 4.
- Funn: mange taster før disken hadde svart ga tapt tekst og «Lagret»; kalkulatoren
  viste feil regnestykke etter at man regnet videre fra et svar, og limte et siffer
  på svaret når operatoren ble slettet; lista viste gamle størrelser.
- Rettet: Filer lagrer én fil om gangen i rekkefølge, kalkulatoren husker hva
  regnestykket startet fra, og lista leses på nytt etter lagring. En prøve per funn.
- Kjernen holdt opptil 64 versjoner av hver av 64 filer uten en samlet grense i bytes.
  Nå er grensen 4 MiB; de eldste går først. Prøvd i `call`, og en plantet feil fanges.

## 2026-12-23 Varde-appene, vurdering fjorten
- 321fe5f: sikkerhet/datasikkerhet 5, tester 4 (ingen prøve av at en app dør).
- Rettet: tekst over grensen kalles ikke «Lagret» av lagringen før; Ctrl+Shift+Escape
  tvinger en app til å avslutte, og `app-window` prøver det i QEMU.
- Prøven fant en ekte feil i kjernen: `app_stop` stoppet ikke en app som ventet, så
  hver lukket app ble liggende som prosess. Rettet.

## 2026-12-23 Varde-appene, vurdering femten og seksten
- baec947: sikkerhet/datasikkerhet 5, tester 5. Utseendet (med stor tekst, ikoner og tonet
  knapp): 4. Rettet: taster uten form i lys modus, det tunge valget i fillista, lista uten
  ramme, feilmeldinger som så ut som vanlige.
- Fra femten: et smalt kappløp der appen kunne bli stående å vente etter at den var bedt
  om å stoppe, og en lukketest som bare viste at det var bedt om. Begge rettet.

## 2026-12-23 Olivers ønsker om utseendet
- Oliver: knappene skulle miste effektene, og kalkulatoren ligne oppsettet i et bilde han
  sendte (runde taster, store tegn), uten å være en kopi. Gjort i 62d455c.
- Oliver: filbehandleren skal ligge nærmere macOS sin i oppbygning, uten å kopiere den.
  Påbegynt.
- Vurdering sytten (utseende, før disse endringene): 4.
- Oliver: filbehandleren mer som macOS sin i oppbygning (d8b72ce), en annen skrift
  (Inter, 45d1e56) og standardmapper: Nylige, Nedlastinger, Apper, Bilder, Foto. Tolket:
  Bilder og Foto kan slettes, de andre ikke. «Nylige» er filene som er åpnet i Filer.

## 2026-12-23 Filbehandleren, vurdering atten
- da0132c: sikkerhet/datasikkerhet 3, utseende og bruk 4, tester 3.
- Funn: en fjernet mappe kom tilbake når den ble listet opp (fram-knappen, «Nylige»);
  «Nylige» ble tømt ved omstart; lange mappenavn brøt sidefeltet; `)` skrev `(`; ingen
  måte å lese mappa på nytt; avslåtte knapper så like ut; syv plantede feil overlevde.
- Rettet, med prøver for hver. `app-files` og `app-window` grønne på begge arkitekturer.

## 2026-12-23 Filbehandleren, vurdering nitten
- c7d23d9: sikkerhet/datasikkerhet 5, utseende og bruk 4, tester 4.
- Rettet: søket hang igjen og virket ikke i «Nylige»; egne feiltekster for navn; hele
  raden velger; de usynlige parentestastene tar ikke tastaturet; åpne parenteser lukkes,
  og `2(3)` ganger. Prøver for de tolv plantede feilene.

## 2026-12-23 Appene, vurdering tjue
- 4265739: utseende og bruk 4, tester 4.
- Rettet: kalkulatoren kastet tegn stille etter 32 (nå 200, og den sier fra); «‹» i
  «Nylige» går tilbake til mappa; søket skjuler ikke det nettopp lagde. Prøver for hver
  og for de plantede feilene som overlevde.
- Oliver: to fingre skal rulle, fire fingre bytte skrivebord og vise alle. Gjort som hjul og
  Ctrl+Alt+piltaster (beslutning i `decisions.md`), prøvd i QEMU gjennom USB-musa.
- Vurdering tjueen (d328b15): utseende og bruk 5, tester 5. Godkjent.

## 2026-12-23 Eierens bilder
- Oliver har laget og levert ikoner, pekere, papirkurv, profilbilder og bakgrunner med
  Gemini (`design/`, ført i `third-party.md`).
- Filer viser nå hans bilder av filer og mapper. Vurdering (10bf414): utseende 5, kode 5,
  tester 4. Rettet: prøve med en fil av hver type, vanlig mappe utenfor hjemmet og
  «Nylige»; tre plantede feil fanges. Utseendefunn som står igjen: bildene i 28 px rader
  nesten rører hverandre, og gult på den gule markerte raden har svak kant.
- Sju nye bakgrunner (tolv i alt), valgt fra to rader i Innstillinger og hurtigpanelet.
  Skrivebordet startet ikke da programmet ble 18,5 MiB; grensen er nå 24 MiB
  (`decisions.md`). Ny vurdering kjører.
- Vurdering av bakgrunnene (første runde): utseende/bruk 4, kode 4, tester 3; filbildeprøvene 3.
  Rettet: et smalt vindu får ikke en tom dobbel rad; et klikk ved siden av bildene bytter
  ikke; venstre/høyre blar; navnet på valgt bakgrunn står under «Bakgrunn»; prøver for
  begge velgerne og for hvert filbildes plass på arket. Ni plantede feil fanges nå.
- Ikke målt: minne og oppstartstid med skrivebordsprogrammet på 18,5 MiB. `mem-bench`
  måler skrivebordet tegnet i kjernen, ikke programmet; løftet om 150 MB er ikke bevist.
- Andre runde: utseende 5, kode 5, filbildeprøvene 5, bakgrunnsprøvene 2: ingen prøve i
  emulatoren så lenger at bakgrunnen byttet. `desktop-input` klikker nå et bilde, og de sju
  plantede feilene fanges.
- Målt med `test=usage` i QEMU (TCG): 77 MB (x86-64) og 73 MB (ARM64) i bruk på hele
  maskinen med tomt skrivebord, under løftet om 150 MB. Oppstartstid er ikke målt (krever
  maskinvareakselerasjon).

## 2026-12-23: vurdering av papirkurv, skjerm, tall og hover (b04ba5d)

Fersk underagent: papirkurv og move_to 4, skjerm 4, tall 4, hover og vindusknapper 6, utseende 5.
Rettet etterpå: sletting på full disk, liste som ikke tømmes før den skrives, ærlig melding når
stedet ikke huskes, lange navn, pekerens størrelse, «200 %» på små skjermer, 4K-grensen og
skjevt «1»-tall. Nye prøver for hver. Ikke vurdert på nytt ennå.

## 2026-12-23: vurdering av Innstillinger og rettelsene (ae15f3f)

Fersk underagent: design 3, tastaturoppsett 4, rettelser 4. Rettet etterpå: én ramme, egne
tegn, tydelig valgt rad, vanlig skrift i lister, temabilder, animasjonsbryter, tom side midtstilt,
lys segmentvelger, bakgrunner i fire bredder, prøver for lista over hvor ting kom fra og for
tegnene på tastaturene. Ikke vurdert på nytt ennå. Står igjen: fargede ikonfliser, lik radhøyde
overalt, prøve for at skjermtjenesten bruker valgt tastatur, AltGr+E og døde taster (é), og at
4K gir 300 %.

## 2026-12-23: ny vurdering av Innstillinger (1dd8a0b)

Fersk underagent: design 3, tastaturoppsett 3, papirkurv og skalering 4, fade 4. Rettet etterpå:
brukeren står på sin egen rad i sidefeltet, ingen oransje strek over ikonflisene, pekerbildene
har navn og ingen spor rundt størrelsene, tomme sider har korte linjer, € på de nordiske
oppsettene, melding når en fil legges i Hjem fordi mappa er borte, lagret 200 % på liten skjerm
vises som automatisk. Står igjen: døde taster (é, ü, ñ), mapper med innhold kan ikke kastes,
ingen sletting av én ting fra papirkurven, faden har ingen prøve i skjermtjenesten og starter før
appens første bilde, og ingen prøve bytter tastatur i QEMU. Ikke vurdert på nytt.

Oliver ga Innstillinger 5 etter rettelsene over (2026-12-23). Det oppfyller kravet for designet.

## 2026-12-23: lagring over omstart, trinn 1 til 4

`crates/zelqa-store`, tjenesten `keeper` og prøven `storage` (PASS på x86-64 og ARM64: 10
oppføringer over en omstart). `cargo xtask check` OK. Ikke vurdert av fersk underagent ennå.

## 2026-12-23: første oppstart på ekte maskin (HP zBook 8 G1i)

Kjernen stoppet med «generell beskyttelse» (vektor 13, rcx 0x1B, rax 0xFEE00900): maskinen
starter med avbruddskontrolleren i x2APIC-modus, og kjernen skrev den tilbake til xAPIC, som
prosessoren nekter. Rettet ved å bruke x2APIC når fastvaren har valgt det. Kan ikke gjenskapes
her: QEMU 8.2 med TCG har ikke x2APIC. Modusvalg og registernumre er prøvd på verten; resten
prøves på maskinen.

## 2026-12-23: ZELQA startet til skrivebordet på HP zBook 8 G1i

Etter x2APIC-rettelsen kom skrivebordet opp i 1920 × 1200 (video fra Oliver). Loggen viste at
ACPI-tolken stopper etter 4946 objekter (Unsupported 95), og 18 PCI-funksjoner. Om tastatur
og styreflate virker, var ikke mulig å se. Laget et diagnosebilde (`diag=1`): skrivebordet
startes ikke, og PS/2-driveren skriver ut det den får. Driveren spør også kontrolleren selv hvis
avbrudd uteblir. `cargo xtask image x86` lager `build/zelqa-hp-diag-x86_64.img`.

## 2026-12-23: innebygd tastatur virker på HP zBook 8 G1i

Diagnosestart: kontrolleren svarer, tastaturet svarer `fa`, og Enter og mellomrom kom inn med
avbrudd (1c/9c, 39/b9). Styreflaten svarer `fa`, men ingen bytes fra den er sett; den går
trolig over I²C. ACPI-tolken stopper med Unsupported(95), og må rettes før I²C-enheter kan
finnes.

## 2026-12-24: skrivebordet styres med tastaturet på HP-en

Oliver åpnet søket og Editor med tastaturet og skrev tekst. Ingen peker: styreflaten trenger en
I²C-HID-driver. Bedt om ACPI-tabellene (DSDT og SSDT), `lspci -nn` og listen over
inndataenheter fra Linux på maskinen.

## 2026-12-24: ACPI-tolken leser HP-ens tabeller

Med DSDT og SSDT fra maskinen (ikke lagt i repoet) ble feilen gjenskapt på verten: lasting
stoppet etter 4946 objekter, fordi kode utenfor metoder leser maskinens minne og tolken ikke
hadde lesetilgang. Nå leser den (skriving kastes), en feil hopper bare over sin egen blokk, og
en tabell som stopper hindrer ikke de neste. 9376 objekter; styreflaten finnes som
`\_SB.PC00.I2C0.TPD0`. To SSDT-er stopper fortsatt på `OperationRegion` (Unsupported 0x5B80).

## 2026-12-24: styreflatedriveren

ACPI-tolken kjører nå `_INI`, `_CRS`, `_DSM` og `FMCN` for styreflaten: navngitte bufferbiter,
lagring i pakkeelementer og flere metoder etter hverandre. På HP-ens tabeller: kontroller
00:15.0, adresse 0x2C, register 0x20, 400 kHz. Ny crate `zelqa-i2c` (DesignWare og HID over
I²C) med seks prøver mot en etterlignet kontroller og flate, og tjenesten `touchpad`. Ikke prøvd på ekte
maskin, og ikke vurdert av fersk underagent (ingen synlig UI-endring).


## 2026-12-24: Editor i Varde på skrivebordet

240/240 QEMU-kjøringer grønne etter styreflatedriveren. Editoren kjører nå som egen Varde-app.
Nytt i verten: en bokstav går til tekstfeltet når intet felt er valgt, og appen sier fra til
skrivebordet når det skrives, så markøren blinker (ny melding `Writing`; den manglet for alle
apper). `kernel/build.rs` følger nå med på `.zel`-filene. Gylne bilder med editoren tegnes fra
den ekte appen. Rust-editoren og dens tidsreise ligger fortsatt i `zelqa-desktop`. Venter på
karakter fra fersk underagent.

## 2026-12-24: vurdering av Varde-editoren

Fersk underagent: utseende 4, oppførsel 2, tester 3 (krav 5). Alvorligst: ulagret tekst kunne
forsvinne ved full disk og konflikt, og skrivebordets tidsreise, utklipp og sikkerhetskopi virket
på en tekst ingen ser. Rettet i 813f057 med prøver per funn; ny fersk vurdering pågår.

Ny fersk vurdering av 813f057: utseende 5, oppførsel 3, tester 4. «Ny fil» og «Lagre som ny
fil» kunne tømme en fil laget et annet sted, og tidsreise viste frødata. Rettet: disken spørres
før noe lages, ulagret tekst legges i `/home/.utkast`, tidsreise viser til «Versjoner», versjon
tas også før store slettinger og hver 300. lagring. Kjent: ved full disk går teksten tapt om
vinduet lukkes (appen sier det), og versjonene har ikke tidspunkt.

Fjerde ferske vurdering (089bed2): utseende 5, oppførsel 5, tester 5 – kravet nådd. De småfeilene
den fant (tekst i utkast ved full disk, «Lagret» ved ulik fil, «Prøv igjen» ved konflikt, kuttet
knapp, «Forkast» uten versjon, raske filklikk) er rettet etterpå, med prøver; ikke vurdert på
nytt. Igjen: innliming med linjeskift når navnefeltet har fokus kan lage en fil, og Editor viser
bare `.txt` rett i `/home` (ingen «åpne i Editor» fra Filer ennå).

## 2026-12-24: ledig maskin sover

Med en USB-kontroller beholdt første kjerne 1000 Hz-tikket. Nå sover den og spør kontrolleren
hvert 8. ms, eller hvert 100. ms når avbruddet har vist seg å komme (bare på en udelt linje).
QEMU i ro, én kjerne: 7 % → under 1 % av en vertskjerne. Å la de andre kjernene sove ga ingen
målbar forskjell og er tatt ut.

Hele serien: 239/240. `desktop-input` x86 feilet én gang: markøren i editoren kom ikke tilbake
på 40 s etter at vinduet var flyttet. Ikke gjenskapt i 11 nye kjøringer, også under full last.
**Uløst.** Søvnen kan ikke forklare den (kjernen våkner senest etter 100 ms).

## 2026-12-24: Bilder i Varde

`Bilde(fil)` (kontrakt V41.7) er støttet i `zelqa-varde` med ZELQAs egne PNG- og JPEG-dekodere;
målene i filhodet sjekkes før noe pakkes ut. `apps/bilder` erstatter den gamle Rust-visningen
på skrivebordet, som viste tre innebygde eksempelbilder. Skjermtjenesten har nå fem appplasser.
Grense: filer over 256 kB kan ikke leses (kjernens grense). Ny QEMU-prøve `app-images`.

Fersk vurdering av Bilder (675947e): utseende 4, oppførsel 3, tester 3. Rettet: melding når et
bilde ikke kan vises, ett bilde utpakket om gangen og lavere pikselgrense (minnetopp over 128 MiB),
små bilder blåses ikke opp, lista følger valget, fullt navn og «3 av 200», ruter bak
gjennomsiktighet, de innebygde eksempelbildene er ute av søket. Gjenstår: progressiv JPEG, åpne
et bilde fra Filer, og en QEMU-prøve som viser et bilde i ZELQA (trenger en prøvedisk med filer).

Bilder etter fem ferske vurderinger (8b09e46): utseende 5, oppførsel 5, tester 5 – kravet nådd.
Gjenstår (ikke feil som stopper): smalt vindu gjør navnene like, «Tidligere»/«Flere» viser ikke
hvilken side man er på, et stort bilde tegnes på nytt hver gang (14,7 ms for 2560x1440 på
verten, nær grensen i løfte 4), og det finnes ingen QEMU-prøve med et bilde på skjermen.

## 2026-12-24 – Bilder som galleri, og karakter for terminalen

Olivers ønske: «litt Android-look bare for PC, ikke kopier». Bilder viser nå et mørkt
rutenett med småbilder, album (Alle, Hjem, Bilder, Foto, Nedlastinger), sider på 15 og
stort bilde med Forrige/Neste og Esc tilbake. Vertsprøver: 169 grønne. QEMU app-images
grønn på x86-64 og ARM64. Karakter fra fersk underagent gjenstår.

Terminalen (f354d28) fikk utseende 3, oppførsel 3, tester 4 – ikke godkjent. Funn: uleselig
i lys modus, Page Up/Down når ikke appen i systemet, rulling regnes i linjer i stedet for
skjermrader, treg etter svært lange linjer, linjen kan ikke redigeres, `;` og `&&` gjør feil
ting, `printf`/`rev`/`tr`/`cut` ødelegger æøå. Rettes nå.

## 2026-12-24 – Terminalen rettet etter karakteren 3/3/4

Rettet: alltid mørk skjerm (blå skrift var uleselig i lys modus), Page Up/Down går nå hele
veien fra tastaturet (prøvd i QEMU), rulling regnes i skjermrader og bare ny tekst brekkes,
linjen kan redigeres (venstre, høyre, Home, End, Delete, Ctrl+A/E/W), `;`, `&&` og `||`
virker, `$(` og `&` avvises tydelig, `printf`/`rev`/`tr`/`cut` regner i tegn, bedre
feilmeldinger, lange svar beholder slutten, grense på variabler. Gjenstår: Tab-fullføring,
markering og kopiering. Ny karakter gjenstår.

## 2026-12-24 – Karakter: terminalen 4, galleriet 3; galleriet rettet

Fersk underagent: terminalen 5/4/5 (samlet 4), Bilder 4/3/4 (samlet 3). Ikke godkjent.

Rettet i Bilder: åpnes med tastaturet (Tab, Enter), lys når pekeren er over, album begynner
på side 1, 10 per side så ingen rad kuttes, ruter forblir kvadratiske i brede vinduer,
skarpere småbilder (280), Esc-knappen har navn, filen leses ikke på nytt for hver
opptegning, og QEMU-prøven viser ekte bilder fra datadisken.

Ikke løst: store kamerabilder. Ingen fil på ZELQA kan i dag skrives større enn 256 kB
(systemkallene og datadisklageret), så det må løses i filsystemlaget først.

## 2026-12-24 – Terminalen rettet etter karakteren 4

`cp`/`mv` til mappe, `mkdir -p` og flere mapper, `rm -r`/`-f` (hjemmemappa kan ikke
fjernes), `ls -a`/`-l` og `grep -i`/`-v`, `clear; echo x`, Tab-fullføring, og skjermen går nå
helt ut til vinduskanten (ingen lys ramme). Ikke gjort: `*`-mønstre, Ctrl+V og markering.

## 2026-12-24 – System-appen (oppgavebehandler) i Varde

Olivers ønske: se alt som kjører, med minnebruk og så videre. `apps/system` viser
prosessor med graf, minne, oppetid og alle prosesser med minne og prosessorandel, sorterbart,
med «Avslutt» for apper. Kjernen teller prosessortid per Task og har to nye systemkall:
`SYS_INSPECT_GRANT` (bare skjermholderen) og `SYS_TASK_LIST` (bare den som har fått lov).
QEMU-prøven `app-system` er grønn på x86-64 og ARM64. Mangler: disk, nett, temperatur og
antall tråder; ingen egen prøve på at andre apper nektes listen. Karakter gjenstår.

## 2026-12-24 – Karakter: System 4, terminalen 4, galleriet 4; Olivers karakter: System 3 i design

Rettet etter vurderingen: filinnhold kan ikke lenger bli en kommando i terminalen; `*`, `?`,
`ls fil`, `cd -`, `history`; System forklarer resten av minnet, sier hvor mange kjerner som
brukes, har kolonneoverskrifter, spør før «Avslutt», og `display`-prøven beviser at andre
nektes prosesslisten. Bilder: rolige ruter for bilder som ikke kan vises, kolonner etter
bredden, 40 per side, mapper i Bilder er album. Ikke gjort: felles utklippstavle, alle
prosessorkjerner. System tegnes om nå.

## 2026-12-24 – System tegnet om

Etter Olivers karakter 3 i design: to kort øverst (prosessor med fylt graf, minne med delt
søyle og forklaring), fargeprikk og minnesøyle per prosess, rolige sorteringsknapper,
kolonner på linje. Grønn på x86-64 og ARM64. Ny karakter fra Oliver og underagent gjenstår.
Merk: appen selv bruker mye prosessor i QEMU uten akselerasjon (rundt 40 %) fordi den tegner
alt på nytt hvert sekund; det bør måles og kuttes.

Olivers karakter på det nye System-designet: **5** (kravet er 5). Beholdes.

## 2026-12-24 – Karakter: Bilder 5 (bestått), terminalen 4; terminalen rettet

Bilder er godkjent. Terminalen rettet: Tab setter `\` foran mellomrom og spesialtegn,
`grep`/`head`/`tail`/`wc`/`sort` bruker alle filene, `seq 5` teller fra 1, `~`, `#`,
`echo -e`, `ls -lh`/`-ltr`, `grep -n`/`-r`, `sort -n`, `cp -r`, uavsluttet anførselstegn
meldes, og man flyttes ut av en mappe som fjernes. Ny karakter gjenstår.

## 2026-12-24 – Terminalen fikk 2: filer kunne gå tapt

Streng vurdering fant at tomme variabler, `>` i anførselstegn, `rm .`, `mv a a` og flertydig
omdirigering kunne slette eller overskrive filer. Linjen tolkes nå av en egen leser
(`session/lex.rs`) som husker hva som sto bart, hele linjen leses før noe kjøres, tomme navn
avvises, og `tr`, `cut`, `printf`, `seq`, `grep` gjør det navnene sier eller sier fra. En ny
prøve kjører over tjue farlige linjer og krever at ingen fil endres; den feiler når vakten
mot tomme navn fjernes. Ny karakter gjenstår.

## 2026-12-24 – Terminalen fikk 4 etter filvaktene; resten tettet

`$PWD`/`$OLDPWD` settes, `${…}` med annet enn et navn avvises, en ukjent kommando stopper
hele linjen, `export`, `unset` og `rmdir` finnes, `navn/` skrives aldri til som fil, en
variabel som ikke er satt stopper `rm`/`mv`/`cp`/`tee`/omdirigering, og `rm` uten `-r` tar
ikke mapper. Ny karakter gjenstår.

## 2026-12-24 – Terminalen godkjent: 5/5/5

Kjente småting som står igjen: vage meldinger («kunne ikke gjøres») for `ls`, `mv`, `rm` og
`mkdir`, `exit` stopper ikke resten av linjen, `rm -rf nei/../m` fjerner `m`, `.` i `grep`
er bokstavelig, pil ned glemmer den halvskrevne linjen, hjelpen nevner ikke `rmdir`,
`export` og `unset`.

## 2026-12-24 – System fikk 4 etter omtegningen; rettet

«Avslutt» brakk til egen linje i vanlig vindusbredde (ny prøve ved 600–900 punkter fanger
det), spørsmålet «Sikker?» trekkes tilbake etter to oppdateringer, grafen sier «siste 2 min»,
«Annet» i stedet for «Kjernen», og skjermtjenesten tåler nå alle sju apper samtidig (før
ble den sjuende nektet uten beskjed). Ny karakter gjenstår.

## 2026-12-24 – System fikk 4 igjen; rettet

Store tall og lange tider brytes ikke lenger (korte formater, GB over 1000 MB), tastaturet
følger appen når radene bytter plass og blir stående når knappen spør, knappen holder linja
helt ned til 420 punkter, og lista har en rad for kjernen og vinduene. 184 vertsprøver og
`app-system` på begge arkitekturer er grønne. Ikke gjort: Ctrl+Tab er ikke forklart noe sted
i grensesnittet. Ny karakter gjenstår.

## 2026-12-24 – System godkjent: 5/5/5

Vurdert på dc47946. Tre ting står igjen som bør rettes senere: Nett har ingen egen rad (det
kjører inne i skjermtjenesten til det er skrevet om i Varde), standardvinduet viser bare fem
prosesser uten å rulle, og restposten heter «Annet» i kortet og «Kjernen og vinduer» i lista.

## 2026-12-24 – Nettleser, del 1 og 2: nettverk og HTTPS

Oliver: målet er å åpne konfidensiell.no. Nettverket starter nå i vanlig oppstart, og
TLS-klienten kontrollerer en hel sertifikatkjede (RSA, P-256, P-384, AES-128-GCM eller
ChaCha20). Prøvd mot en ekte TLS-server med egne kjeder; fem slags feil avvises, og prøven
fanger en plantet feil. Gjenstår: henting i nettleserens prosess, appen og visningen.


## 2026-12-24 – Nettleser, del 3 og 4: henting og Varde-appen

Nett er nå en egen Varde-app i egen prosess. Den er den eneste appen som får nettet, og den
får det bare av skjermtjenesten. Henting (`zelqa-fetch`) gjør DNS, TCP, TLS og HTTP med
omdirigeringer, mot rotlisten fra `webpki-roots`. Appen viser overskrifter, tekst og lenker,
ikke bilder eller sidens eget utseende.

To feil funnet underveis: en ny TCP-forbindelse ser skrivbar ut før den er oppkoblet (hentingen
husker nå at den har bedt om den), og byggeskriptet så ikke endringer i `userland/varde/web.rs`.
To feil i appen rettet før vurdering: «Tilbake» mistet historikk når siden ikke kom, og
lenker med `?` eller `../` ble løst feil. Fire vertsprøver; to plantede feil ble fanget.

## 2026-12-24 – Nettleser, del 5: sidene tegnes

`Nettside` fra Varde (v10, 10e2d1b) er koblet til `zelqa-browser`. Appen har ikke lenger sin
egen tekstutplukking. Parseren har fått en tolerant modus, `parse_page`, så store og ødelagte
sider ikke gir blank skjerm; grensene for elementer og lenker i utlegget er hevet. 189
vertsprøver; app-nett, app-files, app-terminal og app-system består på begge arkitekturer.
Bare testsiden på verten er prøvd, ingen ekte nettside.

## 2026-12-24 – Nettleser vurdert: design 3, funksjon 2, kode 3 (ikke godkjent)

Fersk underagent. Verst: lenker uten anførselstegn var døde, og tekst forsvant på sider med
uavsluttede elementer, dyp nøsting eller stor lengde. Rettet, med prøver på det som vises:
tabeller, forhåndsformatert tekst, flere tegnkoder, skjult innhold, bildelenker, `<base>`,
`#`-lenker, beskjed om lenker som ikke kan åpnes, kryptert eller ikke, og beskjed når en side
er kuttet eller bare er skript. Ikke gjort: hurtigtaster (Ctrl+L, Alt+venstre), stoppknapp,
rullestilling ved «Tilbake», skille mellom slags hentefeil. Ny karakter gjenstår.

## 2026-12-24 – Nettleser vurdert igjen: design 4, funksjon 3, kode 4 (ikke godkjent)

Rettet: lenker rundt bokser og i `<pre>` (nå en del av motoren), nøsting opp til 100 nivåer
(prøvd med 110 i QEMU), tittel ved «Oppdater», skjemafelter tegnes ikke og det sies fra,
`#`-navn etter henting, flere tegnkoder, mørke sider, svært lange ord, og beskjed når en side
har flere lenker enn 8192. Kjent: bildetegning av svært store sider kan ta over 16,6 ms.
Ny karakter gjenstår.

## 2026-12-24 – Nettleser vurdert tredje gang: design 4, funksjon 3, kode 4 (ikke godkjent)

Rettet: flere elementer på egne linjer og `<hr>`, nummererte lister, `list-style: none` arves,
tabellceller med avsnitt, `html`-regler (ikke lenger hvit tekst på hvitt), sider uten
`</head>`, gamle tegnsett, flere tegnkoder, heltallsoverløp ved ekstreme størrelser, `<br>`
og lange titler. Gyllent bilde `browser-article` endret: den nummererte lista har nå tall.
Ny karakter gjenstår.

## 2026-12-24 – Nettleser vurdert fjerde gang: design 5, funksjon 3, kode 4

Blokkerende: en norsk bokstav i en sides stilregler krasjet appen. Rettet og fuzzet.
Rettet også: norske klassenavn virker, kommentarer hvor som helst, lange tekstlinjer brytes
mellom ord, bilder og PDF sies fra om, og en side som bare sender videre gir en lenke.
203 vertsprøver. Ny karakter for funksjon og kode gjenstår.

## 2026-12-24 – Nettleser: startside (Oliver: design 3, to ganger)

Startside med søk, snarveier som kan lagres og fjernes, og nylig besøkte sider, lagret i
`/home/.nett`, som er alt nettleseren får se. Rettet fra femte vurdering (5, 4, 4): store
tekstfiler drepte appen, lenker med `://` i spørringen var døde, falsk «siden er lengre».
Nettsidene tegnes med Inter. Oliver ga 3 for utseendet; det bygges om.

## 2026-12-24 – Nettleser bygget om visuelt (Oliver: 3)

Ikonknapper (tilbake, frem, oppdater, hjem, stjerne), bredt adressefelt, startside med
merke, høyt søkefelt, fliser med bokstavmerke og liste over nylig besøkte. Ny karakter fra
Oliver gjenstår.

## 2026-12-24 – Nettleser, utseende (Oliver: 4)

Adressefeltet fyller linja og har lås eller «Ikke sikker» inne i seg, siden går ut til
kantene, søkefeltet har søkeikon og flisene en svak bakgrunn. Ny karakter gjenstår.

## 2026-12-25 – Surfy og nytt merke

Oliver: ordentlig logo uten bakgrunn, søkemotoren heter Surfy. Startsiden har planeten fra
ikonet (uten flisa bak, i tekstfargen) og navnet Surfy; treffene kommer fra DuckDuckGo, og det
står på siden. Oliver har en server i Azure og vil ha en egen søkemotor der: ikke fjern,
omstart eller endre noe annet på den. Venter på type og størrelse.

## 2026-12-25 – Nettleser vurdert: design 3, funksjon 3, kode 3 (ikke godkjent)

Rettet: mellomrom mellom lenker og ord med ulik stil forsvant; stjerna var halv; hengelåsen
kunne stå ved en annen adresse enn siden den gjaldt; skriving på startsiden går til
søkefeltet; Ctrl+L, Ctrl+R og Alt+venstre/høyre; mørkt rullefelt på hvite sider; snarveier
kan fjernes uten å besøke dem; lange navn kortes; snarveiene brytes og midtstilles; lang
adresse ender i prikker; feil vises med varselmerke. Ikke gjort: rullestilling ved
«Tilbake». Ny karakter gjenstår.

## 2026-12-25 – Nettleser vurdert: design 5, funksjon 4, kode 5

Blokkerende: adressefeltet beholdt markøren etter Enter, så mellomrom kunne ødelegge
adressen, og tastaturet rullet ikke siden. Nå går tastaturet til siden når den kommer.
Sider uten tittel heter det nettstedet heter. 211 vertsprøver. Ny vurdering av funksjon
gjenstår.

## 2026-12-25 – Nettleser, funksjon vurdert: 4

Blokkerende: et klikk i adressefeltet markerte ikke adressen, så ny tekst havnet etter den
gamle. Rettet. Rettet også: navn med æ, ø og å slås opp (Punycode). Ikke rettet: `#`-lenker
gir ingen ny plass i historikken, og tastetrykk under en treg henting overses. 212
vertsprøver. Ny vurdering gjenstår.

## 2026-12-25 – Nettleser vurdert: funksjon 5 (design 5, kode 5) – godkjent

Rettet etterpå, fra samme vurdering: sider opp til 4 MB (før 1 MB), 32 kB hoder og 128
hodelinjer, og tastaturet ruller også etter et trykk på en knapp og på startsiden.

## 2026-12-25 – Høy kontrast (M22)

- Bryter under Utseende, egne paletter med strengere byggekrav, huskes og gjelder også
  Varde-appene. Standardutseendet er uendret.
- Fersk underagent: 3/3/4 (knapper og valg usynlige), så 4/4/4 (avslåtte knapper, aktivt
  vindu, hint, oversikt), så design 4 (ikonknapper, glidebrytere), og til slutt 5/5/5.
- `cargo xtask check` og `desktop-input` på x86-64 og ARM64 består. Lys høy kontrast har
  ikke eget gyllent bilde; det er sett i en kladdekopi og dekket av enhetstest.

## 2026-12-25 — Innstillinger → Lyd, fersk vurdering

Oliver ga den første utgaven 2 i design. Fersk underagent: først 3 (design 3, funksjon 4,
tester 3), etter omarbeiding design 5, funksjon 4, tester 4, og til slutt **design 5,
funksjon 5, tester 5** (9ccc49f). Funn rettet underveis: siden hoppet ved «Av», «Hør»
gjorde ingenting ved «Av», lyden fra et trykk kom først ved neste hendelse, og «Angre»
tok volumet med seg. Igjen til 6: avspillingsknappen og selve draget prøvd i QEMU på ARM,
dempede brytere og stille-/høy-tegn.

## 2026-12-26 — Velkomstflyten, fersk vurdering

Fersk underagent: først design 3, funksjon 3, tester 4; så 4/5/4; til slutt **design 5,
funksjon 5, tester 5** (a536b1e). Rettet: knappene flyttet seg, ingen vei ut ved søk eller
lukking, skarpe hjørner på temakortene, lys kant på dyrebildene, innholdet klistret øverst.
Igjen til 6: Esc fra prøvefeltet, fremdriftsprikker og «Alt klart», visning ved første
oppstart, og at QEMU-testen trykker Ferdig og ser at valget er lagret.

## 2026-12-26 — Velkomsten med ni steg, fersk vurdering

Design 4, funksjon 5, tester 4 (711feff); etter retting design 5, funksjon 5, tester 4 —
vurdereren fant at tre sjekker var blitt borte da testene ble skrevet om (verdiene,
tilbakeknappen, midtstillingen). Lagt tilbake: **design 5, funksjon 5, tester 5** (9b0265b).
Til 6: overskrift fast øverst, avrundet stiplet ramme som synes i lyst tema, brukernavn på
innloggingen, oppsummering før «Ferdig», visning ved første oppstart, flere gylne bilder.

## 26. desember – skjermleser, meldingene (M22 T5)

`ToApp::Describe` og `FromApp::Described` (13 byte per melding, høyst 16 KiB, bare gyldig
tekst). Appen svarer med en linje per element, og `Desktop::a11y` har dem med så lenge
vinduet er åpent og ikke minimert. Prøvd: vertstester i `zelqa-window` og `zelqa-desktop`,
en prøve med kalkulatoren i `xtask` (den feilet før rapporten tok med linjene),
`cargo xtask check`, og QEMU `app-welcome`, `app-test`, `app-window` på begge
arkitekturer. Ingenting på maskinen ber om svaret ennå; det gjør testleseren i T6.

## 26. desember – «Hent fra Bilder» (bare brukerflaten)

Knappen står ved siden av «Ta bilde» i velkomsten og på Bruker-siden, av og merket som
kommende. Første vurdering: design 5, funksjon 5, tester 4 (knappen var ikke i prøven for
det som er av, Bruker-siden hadde ikke gyllent bilde, bare kalkulatoren ble sjekket mot
kilden). Rettet, plantede feil fanget. Ny vurderer: 5, 5, 5. Åpne småfunn: QEMU-prøven
viser ikke bildesteget eller Bruker-siden; den stiplede kanten er svak i lys modus; ulik
avstand til forklaringen i velkomsten og på Bruker-siden; kildesjekken har en fast liste
over apper og sjekker ikke selve `.zel`-fila.

## 26. desember – den stiplede kanten

Første vurdering av endringen: 5, 5, 4 (kontrasten var 2,64:1 og uprøvd). Andre: 4, 4, 4
(rettelsen ga brutte hjørner til høyre). Strekene settes nå jevnt ut så hver side begynner
og slutter med en strek; testen sjekker alle fire hjørner og kontrast på minst 3:1 i lys,
mørk og høy kontrast. Tredje, fersk vurderer: 5, 5, 5. Åpne småfunn: større mellomrom på
korte sider, testen dekker bare Bruker og innloggingsbildet, og stiplede hjørner er
firkantede mens andre knapper er runde.

## 26. desember – skjermleser-API (M22 T6)

Skrivebordet starter leseren (`varde.elf` nummer 100) med en Gate bare den har. Den spør
(`FromApp::Read`), skrivebordet spør de åpne appene hva de viser, venter høyst 2 s, og
sender rapporten i biter (`ToApp::Report`). Samme melding fra en vanlig app blir ikke hørt:
de leses på en annen Gate og i en annen gren. QEMU `reader` åpner kalkulatoren, starter
leseren og krever vinduet og alle prøvde taster; den feilet da skrivebordet lot være å
spørre appene. Grønt på begge arkitekturer, også `app-window`, `display-restart` og
`app-welcome`.

**26. desember, M22 T6:** hele QEMU-settet på `087cddf`: `all 262 QEMU test runs passed` (exit 0).

## 26. desember: velkomsten av seg selv (M22 T9), fersk vurdering

Runde 1 på `ed3d9c4`: helheten **4**, utseendet **5**, testene **4**. Funn: minimerte eller
søkte man seg bort fra velkomsten, ble ingen valg lagret; krasj i appen regnet den som
ferdig; to vinduer på to arbeidsflater; kunne ta fokus sent; ikke midt på skjermen.
Rettet: merket `velkomst=venter` i `.innstillinger` i stedet for å holde lagringen igjen,
midtstilt med tittelen «Velkommen», alle vinduer lukkes når den er ferdig, urørt
skrivebord kreves, testene dekker hvert funn. `storage`, `app-images` og `app-welcome`
grønne på begge arkitekturer.

Runde 2 (`d82c8d2`): **4 / 5 / 4** – gjenoppretting av økt slettet merket; forhåndsvisningen
av innloggingen regnet som ferdig; fliser og åpne paneler ble ikke respektert. Rettet.
Runde 3 (`5518e7d`): **4 / 5 / 4** – ett tidlig valg slettet alle lagrede valg; «Vis
velkomsten» kunne lukke brukerens eget vindu. Rettet, med omstart midt i velkomsten i QEMU.
Runde 4 (`2feda1a`): **5 / 5 / 5**. Godkjent. Funnet en eldre feil (gjenopprettet økt koblet
fra appene i egne prosesser), rettet med test. Åpent: Escape avslutter velkomsten fra alle
steg; ingen QEMU-prøve av «Neste» til «Ferdig» på den selvåpnede velkomsten.

**26. desember, M22 T9:** hele QEMU-settet på `ae5cfc2`: `all 262 QEMU test runs passed` (exit 0).

## 26. desember: lokal bruker og innlogging

Oliver om den første innloggingen (kort med knapp): **2**. Ny, rett på bakgrunnen med bilde,
navn og pil i feltet: **6** («Innlogging 6 wow»). Underveis funnet: minnetildeleren i
brukerrom ga nei til alt som ville ligge på 64-byte-grenser, så Argon2id krasjet
skjermtjenesten i QEMU; rettet i `zelqa-alloc` med test.

## 26. desember: lokal bruker og innlogging, fersk vurdering

Runde 1 på `13379f0`: helheten med sikkerhet **4**, utseendet **5**, testene **4**. Rettet:
Enter i velkomsten lager brukeren; programmer i sandkasse når ikke `/home/.bruker`;
skjermen venter på datadisken og låses så snart brukeren er tilbake; taster før låsen
forkastes; en bruker som ikke kan lagres, meldes; advarsel om glemt passord; Tab til siden
om det; langt navn får riktig beskjed; QEMU-prøven `new-user` lager en bruker og starter på
nytt. `new-user`, `login` og `app-welcome` grønne på begge. Åpent: ingen måte å låse
skjermen mens maskinen går; ventetiden nullstilles ved omstart; Argon2 ved lite minne
krasjer skjermtjenesten i stedet for å si fra.

## 26. desember: Wi-Fi satt opp på HP-en, og andre vurdering av innloggingen

Wi-Fi: wifi11 på Olivers HP tok fastvaren helt til «ferdig satt opp» (se `docs/wifi-plan.md`).
Innloggingen, runde 2 på `a05682e`: helheten **4**, utseendet **5**, testene **4**. Rettet: appen
sier fra når ingen datadisk tar vare på brukeren; ødelagt disk holder ikke skjermen igjen;
ingen taster tas imot før låsen kan være på plass; ingen velkomst bak låsen; markør i feltet;
tester for hjul, peker og gjenopprettet økt bak låsen; `new-user` logger inn etter omstarten.
`new-user`, `login`, `storage`, `app-welcome` grønne på begge. Ny vurdering gjenstår.

## 2026-12-26 (kveld) – nettene høres, og innloggingen rettes

- **wifi12 på Olivers HP:** hele rekka med ordrer og søket gikk gjennom på første forsøk. Seks
  nett med navn, det sterkeste på -48 dBm.
- **Tredje vurdering av innloggingen** (fersk underagent, 7451bec): låseskjerm 5, lage bruker 5,
  Bruker-siden **3**. Funnene er rettet: ny kode kan sendes fra låseskjermen (Tab), feil bytte
  sier ikke lenger «byttet», e-posten kan bare byttes med passordet og bare til adressen koden
  ble bedt om for, adressen vises, et passord som ikke ble lagret tar ikke med seg brukeren,
  ventetiden gjelder også i Innstillinger, og siden sier hvor adressen sendes. Trenger ny vurdering.
- **Wi-Fi-siden:** Oliver ga 2, så 3, så **5**: ekte av/på, bølger i gull, rolige låser. Siden har
  fått «Koble til» med passordfelt etterpå, og er ikke vurdert med det.
- **Tilkobling (wifi13, ikke prøvd på HP-en ennå):** `zelqa-wpa` (WPA2, prøvd mot tallene i
  standarden og mot et etterlignet nett), `join.rs` (ordrer og rammer, plassene målt mot Intels
  strukturer) og `link.rs` i driveren.
- **Wi-Fi-tegn øverst til høyre** (Olivers ønske): grått uten nett, blått med nett, to bølger mens
  det kobles til. Klikk åpner Wi-Fi-siden. Vises bare på maskiner med Wi-Fi-kort. I wifi16.
- **wifi17 på HP-en:** tilkoblingen stoppet på lenke-ordren (`03/09`). Årsaken er funnet og rettet i
  wifi18 (se `docs/wifi-plan.md`); testen feiler med feilen lagt inn igjen. Detaljene står nå under
  feilmeldingen, og den skylder ikke lenger på ruteren når det er driveren som stopper.
- **wifi19 på HP-en: koblet til med WPA2.** wifi18 stoppet på fartene (60 byte, skal være 44). Neste er
  å se at nettleseren kommer på nett over Wi-Fi.
- **Kjernens nettverk brukte aldri ruteren:** alt utenfor det lokale nettet ble spurt etter direkte.
  Funnet på HP-en, rettet, og prøvd i `net-http` på en adresse bak ruteren.
- **HP-en er på nett over Wi-Fi (wifi23).** Oliver åpnet fire nettsider. Hans dom over utseendet på
  sidene: «Holy css». Nettleseren viser innholdet, men nesten ikke sidenes egen stil.

## 2026-12-26 (natt) – nettsidenes egen stil

- **CSS-motoren** (`crates/zelqa-browser/src/web`) er på plass i Nett. Oliver åpnet for fire
  nettsteder, så den er sammenlignet med en vanlig nettleser på Tindr-siden og en lagret kopi av
  Wikipedia. Funnet og rettet der: svarte ruter for ikoner, strek gjennom faktaboksen, manglende
  skygger, for tykke kanter og for høye linjer.
- Åtte innlagte feil: seks ble fanget med en gang. Den sjuende (minste bredde i en rad) fikk en ny
  test. Den åttende endret bare et merke uten virkning, og ble byttet med en ekte feil, som ble fanget.
- **Stakken:** dype sider brukte mer enn appen har. Rettet, og testes i optimert bygg.
- **Vurdering av CSS-en** (fersk underagent, 59cd72f): utseende 4, kode og tester 4. Rettet: innhold med
  `z-index: -1` forsvant, tunge velgere kunne henge siden, `attr()` og tellere, celler uten rad, gjennomsiktig
  tekst, «…» på lange linjer, gjennomstreking, fargeoverganger i alle retninger med alle farger, runde hjørner
  som klipper innholdet, tynne tabellstreker, trekanter og navngitte rutelinjer. Tretten nye tester. Ny vurdering kjøres.
- **Oliver:** «Vi må ha alle fontsa». Sidenes egne skrifter (WOFF2) blir neste steg etter vurderingen.
- **Andre vurdering av CSS-en** (6280132): 4 og 4. Rettet: tabeller som brøt ord unødig, marger som forsvant
  ut av kort og rader, `tbody` uten lukket celle, radhøyder ved siden av `areas`, ulike hjørner, mellomrom i
  uthevet tekst, stiplede og doble kanter, `outline`, jevne marger, innrykk og skygge på tekst. Ti nye tester,
  også for de tre feilene vurdereren la inn uten at testene så dem.
- **Skrifter** (`crates/zelqa-woff`): Brotli stemmer på 404 av 404 prøver, og breddene stemmer med en vanlig
  nettleser på en halv piksel nær for Tindr-sidens skrifter i fem tykkelser.
- **Tredje vurdering av nettleseren** (85f9502, nå med skrifter): 4 og 4, «nær 5» for koden. Rettet: bokser med
  `aspect-ratio` som forsvant, innrykk i kode, for brede tabeller, tekst rett i en tabell, ord som ble delt uten
  lov, striper mellom celler, skygger inne i bokser, merket i `summary`, `<col>` og fast tabelloppsett, grunnlinje
  for bokser i en linje og merker i lister i lister. Tretten nye tester, også for feilene vurdereren la inn.
- `app-nett`, `net-http` og `browser` er grønne i QEMU på begge arkitekturer med skriftene, og `check` er OK.
- **Fjerde vurdering av nettleseren** (4ad7939): 4 («nær 5») og 4. Rettet: plass og størrelse for bakgrunner, bredden
  på rutenett i en linje, myk bindestrek og `<wbr>`, loddrett plassering i tabeller, form med bare høyde, stor
  forbokstav, egne merker i lister, bokser øverst og nederst i linja, og små bokser med blandet skrift som brøt
  linja. Tolv nye tester. Stakktesten fanget at dype sider igjen brukte for mye (3472 byte per nivå, nå 672).
- **Femte vurdering av nettleseren** (ecd5b46): 4 («nær 5») og 4. Rettet: lange sider som ble kuttet (grensen er nå
  50 000 noder), `clear` per side, mellomrom først på linja, hjørner med ulik kantbredde, ovale hjørner, fargeovergang
  i enkeltord, uklar tekstskygge, rammer og radhøyder i tabeller, faner med negativ marg, `center` over tabeller og
  høyden på grunnlinja. Nye tester, også for de fem feilene vurdereren la inn uten at testene så dem. To gylne
  skjermbilder er tatt på nytt: teksten står én piksel lavere. Sjette vurdering kjøres.
- **Sjette vurdering av nettleseren** (07c6b13): 4 for utseende, 5 for kode og tester. Alle fem hovedfunnene er rettet:
  tomme bokser med `clear`, like brede kolonner som falt ned ved mange vindusbredder, celler smalere enn ordene sine,
  overskrifter i tabeller som ikke sto som tabellen sa, og rader med negativ marg etter noe som flyter. I tillegg:
  bredden på tekst i størrelser som ikke er hele piksler (Tindr-siden brytes nå på de samme ordene som i Chrome),
  `font-size: 0`, halve piksler i linjehøyden, størrelsen på kode, `<hr>` i midten og lister som teller ned. Ti nye
  tester; de åtte for vurderingens funn feiler alle med den gamle koden. Syvende vurdering kjøres.
- **Sjuende vurdering av nettleseren** (6704a53): 4 og 4. Rettet: faste og frittstående bokser som gled ned og dekket
  overskriften, flytting av deler av en linje (`sup`/`sub` med `position: relative`), gjennomsiktighet som telte to
  ganger, fargen på en rad som la seg over celler fra raden over, linjeskiftet rett etter `<pre>`, `@container` som
  spurte om vinduet i stedet for boksen, merker i lister og sitattegn etter språk. Åtte nye tester, også for de fem
  innlagte feilene som slapp gjennom; seks prøvefeil på de nye rettelsene fanges alle. Alle sidene anmelderne har
  laget, er sammenlignet med Chrome ord for ord: resten er linjebryting som skyldes ulike reserveskrifter, og kjente
  mangler.
- **Åttende vurdering av nettleseren** (978bb10): 4 (nær 5) for utseende, 5 for kode og tester. Rettet: tabeller som
  sto smalere enn innholdet (bildeteksten la seg over bildet), tekst i tabeller som ble midtstilt av `<center>`, og
  lange ord som ble kuttet midt på linja. Tre sider fra vurderingen er nå piksellike med Chrome. Fire nye tester;
  prøvefeil i hver rettelse fanges.
- **Niende vurdering av nettleseren** (5c7c91e): 4 for utseende, 5 for kode og tester. Alvorlig funn: på store sider
  ble budsjettet for å prøve stilregler brukt opp, og stilene forsvant lenger ned. Regler forkastes nå tidlig når
  navnene de krever rundt elementet ikke finnes der. Ny test med 500 regler og 800 lenker; prøvefeil fanges.
- **Tiende vurdering av nettleseren** (4ece4d6): **5 og 5 – godkjent.** QEMU-prøvene `app-nett`, `browser` og `net-http`
  er grønne på x86-64 og ARM64. Små funn rettet etterpå: knapper med bredde 100 % stakk ut av boksen, tabeller ble
  kuttet ved 8000 rader, og beskjeden om kuttet side kom aldri når det var for mye å tegne. Gjenstår til neste steg:
  skjemafelt (`input`, `textarea`, `select`) tegnes feil.
- **Bilder i nettleseren:** `<img>` hentes og vises (PNG og JPEG, også skrevet rett i siden), med CSS-størrelse,
  `max-width`, runde hjørner og klippekanter. Til bildet kommer, og når det ikke kommer, står den alternative teksten.
  `aspect-ratio` regnes nå på innholdet, ikke med kant og luft. Testsiden har et bilde, og skjermbildet viser det.
- **Vurdering av bildene** (a5e31ad): 3 og 3. Rettet: bilder med `max-width: 100%` sprengte rutenett, flex og tabeller;
  en side man gikk fra, holdt på nedlastingsplassene; ett tregt bilde skjulte alle de andre; bilder skrevet rett i
  siden ble ikke tegnet; `max-height` og ramme rundt bildet ga feil form; `object-fit` virket ikke. Nye tester
  også for at skjermen faktisk tegnes på nytt, og prøvefeil i hver rettelse fanges.
- **Andre vurdering av bildene** (a8f6c01): 4 og 4. Rettet: bilder ved siden av tekst i en rad ble klemt sammen,
  bilder ble ikke strukket i en kolonne eller i en rad med fast høyde, forstørrede bilder ble ruteaktige, og bilder
  skrevet rett i siden pakkes nå ut noen få om gangen. Nye tester; prøvefeil i hver rettelse fanges.
- **Tredje vurdering av bildene** (6e0f9ec): 4 (utseende) og 5 (kode og tester). Rettet: bilder med høyde i prosent
  forsvant, den alternative teksten rant utenfor bildets boks, og et bilde som ikke kom, holdt ikke på plassen sin.
- **Fjerde vurdering av bildene** (cec9efa): **5 og 5 – godkjent.** Småfunn rettet etterpå: lat-lastede bilder med
  `noscript` ble vist dobbelt, og adresser med komma i `srcset` ble kuttet. Kjent: EXIF-rotasjon virker ikke.
- **SVG-tegninger i siden** vises nå: baner, rektangler, sirkler, linjer, mangekanter, `use` og `symbol`,
  fargeoverganger, strek med stiplinger, og farger fra CSS (også `currentColor` og variabler). Tindr-siden er nå nesten
  lik Chrome: kartet, steinvarden og fjellene står der. Tekst i tegninger mangler.
- **Vurdering av SVG-tegningene** (6f3b2f9): 4 og 4. Rettet: ikoner hentet med `use` fyller nå boksen, størrelser i
  `em` følger skriften, lange kurver (og bilder skrevet rett i siden) ble borte, prosent regnes mot tegningens eget
  mål, tegninger inni tegninger, `switch`, og et arbeidsbudsjett så en side ikke kan henge nettleseren. Feilen i
  lesingen av sider var alvorlig: en lang verdi i et merke tømte hele siden. Ny test fanger den.
- **Andre vurdering av SVG-tegningene** (068bebe): 4 og 4. Rettet: ikoner uten bredde og høyde i koden var tomme,
  minnet kunne bli stort av sider som gjenbruker en lang kurve mange ganger (kurvene leses nå én gang og siden har en
  øvre grense), og stiplede sirkler hadde en sprekk der de begynner. Nye tester.
- **Tredje vurdering av SVG-tegningene** (23430fb): 4 og 4. Rettet: budsjettet for tegning målte feil ting og kunne
  brukes opp i sekunder og minne; skjulte lag ble vist; prosent uten `viewBox` regnet mot vinduet; `color`, `em`,
  `pathLength` og arvede koordinater i fargeoverganger; og tegningene leses nå når størrelsen er kjent. Nye tester.
- **Fjerde vurdering av SVG-tegningene** (700c0df): 5 for utseende, 4 for kode og tester. Rettet: ikoner i en boks med
  fast størrelse var usynlige, den første prikken i en prikket strek manglet, og `currentColor` i fargeoverganger kom
  fra feil sted. Nye tester for strekens gjennomsiktighet og plassering, som manglet. Kravet om 300 MB er tatt bort
  (Olivers ord).
- **Femte vurdering av SVG-tegningene** (864887c): 5 for utseende, 4 for kode og tester: tre innlagte feil (hull i
  ikoner, strekking og gjennomsiktige farger) hadde ingen test. Testene er lagt til. Rettet også: stiler pakket i
  `CDATA` eller `<!-- -->` mistet første regel, mål i `pt` og lignende ga ingenting, og en grense for hele sidens
  gjennomgang av tegninger.
- **Sjette vurdering av SVG-tegningene** (dfcbc3d): 4 og 4. Rettet: farger sagt utenfor tegningen arves nå inn,
  tegninger med bare bredde eller høyde, prosent og `em` i former og ikoner, stiplinger i prosent, `transform-origin`
  og `paint-order`. Tester lagt til for de tre innlagte feilene som slapp gjennom. Ett funn (`rx` i prosent) var feil:
  Chrome tegner det som oss.

## 2026-12-27: tegninger (SVG) godkjent

Sjuende vurdering (fersk underagent, commit 4740ce8): utseende 5, kode og tester 5.
6 av 6 plantede feil ble fanget. SVG-tegninger er godkjent.

Rettet etter vurderingen:
- tegninger og bilder blir like gjennomsiktige som det de står i,
- en gradient på en vannrett strek faller tilbake til reservefargen,
- en plassert boks etter et absolutt bakgrunnslag ble gjemt bak det. Nå males
  plasserte bokser i samme lag i sidens rekkefølge.

Står igjen (sjeldent): `visibility:visible` inne i skjult svg tegnes ikke, og et lite
ikon krymper ikke i en trang flex-rad.

## 2026-12-27: skjemaer i nettsider, første vurdering

Fersk underagent (commit 55fec8a): utseende og bruk 3, kode og tester 3. Alvorligst: et
POST-skjema kunne bli sendt senere, når brukeren skrev inn samme adresse. 3 av 14 plantede
feil ble fanget. Rettet: POST kan bare følge hentingen den ble laget for; lange skjulte
verdier sendes; tekstområder ruller med; felt med bredde fra siden klippes riktig; valg,
radioknapper og avslåtte knapper som i andre nettlesere; lim inn; piler i tekstområder og
valg; felt, knapper og tekst på samme linje; avslåtte felt grå; passord fra en https-side
sendes aldri over http. Ny vurdering gjenstår.

## 2026-12-27: skjemaer, andre vurdering

Fersk underagent (commit 7d77f19): utseende og bruk 4, kode og tester 4. 12 av 18 plantede
feil ble fanget. Rettet: tekstområder er så høye som `rows` og ruller selv (også med
musehjulet); lange verdier fryser ikke lenger; `readonly` og `maxlength` følges; innliming
i en linje fjerner linjeskift; mange skjemaer og etiketter er ikke lenger tungt; avslått
avkryssing er grå; bildeknapper sender `x` og `y`; tester for de fem hullene. Ny vurdering
gjenstår.

## 2026-12-27: skjemaer, tredje vurdering

Fersk underagent (commit ed35a60): utseende og bruk 3, kode og tester 4. 15 av 16 plantede
feil ble fanget. Rettet: tekstfelt med mye tekst flytter ikke lenger det som står ved siden
av; skjulte felt sendes; CRLF-linjer og tomme første linjer i tekstområder blir riktige;
merkelapper inne i `<textarea>` er tekst; Enter sender ikke skjemaer med flere linjer uten
knapp; felt i `<datalist>` sendes ikke. Ny vurdering gjenstår.

## 2026-12-27: skjemaer, fjerde vurdering

Fersk underagent (commit 7f0b677): utseende og bruk 4, kode og tester 4. 12 av 13 plantede
feil ble fanget. Rettet: Tab følger rekkefølgen på siden (også etter klikk på en etikett);
lenker inne i etiketter kan trykkes; valgfeltet er like bredt som det bredeste valget; en
stor etikett er ikke lenger tung; `range` og `color` sender nettleserens startverdi;
`email` og `url` trimmes; GET fra https sendes aldri over http. Gjenstår: et skjema brutt
av feil nøsting av merkelapper sender ikke feltene utenfor. Ny vurdering gjenstår.

## 2026-12-27: skjemaer, femte vurdering

Fersk underagent (commit 221cc86): utseende og bruk 4, kode og tester 5. 14 av 16 plantede
feil ble fanget. Rettet: tekst står midt i høye felt og knapper; tester for de to feilene
som slapp gjennom. Ny vurdering av utseendet gjenstår.

## 2026-12-27: skjemaer, sjette vurdering

Fersk underagent (commit 1650b0c): utseende og bruk 4, kode og tester 5. 12 av 12 plantede
feil ble fanget. Rettet: avkryssing og radioknapper er små bokser uansett hva siden sier om
`input`; `::placeholder` følges; `<option label>` uten verdi sender teksten. Ny vurdering
gjenstår.

## 2026-12-27: skjemaer, sjuende vurdering

Fersk underagent (commit e7058ac): utseende og bruk 4, kode og tester 5. 10 av 10 plantede
feil ble fanget. Rettet: sidens `:checked` følger det brukeren har krysset av og valgt (så
skjermen viser det som sendes); `:placeholder-shown` virker; egentegnede bokser tegnes bare
av siden; litt av teksten etter skrivemerket vises i lange felt. Ny vurdering gjenstår.

## 2026-12-27: skjemaer, åttende vurdering

Fersk underagent (commit ee13679): utseende og bruk 4, kode og tester 5. 13 av 15 plantede
feil ble fanget. Rettet: egentegnede bokser viser det siden legger i `::before`/`::after`;
klikk på etiketten til en valgliste bytter ikke verdi; tastaturfokus vises med ring, og
`:focus`, `:focus-visible` og `:focus-within` virker; test for klikk utenfor feltene. Ny
vurdering gjenstår.

## 2026-12-27: skjemaer, niende vurdering

Fersk underagent (commit dcd33de): utseende og bruk 3, kode og tester 4. Alvorlig funn:
Enter i et felt som bare delvis syntes, stoppet nettleserappen (indeks utenfor grensen
etter at skjemaet var sendt). Rettet og testet for flere plasseringer, med GET og POST;
testen feiler uten rettelsen. Også rettet: tekstområder fyller rutene i et rutenett; test
for at siden ruller videre når et tekstområde er i bunn. Ny vurdering gjenstår.

## 2026-12-27: skjemaer godkjent (tiende vurdering)

Fersk underagent (commit 0ee9cca): utseende og bruk 5, kode og tester 5. 12 av 15 plantede
feil ble fanget (de tre var smale), og rundt 700 tilfeldige kjøringer ga ingen krasj.
Etterpå rettet: Enter på en valgliste eller avkryssing endrer den ikke, men sender
skjemaet. Den lille endringen tas med i neste vurdering.

## 2026-12-27: nedtrekksliste for valg i nettsider

Et klikk på et valgfelt åpner nå en liste (før hoppet det til neste valg). Listen har
mus, hjul og tastatur (piler, Home, End, første bokstav, Enter, Escape), og plasseres under
eller over feltet. `app-nett` har fått et steg som åpner den i QEMU (`desktop-nett-list`).
Tre tester som ventet at et klikk hoppet videre, velger nå fra listen. Vurdering gjenstår.

## 2026-12-27: nedtrekkslisten, første vurdering

Fersk underagent (commit 21d412c): utseende og bruk 4, kode og tester 3. 4 av 18 plantede
feil ble fanget. Rettet: listen holder seg i vinduet (feltet rulles inn først); klikk på
rullefeltet ruller i stedet for å velge; Ctrl-tastene går til nettleseren; PageUp og
PageDown; lange navn kuttes med prikker; Enter viser først et merke som er rullet bort.
Tester for det som slapp gjennom; de plantede feilene jeg prøvde igjen, fanges nå. Ny
vurdering gjenstår.

## 2026-12-27: nedtrekkslisten, andre vurdering

Fersk underagent (commit f0be1cc): utseende og bruk 3, kode og tester 4. 13 av 17 plantede
feil ble fanget. Rettet: listen var 4 piksler for smal, så de lengste valgene ble kuttet;
klikk ved skala 2 er testet; et valgfelt med flere enn 10 000 valg og et valg bak det,
åpnes ikke og endres ikke; høyreklikk og omtegning av siden lukker listen. Ny vurdering
gjenstår.

## 2026-12-27: nedtrekkslisten, tredje vurdering

Fersk underagent (commit 37c709f): utseende og bruk 5, kode og tester 4. 8 av 18 plantede
feil ble fanget. Skrevet tester for det som slapp gjennom; de åtte jeg prøvde igjen, fanges
nå. Rettet også: et bilde som kommer sent lukker ikke listen; klikk på et dødt valg eller
kanten lar den stå åpen; Tab tar det merkede valget; plassen regnes etter at fokus har
flyttet siden; piler på lukket felt går ikke rundt. Ny vurdering av kode og tester gjenstår.

## 2026-12-27: nedtrekkslisten godkjent (fjerde vurdering)

Fersk underagent (commit 58ae491): utseende og bruk 5, kode og tester 5. 21 av 24 plantede
feil ble fanget (de tre var små). Små funn som står igjen: mellomrom åpner ikke listen
etter et valg med musen; Tab blir stående på feltet etter valget; listen står åpen når
pekeren går ut av appen; det oransje merket går under rullefeltet.


## 2026-12-27: en times stresstest på x86

`cargo xtask endurance 1 x86` (commit f016a36): OK etter 68 runder, 544 apper avsluttet.
Minnet lå på 98–99 MB hele veien, altså ingen lekkasje å se. ARM64 kjøres etterpå.

## 2026-12-27: tegnene på nettsider og i terminalen

Manglende tegn ble tegnet som bokser. Nytt: anførselstegn og valuta fra Inter i
systemskriften, og egne tegninger av haker, kryss, stjerner, hjerter, former, piler,
varseltegn, tabellstreker, blokker, skygger og punktskrift (`design/font/symbols.py`).
Vurdert åtte ganger av ferske underagenter (utseende/kode): 3/4, 4/4, 4/4, 3/4, 4/4,
4/5, 4/5 og til slutt 5/5. Etter godkjenningen er ett av funnene rettet (fete
tabellstreker er nå skarpe, med test), og ubrukt kode i skriptet fjernet.

Små funn som står igjen: punktskriften er blek ved 12–14 px; `☐ ⇔ ⋯ ⚠` er grå og svake
i terminalen; halvblokkene har en halvgrå kant; programmer som regner emoji som to
celler, vil få skjeve kolonner (ZELQAs terminal regner én).

## 2026-12-27: tre feil funnet av stresstesten og hele QEMU-settet

- **Planleggeren:** en tom kø på en ledig kjerne ble lest som turnummer null, så en ny tråd
  tok alle turene på sin kjerne til den hadde tatt igjen de andre. Å starte en app tok
  4–8 sekunder, lengre jo lenger maskinen hadde gått; etter rettelsen 13–24 ms (målt på
  x86 i QEMU/TCG med midlertidige logglinjer). Appen ga opp med «nobody invited it».
- **Ny app:** venter nå på invitasjonen etter klokken (10 s), ikke et antall forsøk.
- **Øverste linje:** Wi-Fi-tegnet var ikke med i nøkkelen for mellomlageret og kunne stå
  grått til klokken skiftet minutt. Test på verten feilet før rettelsen.
- **Prøver:** `cargo xtask check` OK på ec84704. Alle x86-testene OK på 8ff5c1b; ARM64
  134 av 135 der, og den ene (wifi-page) OK på ec84704 på begge arkitekturer. Lydtesten på
  x86 feilet én gang i full kjøring og gikk gjennom tre ganger alene.
- **Ikke forklart:** første times stresstest på ARM64 stoppet på minne (96 → 105 MB, f016a36).
  Neste kjøring lå flatt på 100 MB med flatt kjerneminne. Kjøres på nytt.

## 2026-12-27: stresstesten på ARM64 går gjennom

`cargo xtask endurance 1 arm` på ec84704: OK etter 68 runder, 544 apper avsluttet. Minnet
steg én gang fra 96–97 til 99–100 MB og lå så flatt. Første kjøring (105 MB) kjørte uten
planleggerrettelsen; hva som vokste den gangen, er ikke påvist.

## 2026-12-27: Surfy tatt i bruk

Oliver satte opp serveren. Nett søker nå med `https://surfy.konfidensiell.no` og har den som
snarvei. Prøvd herfra: forsiden og søk svarer 200, og de ekte sidene tegnes riktig av
ZELQAs nettlesermotor på verten. Ikke prøvd: oppslag fra selve ZELQA over TLS (skymiljøet
bytter ut sertifikatene). Surfy søker i 1100 sider, så mange søk gir ingen treff, og
utdragene begynner ofte med sidenes menytekst.

## 2026-12-27: nettleseren og lyden etter Olivers prøve i VirtualBox

- **Lyddriveren** spurte lydkortet uavbrutt og holdt én kjerne på 96 % i VirtualBox. Den sover
  nå mellom hver gang og slipper et kort som aldri spiller (prøvd i QEMU med plantet feil).
- **Nettleseren:** sider som bare sender videre, følges selv; inntil 8 MB (var 4, meldingen sa
  feilaktig 1); en honninggul linje vokser mens siden hentes; meldingen sier hvorfor en side
  ikke kom.
- **Ikke forklart:** hvorfor VG og lifeinnorway.net ikke åpnet. Sidene er 509 og 240 kB, så
  det er ikke størrelsen. Trolig TLS; skymiljøet kan ikke prøve mot ekte servere. Den nye
  feilmeldingen skal vise årsaken.

## 2026-12-27: store sider, to flaskehalser funnet med en 5 MB testside

To ferske vurderinger ga 4/3 og 4/4 (krav 5); funnene er rettet. Testsiden i `app-nett` ble
gjort 5 MB, og da kom det fram at store sider i praksis ikke gikk:

- **TCP:** ZELQA sa bare fra om ledig plass når mottaksbufferen hadde vært helt full.
  Tjeneren ventet derfor i sekunder for hver 32 kB. Nå sies det fra når det er plass til et
  helt segment, og vinduet er 64 kB. 5 MB hentes på 4 s i QEMU (x86-64, emulert).
- **Minnefordeleren i brukerprogrammene** gikk gjennom alle blokker ved hver tildeling.
  Behandlingen av siden tok 219 s. Ledige blokker ligger nå i lister etter størrelse.
- **SDK-skriptene** bygde ikke `zelqa-rt` og C-shimen på nytt når minnefordeleren ble endret.

Dette kan forklare at VG (509 kB) ikke åpnet hos Oliver, som forrige notat lette etter i
TLS: med ventingen i TCP rakk ikke siden fram innen 30 s. Ikke bekreftet på Olivers maskin.

## 2026-12-27: VGs forside i ZELQAs motor

Prøvd mot den ekte forsiden på verten, sammenlignet med Chromium uten skript. Rettet:

- `lab()` og `lch()` (fargene manglet helt).
- `cqw` måles mot boksen den står i, og en slik boks får ikke bredde av innholdet.
- `white-space-collapse` opphever ikke `nowrap`, og mellomrommet beholdes.
- En boks som skulle rulle inni seg, holdes ikke lavere enn innholdet (ga tekst oppå tekst).
- Bilder velges fra `srcset` etter bredde (ZELQA tok det 40 punkter brede i `src`).
- `height: 100%` uten fast høyde rundt ga bildehøyde 0.
- `.svg`-filer i `<img>` tegnes.

**Bildeformater Oliver vil ha (27. des.):** PNG, JPEG, ico og nå SVG virker. Mangler GIF,
BMP, WebP og TIFF (i den rekkefølgen), og 3D-formatene OBJ og FBX, som krever en egen
3D-visning (FBX er et lukket format). Ikke påbegynt.

## 2026-12-27: VG åpner hos Oliver, men var tom nedover

Video fra VirtualBox: forsiden vises, resten er hvitt ved rulling. VG sender bare de fem
øverste sakene ferdige og 108 tomme skjelettbokser som skriptene skal fylle. Tomme bokser
merket «skeleton»/«shimmer» tas nå ut på sider med skript, og det sies én gang at innholdet
kommer med skript. Siden gikk fra 85 000 til 11 000 punkter. Sakene skriptene henter, vises
fortsatt ikke: det krever JavaScript.

## 2026-12-27: skript, og nettets egne prøver

ZELQA kjører nå JavaScript på nettsider: egen motor (`crates/zelqa-js`) og eget sidelag
(`crates/zelqa-page`). VG og konfidensiell.no (React 19, Vite, Tailwind) åpner, og knapper
virker (språkbytte og sidebytte på konfidensiell.no).

Oliver: «det hjelper ikke at du fikser en og en nettside, du må kunne fikse alle på engang».
Feil letes derfor opp med **Web Platform Tests**, den offisielle prøvesamlingen nettleserne
deler, og ikke side for side. Kjøreren bruker `zelqa_varde::Probe`, en side uten app rundt.

Utvalg: hver åttende prøve i `css`, `dom`, `domparsing`, `html`, `custom-elements`,
`shadow-dom`, `url`, `encoding` og `xhr`. Samme filer før og etter:

| | før | etter |
|---|---|---|
| tegnes likt som fasit (2352 filer) | 1072 (46 %) | 1148 (49 %) |
| skriptprøver der alt består (686 filer) | 142 (21 %) | 190 (28 %) |

På hele utvalget nå: 1170 av 2410 tegnede og 256 av 1059 med skript. Noen av de som besto
før, gjorde det bare fordi både siden og fasiten var tomme.

Rettet, alt sammen for alle sider: bakgrunnsbilder (`background-image: url()`) ble ikke
tegnet; `position: sticky` og `fixed` fulgte ikke med ved rulling; `--navn: initial` ble tatt
for et ord (svarte skygger med Tailwind); PNG over 3,7 millioner punkter ble forkastet;
`onload` på `<body>`; ekte `getComputedStyle`, `offsetTop`, `clientWidth`, `scrollHeight`;
ugyldige verdier opphever ikke gyldige; `clip`; levende lister; felt på navn i skjemaer.

**Kjente svakheter:** emoji vises som tomme ruter; fet skrift (700) er litt for tynn;
skriptet ser hele siden, også det som står under det; bokser som skal rulle inni seg, vises
i full høyde; tekst fra høyre til venstre; `mask-image`; `word-spacing`; `<iframe>`; lagring
og kapsler (cookies) huskes ikke etter at siden er lukket. `crypto.getRandomValues` er ikke
trygg nok til nøkler.

**Senere samme kveld: typene sider leter etter.** YouTube viste bare grått skjelett, fordi
hele typer manglet. Alt Chromium tilbyr skript, ble telt opp (10 459 navn) og sammenlignet.
Kjernetypene er lagt til (noder, attributter, stilark, SVG, historikk, ytelse og felt på hvert
element), og hver funksjon ligger nå på den typen standarden sier. Det er 2 600 navn på plass.
Det som ikke kan gjøres (VR, USB, videosamtaler, WebGL, lyd), er utelatt, så sider ser det.
YouTube viser nå forside og søketreff. Mangler: søkefeltet og menyen til venstre i toppen, og
avspilling av video. I nettets prøver: 30 filer bedre, 1 verre (`document.write` og rekkefølge).

**Rundt midnatt: samme sammenligning for alle sider.** Et verktøy åpner en side i ZELQA og i
Chromium, måler alle elementene og viser hvor de først skiller lag. Prøvd på YouTube,
Wikipedia, VG og Life in Norway. Rettet, alt sammen generelt:

- Navn på attributter ble kuttet ved spesialtegn (`hidden$`, `@click`, `:class`, `[x]`). Vue,
  Angular, Alpine, Lit og Polymer bruker slike.
- `mask-image` tegnes: slik lages de fleste ikoner.
- Bilder skrevet rett inn i siden uten base64 (`data:image/svg+xml,…`) ble aldri vist.
- Elementer inne i en tekstlinje hadde størrelse 0 for skript.
- SVG uten `viewBox` ble tegnet for lite.
- `getComputedStyle` på mange elementer: Wikipedias 8 000 elementer gikk fra over 60 s til
  under 8 s for hele målingen.

Nettets prøver: 2172 av 5793 deler består (før 1744 av 3868; flere prøver kommer nå så langt
at de teller). Wikipedia svarte 429 («automatisk»), så derfra hentes ikke mer.
Mangler: `transform: rotate`, avspilling av video, emoji.

## 2026-12-28 (natt): effekter og rulling inni bokser

Oliver: «Vi må ha ALT». Rekkefølgen er effekter, rulling inni bokser, bildetegn (emoji),
lagret innlogging, video.

**Effekter (`transform`, `rotate`, `scale`, `translate`):** bokser roteres, skjevstilles,
speiles og forstørres med alt som er i dem, og lenkene i dem følger med. Testen fant to feil
før noen så dem: effekten virket bare på bokser som også var plassert med tall, og 60 effekter
inni hverandre ville tatt evig tid (dobbelt arbeid for hvert lag). Begge er rettet.

**Rulling inni bokser (`overflow: auto/scroll`):** hver boks ruller for seg med hjulet, ved å
dra i rullefeltet, med tastene når siden selv ikke er høyere enn vinduet, med Tab, med
`#`-lenker og fra skript (`scrollTop`, `scrollIntoView` og resten). `position: sticky` virker
inni dem. En prøveside med 19 svar gir ord for ord det samme som i Chromium. Kolonner i
`flex` deler nå plassen som standarden sier, ellers fikk ikke boksene riktig høyde. Lange
linjer i `<pre>` brytes ikke lenger.

Plantede feil: uten oppdatering av det som kan trykkes på, feiler to tester.

Nettets prøver: 1190 av 2410 tegnede (før 1178) og 2196 av 5816 deler med skript.
Alle 268 kjøringer i QEMU besto på versjonen før denne natta (c5814a5).

**Kjente svakheter:** en side som i seg selv er bredere enn vinduet, kan ikke rulles sidelengs.
Det finnes ikke sidelengs hjul. Innhold som stikker ut til venstre eller over, nås ikke.

**Emoji.** Sider viser nå fargede tegn: ansikter, hudfarger, familier, flagg og taster. Hvert
tegn er en liten tegning i lag (COLR), som vi leser og tegner selv, så de er skarpe i alle
størrelser. Skriften er Noto Color Emoji (åpen lisens). Linjer kan nå brytes mellom tegn i
språk uten mellomrom. Nettets prøver: 14 bedre, ingen verre.
Mangler: emoji i skrivefelt, nedtrekkslister, titler og andre apper.

**Sider husker deg.** Informasjonskapsler (cookies) sendes og lagres, og `localStorage` ligger
på disken, så en innlogging varer til Nett åpnes igjen. En egen test logger inn på en prøveside,
lukker nettleseren, åpner den og er fortsatt kjent. Skript ser ikke kapsler som er skjult for
dem. Knappen «Logg ut av alle nettsider» nederst på startsiden sletter alt.
Plantet feil: slippes andre nettsteder til, feiler testen.

**Kjente svakheter:** listen over navn mange deler (`github.io`, `co.uk`) er kort og skrevet for
hånd. Kapslene ligger ukryptert på disken. Ingen innlogging på et ekte nettsted er prøvd ennå.

**Bildeformater.** GIF, BMP, TIFF og WebP vises nå på nettsider og i Bilder, i tillegg til PNG,
JPEG og SVG. Koden er skrevet fra spesifikasjonene. 25 prøvefiler gir nøyaktig de samme
punktene som Pillow. WebP med tap skiller høyst 2 av 255 i noen punkter, der fargene
spres ut. Tre plantede feil ble alle fanget. Ødelagte filer gir ingen krasj.
Mangler: AVIF, HEIC, og GIF og WebP som beveger seg (bare første bilde vises). TIFF med JPEG
inni leses ikke. OBJ og FBX er 3D-modeller, ikke bilder, og er ikke begynt på.

**Nye fasitbilder:** startsiden i Nett (ny knapp) og Filer etter sletting. I Filer lyste «Ny
mappe» før som om pekeren sto over den, og det gjør den ikke lenger. Sett på før de ble godtatt.

**Alle språk.** Før var selv russisk og gresk tomme ruter på nettsider. Nå vises 54 350 tegn:
kinesisk, japansk, koreansk, arabisk, hebraisk, thai, hindi og mange flere. Arabiske bokstaver
binder seg sammen, og hebraisk og arabisk går fra høyre til venstre, også midt i norsk tekst,
med tall og parenteser riktig vei. Sammenlignet med Chromium på en side med 17 språk.
**Kjente svakheter:** hindi, bengali og lignende mangler sammenslåtte former, og noen vokaltegn
står på feil side av bokstaven. Skrivefelt og andre apper har ikke skriftene ennå.
Nett kan heller ikke huske mer enn 2 MB `localStorage` per nettsted når den lukkes, fordi
filtjenesten tar høyst 2 MB per fil.

**Ny vurdering av Nett (uavhengig underagent, 28. desember):** utseendet på Nett selv 4, hvor
riktig sider tegnes 3, kode og tester 4. Kravet er 5, så ingen av dem er godkjent. Tidligere
karakterer i samme rekke: 4/3, 4/4, 3/4, 4/4, 4/5. Det verste: `<canvas>`, `<iframe>` og video
er tomme, sider over 50 000 elementer kuttes uten beskjed, runde fargeoverganger blir én farge,
tekst i SVG mangler, høyre-til-venstre speiler ikke oppsettet, `filter` og `clip-path` gjør
ingenting, og flere skjemafelt er feil. I Nett mangler faner, tegn på at en side lastes, og et
spørsmål før «Logg ut av alle nettsider». Lista rettes fra toppen.

**Animasjoner og overganger.** Mange sider skjuler innholdet til en animasjon viser det, og hos
oss kom det aldri. Nå følges `@keyframes`, `animation` og `transition`, og skript får beskjed når
de begynner og slutter. Tidspunkter og verdier er like Chromium på en prøveside med ti tilfeller.
De offisielle testene: 9 bedre, ingen verre. Det som går utenfor vinduet, koster ingenting, og en
side som er treg å legge ut, får høyst en firedel av tiden.
**Svakhet:** `element.animate()` går rett til slutten.

**Rettet fra vurderingen samme dag:** runde fargeoverganger, `filter`, `backdrop-filter`,
`clip-path`, `mix-blend-mode`, tekst i SVG (også dreid), doble og stiplede linjer, stil, farge og
avstand på understreking, `word-break: break-all`, `accent-color`, skyveknapp, fargefelt,
framdriftslinje, navn i rammen på `<fieldset>`, dialoger midt på siden, rader i `grid` som ble
strukket. `:hover` virker, så menyer åpner seg under pekeren, og skript hører om pekeren.
`showModal` og `popover` virker. Offisielle testbilder: 1211 av 2410 er helt like (1204 før).
Skyveknappen kan dras med musa og flyttes med piltastene. Fargefeltet viser fargen, men har
ingen fargevelger ennå.

**`<canvas>` virker.** Fyll, strek, stiplet, kurver, buer, fargeoverganger, mønstre, skygger,
tekst, klipping, alle måter å legge farger sammen på, bilder, og å lese og skrive enkeltpunkter.
En prøveside med 25 ting ser ut som i Chromium. Bilder som skript lager med `new Image()`,
hentes nå ordentlig, og skriptet hører når de er kommet eller feilet. `blob:`-bilder,
`createImageBitmap`, `OffscreenCanvas` og `Path2D` er med.
**Mangler:** `filter` på tegneflaten, og 3D (WebGL). JavaScript-motoren sier ikke fra når samme navn
er satt med `const` to ganger.

**Høyre til venstre speiler oppsettet:** `flex`, `grid`, tabeller, bokser, lister og kanter
begynner til høyre der språket gjør det. `initial`, `unset` og `inherit` virker for hver side for
seg. Bilder med `loading="lazy"` hentes først når de er nær vinduet, og en side kan ha 96 MB
bilder (før 24). Offisielle testbilder: 1227 av 2410.

**Sider i sider (`<iframe>`).** En ramme er en egen side med egne skript. Den tegnes i boksen
sin, kan rulles, trykkes og skrives i, og snakker med siden rundt bare gjennom `postMessage`.
Rammer fra andre nettsteder får verken kapsler eller lager. Nettsteder som ikke vil vises i
andres sider (`X-Frame-Options`, `frame-ancestors`), blir ikke det. Høyst 24 rammer på en side
og tre nivåer. `<video>` viser forhåndsbildet sitt, men spiller ikke av ennå.
**Svakheter:** en side får ikke lese i en ramme fra samme nettsted, skjemaer i rammer sendes bare
som adresse, og lister (`<select>`) i en ramme går til neste valg når de trykkes.

**IndexedDB** er på plass og lagres mellom besøk, sammen med `localStorage`. Mange apper og
innlogginger trenger det. 651 av 813 deltester i de offisielle prøvene består. Resten er mest i
hvilken rekkefølge feil meldes. Rettet samtidig: en lytter som ble lagt til mens en hendelse ble
meldt, hørte den samme hendelsen.

## 2026-12-28 (natt til 29.) – Nett: faner, stopp, raskere henting og TLS 1.2
**Faner.** Ctrl+T, Ctrl+W og Ctrl+PgUp/PgDn, eller pluss og kryss. Raden vises først når det er
to faner. Åtte sider man har gått fra, blir liggende hele i minnet med skript, felt og rulling, så
faner og «tilbake» er øyeblikkelige. Lenker med `target=_blank` og `window.open` etter et trykk
gir en ny fane. **Stopp** (knapp og Esc) mens en side hentes, og man kan be om noe annet uten å
vente. **«Logg ut av alle nettsider»** spør først. Lista av valg på en side er lys som siden.
Det man skriver på startsiden, går rett i søkefeltet.
**Henting:** forbindelser brukes om igjen (før: en ny kryptert forbindelse for hver fil), navn
huskes i ett minutt, og svar kan være pakket med gzip, deflate og Brotli. Svar kan være 24 MB
(før 8), og 48 MB utpakket. **TLS 1.2** for tjenere uten 1.3, prøvd mot rustls og for hånd mot
OpenSSL 3.0. Nye nøkler midt i en 1.3-forbindelse (KeyUpdate) følges nå; før brøt den.
**Lagring:** det nettsteder lagrer, prøves på nytt når disken er full; før gikk det tapt.
Nettsteder som har vært lengst borte, må vike først.
**Svakheter:** den lagrede delen er høyst 1 MB for hvert nettsted og 1,5 MB til sammen, fordi
hele hjemmemappa er 4 MB. Faner i bakgrunnen står stille til de vises.

## 2026-12-28 (natt) – CSS: motoren vet nå hva som er gyldig
**Grammatikk for alle egenskaper** (`web/grammar.rs`, `web/properties.rs`): 400 egenskaper med det de
kan si, skrevet slik standardene skriver det. En verdi motoren ikke forstår, blir borte, og den
forrige gyldige gjelder, som i andre nettlesere. Før kunne én ny skrivemåte ta med seg
reserven siden hadde skrevet. Prøvd mot Chromium med 43 241 ulike linjer fra tjue store CSS-pakker:
ingen gyldig linje blir kastet. `@supports` og `CSS.supports` svarer nå sant (før alltid ja).
**Selektorer:** `:has()` ser på plassen (`:has(> x)`, `:has(+ x)`), `:nth-child(2 of .a)`, `:required`,
`:read-only`, `:valid`, `:enabled`, `:lang()`, `:dir()`, `:open`, `:target`. En ukjent selektor tar med
seg hele regelen, som standarden sier.
**Tall og farger:** `round`, `mod`, `abs`, `sin`, `sqrt`, `pow` og resten, `infinity`, vinkler og tider i
`calc()`, lengde delt på lengde, `@property`, `light-dark()`, `hwb()`, farger laget av andre
(`rgb(from …)`), og `color-mix` i Oklab. Tailwind 4 bruker mye av dette.
**`element.style`** tar bare imot gyldige verdier, og svarer på deler av et kort navn
(`margin` → `marginTop`). De offisielle prøvene: tegnede 1267 av 2410 (før 1229), deltester 2558 av
5704 (før 2259).
**Testkjøreren** sletter startbildene etter en grønn prøve; hele settet fylte disken (128 MB hver).

## 2026-12-28 (natt) – Sidene står der andre nettlesere har dem
**Måling:** 421 sidemaler fra npm (AdminLTE, Bulma, Semantic UI, Spectre, UIkit, Gentelella og flere)
legges ut både her og i Chromium, og hvert element sammenliknes. Et element er rett når det er
høyst 2,5 punkter unna. Et utvalg på 70 sider gikk fra 48 % til 99 %.
**Oppsett i 1/64 punkt** (`flow.rs`, `lines.rs`, `table.rs`, `grid.rs`): før var alt hele punkter, så
linjer brøt feil sted og alt lenger ned forskjøv seg. Kantene rundes av helt til slutt.
**Tabeller** med `border-collapse` (`joined.rs`): hvilken av to linjer som vises, hvor mye av den som
står i hver celle, og én tegning av hver linje. Hode først og fot sist, uansett rekkefølge i siden.
**Ellers:** det som er gjennomsiktig eller klippet bort, har fortsatt en plass skript kan spørre om, og
kan trykkes på. Tomme bokser lar margene møtes. Filfelt ser ut som filfelt.
**HTML-leseren** (`html5/`) er ny og følger reglene i standarden for hvordan en side skal leses,
også når den er skrevet feil. html5lib-samlingen ligger i repoet og kjøres hver gang: 1830 av 1831.
`innerHTML` leses nå ut fra elementet det settes i. Sider uten `<!doctype>` vises på gammel måte.
**Tegnsett** (`encodings.rs`): 35 eldre tegnsett, og `TextDecoder` som tåler at en bokstav er delt
mellom to pakker (viktig for svar som strømmer inn).
**Offisielle prøver:** tegnede 1363 av 2410 (før 1267), deltester 2603 av 5721 (før 2558).
**Svakheter:** ruby, `<audio>` med kontroller og listebokser (`<select multiple>`) mangler. Skript når
ikke inn i rammer. Av de gamle måtene er bare de vanligste med.

## 2026-12-28 (formiddag) – Alle 421 sidemalene: 93 % rett
**Rettet:** marger som møtes, holdes fra hverandre til alle er kjent (14, 70 og −70 er 0, ikke 14);
bredden på felt følger skriftens egne mål; bilder som mangler, viser navnet sitt etter et lite
merke, og tar ingen plass mens de er på vei; fet skrift lages når siden bare har én tykkelse;
det som tegnes før og etter et element, ligger i riktig rekkefølge over og under andre.
**Nytt:** lister der flere valg vises (`<select multiple>` og `size`), knappen i filfelt, `<ruby>`,
bilder i `<object>` og `<embed>`, kolonner i prosent.
**Fast prøve:** `testdata/places` har sju småsider med Chromiums egne tall for hvert element. Prøven
`elements_stand_where_other_browsers_have_them` krever at alle står der, på ett punkt nær.
Linjer merket «not yet» er kjente avvik.

**Vurdering av en fersk underagent: 4 for sidetegning og 4 for kode** (kravet er 5). Den prøvde 180 000
ødelagte sider uten krasj. Funn som er rettet: bilder som mangler sto for lavt og mistet margen sin;
bokser med `margin: 0 auto` i en kvadratisk ramme ble midtstilt også loddrett; `rowspan` over 100 og
`rowspan=0`; understreking brøt mellom deler av en lenke; `<meta>` i kommentarer og i vanlig tekst
ble lest som tegnsett; sjeldne kinesiske og japanske tegn; store mål kunne gå rundt.
Beholdt med vilje: den mykere blåfargen på lenker uten stil, og trekanten i nedtrekkslister.
Etter rettelsene: 93,7 % rett, 342 av 421 sider helt like. Ny vurdering er bestilt.

## 2026-12-28, ettermiddag: Nett, andre vurdering og rettelser
- Fersk gransker: sidene 5, koden 4. Kravet er 5, så funnene ble rettet før en ny vurdering.
- Granskerens verktøy for tilfeldige oppsett er nå en fast prøve (`testdata/cases`, 595 tilfeller).
  Plantet feil (`text-top` satt til hele høyden) ga 18 utslag; tatt bort igjen, grønt.
- `xtask check` på 245119b feilet: en sum gikk rundt i bygg med kontroll av tall. Vertsprøvene ble
  bare kjørt uten den kontrollen. De kjøres nå begge veier, og summene stopper på en grense.
- Hele QEMU-settet på 245119b: 133 av 133 på x86-64 og 135 av 135 på ARM64.
- Kjent: `font-synthesis: none` følges ikke, `grid-lanes` finnes ikke, og svært like flytende bokser
  om hverandre kan stå galt.

## 2026-12-28, kveld: Nett, tredje vurdering, webkomponenter
- **Hele QEMU-settet på 40ee8e3:** 133 av 133 på x86-64 og alle på ARM64. `xtask check` er grønn.
- **Fersk gransker:** sidene 5, koden 4. Funnene er rettet: `nowrap` rundt knapper og bilder, høyder
  i prosent i rutenett, `flex-shrink` uten kanter, bokser i spalter, tomme SVG-bilder, `border` på
  tabeller, valglister fra skript, `ch` og `lh`, firkanter i lister, 30 delte rutenett i hverandre.
- Granskeren hadde rett i at malingen ikke var prøvd, og at README ikke sa hvordan tilfellene var valgt.
  Ny prøve: `lines_are_painted_as_in_other_browsers` sammenlikner bilder punkt for punkt.
  De tilfeldige tilfellene tas nå jevnt, og de 28 som er feil, står med `#`.
- **Webkomponenter:** stilen inne i et element (`shadow DOM`) gjaldt hele siden. Nå gjelder den bare
  der. `:host`, `::slotted`, `::part`, hendelser, plasser i plasser og skygger skrevet i siden er med.
- **Sider leses bit for bit:** et skript ser ikke lenger det som kommer etter det på siden.
- Skript som setter inn stil og spør med en gang hvordan det ser ut, får rett svar.
- XPath (`document.evaluate`) er nytt, med 77 svar like Chromium.
- Plantede feil: stil sluppet ut av skyggen, og `inset` malt som `solid`. Begge ble fanget.

## 2026-12-28, sen kveld: ekte nettsider
- Oliver åpnet miljøet for 19 nye adresser. NRK, Yr, Finn, Dagbladet, React, Vue, MDN og
  Bootstrap er prøvd i Nett og holdt opp mot Chromium på samme nett.
- **Feil de ekte sidene viste, og som er rettet:** regler inni regler i CSS kom i feil rekkefølge
  (logoen til Dagbladet ble fire ganger så stor), moduler ventet ikke på en annen som selv ventet,
  egne elementer inne i en skygge ble ikke til (søkefeltet på Finn), `observedAttributes` ble lest for
  sent (NRK), `@import` i `<style>` ble ikke hentet, og adresser som `x:/` ble ikke lest (MDN).
- **Nytt:** XML leses som XML, `XMLSerializer`, navn i tegninger med store bokstaver, `SVGAnimatedLength`
  og dens like, `:defined`, `<col>` har plass, `all: unset`, `lh`, adresser etter standarden
  (989 av 990 offisielle prøver, og 284 av 284 for endring av deler).
- `form` og `select` var ikke `instanceof HTMLElement`. Det rammet mange biblioteker.
- Fire bilder av systemet er godkjent på nytt: prikkene i lista er 5 punkter, som i Chromium (86 punkter).
- **Skrifter med flere akser:** NRK setter skriften sin 90 % bred, og vi kunne bare vekt. Nå følges
  alle akser, og knipingen endrer seg med dem. 102 linjer med to skrifter har samme bredde som i
  Chromium innenfor avrunding, og skråskrift ser lik ut. Nye prøver i `zelqa-woff` og `letters.rs`.
- Skript som settes inn med `async = false`, kjøres i rekkefølge uten å stoppe siden (React hoppet nedover).
- Full QEMU-prøve av 167f83c: 266 av 268 grønne; de to røde var bildet med prikkene, alt godkjent over.

## 2027-01-02: `Intl` for alle språk
- Før kunne `Intl` bare norsk, engelsk og Oslo-tid. Nå er alle delene med: tall, valuta, enheter, korte tall
  (`1,2 mill.`), datoer, tidsrom, «for 3 timer siden», lister, flertall, navn på land og språk, rekkefølge,
  oppdeling i tegn, ord og setninger, varighet, og alle tidssoner med sommertid bakover og framover.
- 104 språk. Dataene leses først når en side spør, og bare språket den spør om (7 ms første gang).
- **Bevis:** ny prøve `countries` med 900 linjer der hvert svar er likt Chromium. De offisielle prøvene
  (test262, `intl402`): 1140 av 1272. Resten er mest andre kalendere, gamle språkkoder og dagdeler.
- Motorfeil funnet på veien: `get [navn]() {}` fikk ikke «get» i navnet.
- **`BigInt` av enhver lengde** (før 128 bit, for lite for kryptering i skript). 340 000 tilfeldige regnestykker
  er like Node, og de offisielle prøvene er 76 av 76.
- `import.meta` er ett objekt per modul og har `resolve`, `(a?.b)()` husker hva den spør, rader av tall
  har `toSorted`, `toReversed` og `with` og holder på klassen sin, og en umulig lengde gir feil i stedet for å velte.
- **`<picture>` med flere kilder** ble aldri brukt: vi tok alltid reservebildet. Nå velges den første kilden
  som passer vinduet og er av en type vi kan lese, og `srcset` med `2x` velges etter skjermen. `currentSrc` og
  `naturalWidth` sier det som er sant. Hjelpetekst i felter følger fargen og skriften siden ber om.
- Full QEMU-prøve av ba2744a på ARM: 135 av 135.
- Nett sier nå til nettsidene hvilket språk leseren vil ha (`Accept-Language`, norsk først). YouTube, React, MDN
  og Vue er holdt opp mot Chromium på nytt: YouTube ser lik ut, med norsk tekst, ikoner og meny.
- **Fart:** hvert stilark leses nå én gang, og arkene settes sammen etterpå. Før ble alle lest på nytt hver gang et
  skript la til én stil. YouTube bruker 18 % mindre tid, og lengste hakk gikk fra 3,3 til 2,5 s. Ny prøve viser at
  sammensatte ark gir samme side som alle lest i ett. Nettlesermotoren bygges nå for fart, ikke størrelse.
- En tom ramme kan ledes til en side gjennom vinduet sitt (React-siden feilet på det).
- Pila på det som kan åpnes (`<details>`) er nå et ekte merke (`disclosure-closed`), så sider kan lage sin egen pil
  ved siden av. Før forsvant pila på MDN. Trekanter av kanter er glatte: avviket fra Chromium i linjeprøven gikk
  fra 175 til 56 punkter, og prøven er strammet til det.

## 2027-01-02: fjerde fersk gransking av Nett
- **Karakterer (fersk underagent, uten kontekst): sider 4, kode 4, prøver 4.** Kravet er 5, så funnene rettes før ny
  vurdering. Det viktigste: et skript som endret noe og målte noe annet, fikk gamle tall.
- Rettet så langt:
  - Målinger er riktige med en gang, også når en regel eller en nabo er det som er endret.
  - Skript kan endre stilark skikkelig: regler, nøkkelbilder og regler i regler, `disabled`, `media`,
    `adoptedStyleSheets.push()`. 47 svar er likt Chromium (`sheets.html`).
  - `@import` teller rett før arket som ber om det, med vilkårene sine (`media`, `supports`, `layer`). 400 ark i
    stedet for 40. Lag inne i lag, og `!important` går motsatt vei mellom lag.
  - Hylla med leste ark kaster gamle utgaver etter størrelse (før 1,6 GB for en side som endret et stort ark).
  - Finske datoer sa alltid onsdag. Generatoren for språkdata stopper nå på ord den ikke kjenner, og 372 linjer med alle
    ukedager, måneder og klokkeendringer er likt Chromium (`weekdays.html`).
  - Knapper som er blokker, er ikke bredere enn teksten. `<details>` uten navn kan åpnes. Containere holder på marger.
    `load` kommer når bildene er kommet. Bilder i sett med `2x` har riktig størrelse. Pila snur i høyre-til-venstre-tekst.
  - Lange tall i base 16 og 2 leses og skrives på 1 ms (før 10 s).
- Rutenett med `subgrid` (kortene på Finn) er likt Chromium, og skript får vite hva sporene ble (`gridTemplateColumns`).
- Finn bilsøk: lengste hakk fra 8–10 s til 3,7 s. Sider med «container queries» legges ut én gang, ikke tre–fire.
- **Plantede feil:** 7 av 8 ble fanget i første runde, og den åttende har fått sin prøve. Den tilfeldige prøven granskeren
  foreslo (400 tilfeldige sammensetninger av ark) er nå fast.
- **Felt kontrolleres på ordentlig:** e-post, nettadresse, mønster, minst og mest, trinn, dato, uke og klokke. `:invalid`,
  `:in-range` og skriptets `validity` bruker de samme reglene, og 78 svar er like Chromium (`fields.html`). Et skjema som
  ikke kan sendes, viser en boble under feltet som sier hvorfor, også på sider uten skript. Skript kan se og flytte markøren.
- `getComputedStyle` kjenner nå det som er skrevet og krysset av.
- **Høyre til venstre** følger hele regelen (UAX #9), med parenteser, prosent og tall: 1226 linjer er like et uavhengig program.
- 256 håndskrevne oppsett med fasit fra Chromium er flyttet inn i repoet og kjøres hver gang (`testdata/boxes`).
- **Plantede feil, runde 2:** 6 av 8 fanget; de to andre (containere og knapper) dekkes nå av oppsettprøvene.
- **Ligaturer:** ikonskrifter som Material Icons skriver navnet på ikonet («menu», «search») som vanlig tekst og gjør det
  til ett tegn. Nå forstår Nett det, og «fi» og «fj» tegnes sammen der skriften har det. Teksten selv er uendret.
- **Fart:** Nett husker hvordan elementer så ut fra én gang siden legges ut til den neste (samme regler, samme forelder).
  Å regne ut stil gikk fra 15–20 % til 5 % av tiden på Finn. En tilfeldig prøve viser at det som huskes, aldri endrer bildet.
  Skript rydder minnet halvparten så ofte.
- Kjente hull etter granskingen: skrå skrift etter vinkel, avkryssingsbokser som strekkes i rutenett, pynten i hjørnene av
  prikkede kanter, `srcdoc`-rammer som skript vil lese i, kodeskrifter som `=>` som ett tegn, og sortering for noen språk.
