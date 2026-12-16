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
- M6 ble bygget og committet i `4d957e8`: `tindr-initrd` (TINDRIN1 med
  sjekksum), `tindr-alloc` (boundary-tags, deling, sammenslåing og vekst),
  `tindr-manifest` (`name`, `program`, `restart`), egen libc for C,
  `tindr-rt` med global allokator for Rust, og Hearth som leser initrd,
  starter tjenester og restarter dem etter manifestet. Kjernen fikk
  `SYS_HEAP_GROW` (16), `SYS_INITRD_LIST` (17), `SYS_INITRD_READ` (18) og
  `SYS_SPAWN` (19), 32-byte `TaskEvent` og `crash:`-logg med PC og adresse.
  Normal oppstart skriver `Tindr is up; memory is online; starting Hearth.`
- `qemu:c-program`, `qemu:rust-program`, `qemu:hearth` og `qemu:image-boot`
  gikk grønt på x86-64 og AArch64. `cargo xtask check` ga `check: OK`.
- Feil funnet og rettet: `tindr-alloc::ensure` vokste ikke når heapen var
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
- M7-planen er skrevet i `docs/milestones/m7.md`: `tindr-pci`, `tindr-virtio`,
  kjerneenhetsobjekt med syscall 20–24 (enhetsliste, åpning, MMIO, IRQ, DMA),
  opprydding ved død driver, brukerromsdrivere for virtio-blk/nett/GPU/inndata
  og QEMU-testene `driver-block`, `driver-restart`, `driver-net`, `driver-gpu`
  og `driver-input`. Hearth får drivermanifest med `kind` og `match`.
- Første oppgave er T1 `tindr-pci` med host-tester og fuzz.

## 2026-12-16 M7 T1 tindr-pci
- `crates/tindr-pci` er lagt til med MCFG-parser (SDT-hode, lengde, maks 32
  oppføringer, basejustering og busområde), ECAM-adressering relativt til
  `start_bus`, BAR-base og -størrelse (I/O, 32- og 64-bits minne), og et
  konfigurasjonsrom med ID-er, klasse, kommandobits og løkkesikker
  kapabilitetsvandring (oppdager syklus, ugyldig peker og for mange ledd).
- Fem host-tester, inkl. fuzz av 3000 muterte MCFG-tabeller og 3000 tilfeldige
  configrom, er grønne. `tindr-pci` ble lagt inn i `HOST_PACKAGES` i `xtask`, så
  `cargo xtask check` linter og tester den (grønn etter clippy-retting i
  `720f68e`).
- M7 T1 er krysset av i `docs/milestones/m7.md`. Neste er T2 `tindr-virtio`.
