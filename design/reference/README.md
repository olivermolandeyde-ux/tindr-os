<!-- SPDX-License-Identifier: Apache-2.0 -->
# Designfasit for skrivebordet

`tindr-os-elfanto.html` er Olivers simulering av Tindr-skrivebordet (Tindr OS 0.4), kopiert
uendret 2026-11-15 (SHA-256 starter med `76500f8735aab89d`). Oliver: «vil ha det akkurat som
jeg har vist i html filen». Skrivebordet i Tindr skal se ut og oppføre seg slik. Farger, glans
og oppsett justeres ikke etter egen smak. Gullbildene for skrivebordet måles mot denne fila
(D54).

Fila gjør ingen nettkall. Den lagrer tilstand (filtreet, bakgrunn, viskositet) i
`localStorage` under nøkkelen `tindr-honey-v1`.

## Skjermbilder (`screens/`, 1440×900)
| Fil | Viser |
|---|---|
| `desktop.png` | Tomt skrivebord |
| `files.png` | Filer åpen |
| `terminal.png` | Terminal 0.4 åpen |
| `system.png` | Systeminnstillinger åpen |
| `about.png` | Om Tindr åpen |
| `metal-honey-close.png` | Metal Honey midt i lukkingen av Filer (0,8 s av 1,5 s) |

Slik ble de tatt:
- macOS WebKit (Safari-motoren) via `shoot.swift`, i 1440×900 og skalert ned fra 2× Retina.
- Fjord Sans ble lastet fra `assets/fonts/fjord-sans/` med `@font-face` i en kopi under
  `build/`, fordi fonten ikke er installert på maskinen. Selve fasitfila er ikke endret.
- `localStorage` ble tømt før hvert bilde, så alt vises med standardtilstand.
- Klokka viser tidspunktet bildet ble tatt (søndag 15. november, 00:13–00:14).

## Hva fila inneholder
- **Metal Honey** (Olivers navn på signatureffekten). Når et vindu lukkes eller minimeres,
  smelter det: kantene runder seg, bunnen siger i tunge lapper, lappene strekker seg som
  tråder langs en hengende kurve mot vinduets ikon i dokken (med dråpespiss, innsnevret hals
  og perler som glir langs tråden), plata synker, trådene snører seg av og samles som en pøl
  i ikonet, som gløder. Åpning spiller det samme baklengs. Varighet 1,5 s (lukk) og 1,3 s
  (åpne) ganger kromviskositeten. Farge: titan med glans (gradient fra `#f8fbfd` via
  `#0d1115` til `#58636e`).
- Effekten tegnes på et lerret og filtreres med SVG-filteret `#honey`: Gaussian blur
  (σ 6), alfaterskel (metaball, `24·a − 10`), ny blur (σ 2,6), diffus lyssetting
  (azimut 235°, elevasjon 52°) og spekulær lyssetting (eksponent 38), satt sammen til
  glinsende metall.
- **Systeminnstillinger:** bakgrunn (fire valg) og «Kromviskositet» 0,6–2,2× (standard
  1,0×, «Høyere verdi gir tregere, seigere krom»), og «Nullstill».
- **Toppfelt** 40 px: mørkt glass med uskarphet og en kromlinje under; logo, «Tindr», navn
  på aktiv app; menyene Om, Filer, System; dato og klokke i midten; wifi og batteri til høyre.
- **Stor klokke** øverst til høyre (vekt 200, metallgradient) med dato under.
- **Ikonkolonne** til venstre og **dokk** nederst, med metallknapper som gløder under
  Metal Honey.
- **Apper:** Filer (sidefelt Home, Documents, Projects, Pictures, Downloads; «+ Mappe» og
  «+ Fil»; dobbeltklikk åpner Tekstredigerer), Terminal 0.4 (`help ls pwd cd mkdir touch cat
  write rm clear date whoami open`), Systeminnstillinger og Om Tindr («Fjell, stål og vinduer
  som renner som flytende krom»).
- Vinduer: glass med uskarphet, tittel i versaler med metallgradient på aktivt vindu, tre
  metallknapper (minimer, maksimer, lukk i rødt metall), kan dras og endres i størrelse.

## Avvik Tindr ikke kan arve direkte
Disse er ikke rettet i fasiten; de er notert så Tindr-versjonen treffer riktig:
- Mappe- og filikonene er emoji (📁 📝 📄). På en Mac tegnes de med Apples emoji-tegninger.
  Tindr tegner egne ikoner i samme størrelse og plass (AGENTS.md del 8).
- Terminal-ikonet er `⌘` (U+2318). Tindr tegner sin egen glyf for det.
- Terminalen ber om Consolas, som ikke finnes på Mac; skjermbildet viser Courier. Tindr
  trenger en egen monospace-variant.
- Den store klokka ber om vekt 200; Fjord Sans har Thin (100), Regular (400) og Bold (700),
  så nettleseren bruker Thin.
- Bakgrunnsknappene i Systeminnstillinger er tomme i fila (data-URI-en med anførselstegn
  bryter `style`-attributtet).
- Bakgrunnsbildet er innebygd JPEG (ca. 480 kB). Rettighetene er ikke avklart
  (`docs/NEEDS-OLIVER.md`).
