# M16 T1 — profileringsgrunnlag

<!-- SPDX-License-Identifier: Apache-2.0 -->

## Metode

Alle målinger går gjennom `xtask`-ens målekatalog (`BENCH_METRICS`). Hver
metrikk har navn, enhet, kilde, en grense per arkitektur og akselerator, og
en rad i `build/bench.json` og `docs/bench-baseline.json`.

- **Gjestemåling:** kjerne- og brukertester skriver
  `ZELQA-METRIC <navn> <verdi>` på serieporten. Verdiene leses av verten og
  sjekkes mot grensen. `test=ipc-bench`, `gfx-bench`, `mem-bench`,
  `app-frame-bench` og `search-bench` bruker denne kilden.
- **Vertsmåling:** `boot-bench`, `boot` og `kernel-boot` måler veggklokken fra
  QEMU start til `ZELQA-TEST: PASS`, slik at fastvare, opplaster og kjerne
  inngår i kald oppstart.
- **Tre kjøringer:** `cargo xtask bench` kjører hver test tre ganger per
  arkitektur, tar medianen, avviser kjøringen hvis grensen brytes, og
  sammenlikner med `docs/bench-baseline.json`. Mer enn 10 % forverring feiler.
  Bare `bench --update-baseline` skriver ny referanse, og bare etter at alle
  grenser og regresjonskontroller er grønne. `cargo xtask ci` kjører samme
  kontroll via `bench(false)`.

## Målinger (TCG, 19. desember 2026)

Maskinen har ikke brukbar maskinvareakselerasjon (D77), så alle tallene er
TCG-estimater (`"note": "estimert"`). Grensene for TCG er egne estimatgrenser;
løftenes maskinvaregrenser står i katalogen og gjelder når `accel` er `kvm`
eller `hvf`.

| Løfte / metrikk | Enhet | x86-64 median | AArch64 median | TCG-grense | Maskinvaregrense |
|---|---|---:|---:|---:|---:|
| T3 `boot_to_desktop_ms` | ms | 17 655 | 20 287 | 30 000 | 3 000 |
| T4 `mem_desktop_kib` | KiB | 30 844 | 6 904 | 153 600 | 153 600 |
| T5 `app_first_frame_us` | µs | 1 033 680 | 1 102 341 | 5 000 000 / 6 000 000 | 100 000 |
| T6 `gfx_frame_us` (median) | µs | 4 550 745 | 3 078 155 | 12 000 000 / 8 000 000 | 16 600 |
| T6 `gfx_p99_us` (verste av 12) | µs | 4 786 319 | 3 492 516 | 15 000 000 / 10 000 000 | 16 600 |
| T7 `search_query_us` | µs | 7 500 | 4 454 | 50 000 | 50 000 |
| IPC `ipc_roundtrip_ns` | ns | 27 335 | 25 664 | 200 000 | 200 000 |
| `boot_to_pass` | ms | 2 016 | 5 824 | 15 000 / 20 000 | 10 000 |
| `kernel_boot_to_pass` | ms | 14 846 | 16 673 | 25 000 / 30 000 | 8 000 |

## Profil per område

- **Oppstart:** `kernel_boot_to_pass` (14,8 s x86-64, 16,7 s AArch64) og
  `boot_to_pass` (2,0 s / 5,8 s) viser at nesten hele TCG-tiden ligger i
  kjerneoppstarten og den grafiske oppstartsveien, ikke i fastvaren. Kalde
  `boot-bench`-kjøringer til skrivebordet ender på 17,7 s / 20,3 s, under
  TCG-grensen på 30 s. Maskinvaregrensen på 3 s er ikke målt.
- **Minne:** `mem-bench` tegner det tomme skrivebordet og rapporterer
  kjernebilde + bakbuffer + brukte fysiske rammer mens skrivebordstilstanden
  lever: 30 844 KiB på x86-64 og 6 904 KiB på AArch64. Begge er langt under
  150 MiB-grensen. Forskjellen skyldes hovedsakelig kjernebildets størrelse og
  bakbufferen på de to arkitekturene.
- **Appstart:** `app-frame-bench` åpner Files-appen på et ferskt skrivebord og
  måler første komplette bilde (tegn, kompositt, presenter): 1,03 s / 1,10 s
  under TCG. Dette er et TCG-estimat; 100 ms-grensen er en maskinvaregrense.
- **Compositor:** `gfx-bench` tegner showcase-scenen 12 ganger med 1 ns
  monoton klokke. Median og p99 (verste av 12) rapporteres; begge holder
  TCG-estimatgrensene. 16,6 ms (60 bilder/s) er ikke målt på maskinvare.
- **Systemsøk:** `crates/zelqa-search` bygger en sortert prefiksindeks for
  100 000 filer pluss én norsk testfil, med ASCII-fold og binærsøk.
  `search-bench` måler verste av fem spørringer, inkludert prefikset `fil-`
  med 100 000 treff begrenset til 100 resultater: 7,5 ms x86-64 og 4,45 ms
  AArch64, under 50 ms-grensen også under TCG.
- **IPC:** `ipc-bench` måler median rundtur for 100 kall: 27,3 µs x86-64 og
  25,7 µs AArch64, under 200 µs-grensen.

## Kjente svakheter

- Alle tall i denne rapporten er TCG-estimater. Løftene for oppstart, appens
  første bilde og 60 bilder/s har maskinvaregrenser som ikke er verifisert på
  denne verten; `bench` vil bruke `hw_limit` og merke radene `"measured"` når
  den kjører med KVM/HVF.
- `boot_to_desktop_ms` måler veggklokke inkludert QEMU-oppstart og fastvare,
  ikke bare kjernens tid til første skrivebordsbilde.
- `gfx_p99_us` er verste av 12 bilder, en konservativ øvre approksimasjon for
  p99, ikke en fordeling over mange hundre bilder.
- `mem_desktop_kib` er kjernens faktiske fotavtrykk (kjernebilde, bakbuffer
  og brukte fysiske sider), ikke et fullt prosess-/app-minnebilde.
