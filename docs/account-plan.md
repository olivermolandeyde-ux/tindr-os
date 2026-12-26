<!-- SPDX-License-Identifier: Apache-2.0 -->
# Bruker og konto (Olivers ønske 2026-12-23; lokal bruker og e-postkode er bygd 26. desember)

- Ny maskin: velkomstflyten lager en bruker med navn, bilde og passord.
- Seinere: en konto på nett, brukt til nettsider og flere maskiner.
- Anbefaling: brukeren på maskinen virker alltid uten nett; nettkontoen er valgfri
  (løftet om ingen kontotvang). Passord hashes med Argon2id fra et revidert bibliotek.
  Lagrede innlogginger til nettsider krypteres på maskinen før de synkroniseres, så
  serveren aldri kan lese dem. Server: PostgreSQL. Passnøkler (WebAuthn) på sikt.
- Krever først: lagring på disk, innloggingsskjerm, TLS (finnes i planen for nett) og en
  server med personvern etter GDPR.

## Lokal bruker (besluttet 26. desember, bygges nå)

Valg som ble vurdert: (a) bare navn og bilde, uten passord; (b) navn og passord med
innloggingsskjerm; (c) som b, og i tillegg kryptert `/home`. Valgt: **b** nå, c senere.
(a) er ikke «en ekte bruker», og c krever nøkkelhåndtering i filsystemet.

- Passordet lagres aldri. Det lagres et tilfeldig salt og en Argon2id-hash (revidert crate,
  føres i `docs/third-party.md`), med kostnad som tar merkbar tid. Passordet skrives aldri i
  logg, og bufferen nulles etter bruk.
- Lagres i `/home/.bruker`. Uten ZELQAs datadisk ligger `/home` i minnet: da sier
  velkomsten fra at brukeren blir borte ved omstart.
- Innloggingsskjermen vises før skrivebordet når det finnes en bruker med passord. Feil
  passord gir en økende ventetid.
- Uten kryptert disk beskytter passordet skjermen, ikke filene. Det skal stå i
  brukerveiledningen.
- Nettkontoen (senere) krever en server Oliver selv velger. Ingenting settes opp på
  Azure-maskinen eller andre tjenester uten at han har bedt om det.

Innloggingen tegnes av skrivebordet (`crates/zelqa-desktop/src/lock.rs`), ikke av en app:
se `docs/decisions.md`.

## Bygging i steg (26. desember)

Varde `v10` (`4e8abfe`) har `.hemmelig()`, og `zelqa-varde` kjenner feltet (`ui_prop` 23).
Kompilatoren bygges fra Varde-repoet uten `secrets/`. Bare apper som endres, bygges på nytt.

1. Protokollen (`zelqa-window`): appen kan sende korte tekster (navn, passord) til
   skrivebordet i biter, med en grense. Bare Innstillinger får sende dem.
2. Skjermtjenesten: lager og leser `/home/.bruker` med `zelqa-user`, passordet nulles etter
   bruk, og ventetiden etter feil (`wait_after`) holdes her, ikke i appen.
3. Velkomsten og siden Bruker: navnefelt og skjult passordfelt som virker.
4. Låst skrivebord: finnes det en bruker, vises innloggingen først, og ingen andre taster,
   klikk eller snarveier når skrivebordet før riktig passord. Krasjer appen som tegner den,
   er skrivebordet fortsatt låst.
5. QEMU-test: lag bruker, start på nytt, feil passord slipper ikke inn, riktig gjør det.
