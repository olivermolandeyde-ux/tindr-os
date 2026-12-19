<!-- SPDX-License-Identifier: Apache-2.0 -->
# Utsatt idé: automatiske oppdateringer og kontoer

Dato: 2026-12-19. Status: utsatt til etter at M22 er tagget (ZELQA 1.0).

Oliver har en Azure-server som kan brukes hvis ZELQA trenger en server.
Planen er at dette tas etter M22, ikke i M0–M22:

- **Automatisk oppdatering:** en valgfri oppdateringstjeneste som sjekker en
  HTTPS-server for nye signerte systembilder, laster ned riktig arkitektur og
  legger oppdateringen i den inaktive A/B-slotten. Lokal A/B, verifisering og
  automatisk tilbakefall fra M15 gjenbrukes. Systemet skal fortsatt virke uten
  nett og uten server.
- **Konto og innlogging:** brukerkontoer og pålogging kan planlegges senere,
  som en valgfri tjeneste. Ingenting i kjernen eller M0–M22 skal kreve konto,
  telemetri eller tilkobling til en server.

Serveren, domenenavn, nøkler og driftsmodell avklares i planleggingen etter
M22. Ingen serverdetaljer eller hemmeligheter legges i repoet nå.
