<!-- SPDX-License-Identifier: Apache-2.0 -->
# Hva ZELQA trenger av Varde

Skrevet 2026-12-23 etter lesing av kontrakt 0.8 (`api/*.vapi`), `std/tindr.varde` og
`docs/tindr-api.md` i Varde-repoet på `7271f60`. Skrivebordet og alle appene skal skrives i
Varde, på ekte data. Alt under er tillegg: gamle moduler skal virke som før. Navnene er
forslag. ZELQA bygger vertssiden av hvert punkt når Varde-siden er bestemt.

Trenger ikke noe nytt: Kalkulator, Klokke og vanlige skjermbilder. De bygges nå.

## 1. Mapper (Filer) – trengs først

I dag kan en app åpne, lage og slette en fil den vet navnet på, men ikke se hva en mappe
inneholder.

```
// Verdi: antall byte skrevet i bufferen. Én post per navn, skilt med linjeskift:
// slag (f eller m), størrelse, endret (ms siden 1970), navn – skilt med tabulator.
// Er bufferen for liten, er verdien lengden som trengs, og ingenting er skrevet.
async fn dir_list(dir: Dir, buf_ptr: i32, buf_len: i32) -> i32
async fn dir_make(dir: Dir, name_ptr: i32, name_len: i32) -> i32
async fn dir_rename(dir: Dir, from_ptr: i32, from_len: i32, to_dir: Dir, to_ptr: i32, to_len: i32) -> i32
```

- `dir_rename` med en annen mappe som mål er også flytting.
- `dir_remove` bør gi status 2 for en mappe som ikke er tom.
- I språket: `mappe.liste() -> [Oppføring]`, `mappe.nyMappe(navn)`, `mappe.flytt(navn, til:, navn:)`.

## 2. Brukerens filer (Filer, Editor, Bilder)

`Files` er appens eget område. Appene trenger også brukerens filer, uten å få alt:

- `uses hjem: Home` – hele hjemmemappa som en `Dir`. Bare for Filer.
- `ui_pick(ui, slag, …)` – verten viser filvelgeren og gir en `File` eller `Dir` for det
  brukeren valgte. For alle andre apper. Appen ser aldri resten.
- Dokument ved start: en fil som er åpnet fra Filer, kommer som håndtak i en ny hendelse
  `open_file(file, name_ptr, name_len)`.

## 3. Tekst over flere linjer (Editor, Notater)

`Tekstfelt` har én linje. Editoren trenger en ny node, `Tekstområde`: flere linjer, rulling,
markering, valgfritt fast tegnbredde, og hendelse 2 som før. Verten eier streken, markeringen
og angring av skriving. Nyttig i tillegg: `ui_prop` for om teksten brytes.

## 4. Kommandoer (Terminal)

Et nytt håndtak, som bare Terminal får:

```
handle Shell
fn shell_write(shell: Shell, ptr: i32, len: i32)              // det brukeren skriver
async fn shell_read(shell: Shell, buf_ptr: i32, buf_len: i32) -> i32  // 0 når skallet er slutt
fn shell_size(shell: Shell, columns: i32, rows: i32)
```

Terminalen tegner selv, så den trenger også punkt 5.

## 5. Tastatur og peker på Lerret (Terminal, spill, tegning, skrivebordet)

`Lerret` har ingen hendelser i dag. Forslag, sendt bare til noder som ber om dem med `ui_on`:

| Hendelse | Data |
|---|---|
| 7 trykk ned, 8 flyttet, 9 sluppet | `x y knapp` i logiske piksler |
| 10 tast ned, 11 tast opp | `kode tegn modifikatorer`; `tegn` er UTF-8, tomt for piltaster |
| 12 rullet | `dx dy` |
| 13 ny størrelse | `b h` – så lerretet kan fylle vinduet |

## 6. Bilde

En node `Bilde` som viser en `File` (PNG eller JPEG), med tilpasning (hele, fyll). Verten
dekoder. V23.2 venter på at verten kan lese bildefiler: det kan ZELQA.

