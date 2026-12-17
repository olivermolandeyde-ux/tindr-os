<!-- SPDX-License-Identifier: Apache-2.0 -->
# Rapport: Varde-vert på ZELQA (kontrakt 0.8, første del)

Dato: 2026-12-17. Gren: `varde-integration` (fra `milestone-9`).

## Hva som ble bygget
- **Vardes kjernekrater hentet inn:** `third_party/varde/varde-wasm` og
  `third_party/varde/varde-rt` fra Varde `6ddc0c7` (V13), med VTL 1.0-lisens
  og egne SPDX-linjer. Varde ble klonet med sparse checkout; `secrets/` ble
  aldri klonet eller lest. `cargo xtask check` godtar nå både Apache-2.0 og
  `LicenseRef-VTL-1.0`.
- **Varde-vert i brukerrommet (`userland/varde/main.rs`):** kjører Varde-moduler
  på `varde-wasm` og implementerer:
  - Log: håndtak 1, UTF-8-kontroll og grenser.
  - Ui: håndtak 2 i apper; `ui_begin` med bildenummer, `ui_node`, `ui_text`,
    `ui_hint`, `ui_prop`, `ui_on`, `ui_commit`; treet valideres og lagres;
    `ui_event` sender callback og bilde tilbake.
  - Files: `Files`, `Dir`, `File`-håndtak med navnekontroll (ingen `..`,
    ledende `/` eller NUL), async `dir_open`/`dir_create`/`dir_remove`,
    `file_read`/`file_write`/`file_size`/`file_close` over kjernens
    Unix-filsyscalls på `/varde`.
  - Clock: `clock_now`, `clock_monotonic`, async `clock_sleep` via ny syscall
    37 (`SYS_CLOCK`, monotone millisekunder), med ekte venting i `yield`.
  - Async: operasjonsnumre, `resume(op, status, value)` nøyaktig én gang, og
    `varde_live`-kontroll (0 etter `main`; stabil over gjentatte hendelser).
- **Varde-apper i initrd:** `hello.varde` (`fn main`), `teller.varde`
  (Teller-eksempelet), `filer.varde` (async filskriving/lesing) og
  `klokke.varde` (async venting), kompilert med Varde V13 til `.wasm`.
- **Ny QEMU-test `varde`** i `xtask`, med `Phase::Varde` i kjernen.

## Bevis
- `cargo xtask check`: `check: OK` (fmt, SPDX, clippy, hosttester, UEFI og
  kjernebygg for begge arkitekturer).
- `PASS varde [x86_64, tcg] in 10.57s`.
- `PASS varde [aarch64, tcg] in 15.41s`.
- `PASS unix [x86_64, tcg] in 11.00s` (regresjon etter `SYS_CLOCK`).
- Testen beviser: `hello` logger `hei fra varde` og `42` og har 0 levende
  objekter; Teller viser `Trykk: 0`, så `Trykk: 1` og `Trykk: 2` etter trykk
  med stabil `varde_live`; Filer skriver `hei fra varde` til kjernens filsystem
  `/varde/notater/a.txt`, leser den tilbake i UI-treet og holder `varde_live`
  stabil; Klokke venter minst 5 ms og ser at tiden går framover.

## Gjenstår (ikke bygget ennå)
- Gate-meldinger og tjenester med supervisjon/omstart (D32-formatet), med
  blokkering og `blocking fn` for tjenester.
- Net, Media (skal ikke bygges før V6 ifølge kontrakten), `render`/hot reload.
- AOT (`varde-aot`) i stedet for tolk, og `gate_attach`-overlevering av håndtak.
- Interaktiv UI-inndata (tastatur/mus) og skjermtegning; treet ligger klart
  for M10–M12.
