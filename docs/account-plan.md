<!-- SPDX-License-Identifier: Apache-2.0 -->
# Bruker og konto (Olivers ønske 2026-12-23, ikke bygd ennå)

- Ny maskin: velkomstflyten lager en bruker med navn, bilde og passord.
- Seinere: en konto på nett, brukt til nettsider og flere maskiner.
- Anbefaling: brukeren på maskinen virker alltid uten nett; nettkontoen er valgfri
  (løftet om ingen kontotvang). Passord hashes med Argon2id fra et revidert bibliotek.
  Lagrede innlogginger til nettsider krypteres på maskinen før de synkroniseres, så
  serveren aldri kan lese dem. Server: PostgreSQL. Passnøkler (WebAuthn) på sikt.
- Krever først: lagring på disk, innloggingsskjerm, TLS (finnes i planen for nett) og en
  server med personvern etter GDPR.