## 7. V25: ja takk

- `ui_title(ui, ptr, len)` – vindustittel.
- `Notify` – `notify(tittel, tekst)`. ZELQA viser varselet; brukeren kan slå av per app. Ingen
  dialog første gang. Et varsel som klikkes når appen er lukket, starter appen.
- `Clipboard` – skrive er alltid lov. Lese er lov når brukeren nettopp har trykket lim inn i
  appen; ellers status 2.
- `Meny` i UI-treet – kan vente.

## 8. Innstillinger og System

```
handle Settings   // bare Innstillinger
fn setting_get(s: Settings, name_ptr: i32, name_len: i32, buf_ptr: i32, buf_len: i32) -> i32
fn setting_set(s: Settings, name_ptr: i32, name_len: i32, ptr: i32, len: i32) -> i32

handle System     // bare System
fn system_usage(s: System, what: i32) -> i64   // 0 arbeid i ns, 1 CPU-er, 2 minne, 3 minne i alt
```

Alle apper bør få vite om temaet er lyst eller mørkt, slik at et `Lerret` kan følge det.

## 9. Skrivebordet selv

Dock, topplinje, søk og kontrollsenter i Varde trenger et håndtak bare skrivebordet får:

```
handle Desktop
async fn desktop_next(d: Desktop, buf_ptr: i32, buf_len: i32) -> i32   // hva som endret seg: vinduer, apper
fn desktop_open(d: Desktop, app_ptr: i32, app_len: i32) -> i32
fn desktop_window(d: Desktop, window: i32, action: i32, x: i32, y: i32)  // fram, flytt, minimer, lukk
```

Skjermtjenesten setter sammen flatene; Varde-koden bestemmer hva som er hvor. Dette kan
vente til appene er flyttet.

## 10. Nett

`net_get` holder til å hente sider. For Nett trengs i tillegg svarhoder (`response_header`),
adressen etter viderekobling, og `net_send(metode, adresse, hoder, kropp)` for skjemaer.

## 11. Markering i tekstfelt fra appen

Kontrakt 0.8 lar verten eie markøren og markeringen i `Tekstområde`. En editor med søk
må kunne si «marker byte 120 til 128 og rull dit», og bør kunne lese hvor markøren står
(linje og kolonne). Forslag:

```
fn ui_select(node: i32, from: i32, to: i32)   // byte i teksten; verten ruller dit
```

Spurt Varde-økta 2026-12-23.

## 12. Utseende i appene (fra designkritikken 2026-12-23)

- En større tekststil (`Stil.stor`) til svaret i kalkulatoren.
- En tredje knappevariant, så operatorer kan skilles fra C og Slett.
- Et lite ikon i en rad (`Ikon(.mappe)`, `Ikon(.fil)`) til filbehandleren.

Meldt Varde-økta 2026-12-23. Alle tre og markeringen (punkt 11) finnes nå på `v10` (6860a73).
Verten har stil `stor`, `tonet` og `Ikon`; markeringen bygges med Editor.

## 13. Funnet med den nye filbehandleren (2026-12-23)

- En knapp som ikke kan brukes nå (`.av(sann)`). I dag sier appen det med en etikett som
  slutter på «ikke tilgjengelig».
- Kolonner i en liste: en `Tekst` med `maksBredde` i en rekke får i ZELQA akkurat den
  bredden. En egen `.bredde(…)` ville sagt det tydeligere.
- Node-numrene flytter seg når en rad over forsvinner, så en annen knapp kan arve tastaturet.
- Tegnnavnene `klokke`, `ned` og `apper` (utover de Varde har).

## Rekkefølge

1 → 3 → 2 → 5 og 4 → 7 → 6 → 8 → 10 → 9.

## 14. `return` med verdi inne i `do` (2026-12-24)

En funksjon som gir en verdi kan ikke `return`-e den fra innsiden av en `do`-blokk: E0294
(«cannot generate code for it yet»). Editor bruker en variabel i stedet.
