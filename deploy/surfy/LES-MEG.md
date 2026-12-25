<!-- SPDX-License-Identifier: Apache-2.0 -->
# Surfy på serveren din

GitHub-jobben `surfy` bygger søkemotoren og installerer den. Du gjør dette én gang:

1. Åpne <https://github.com/olivermolandeyde-ux/tindr-os/settings/secrets/actions>.
2. Trykk **New repository secret** og lag disse. Skriv verdiene der, aldri i chatten.
   - `SURFY_HOST`: serverens adresse.
   - `SURFY_USER`: brukernavnet du logger inn med.
   - `SURFY_KEY`: den private SSH-nøkkelen (hele filen). Bruker du passord i stedet, lager
     du `SURFY_PASSWORD`.
3. Gå til **Actions**, velg den røde kjøringen `surfy`, og trykk **Re-run all jobs**.
4. Vil du nå søket utenfra, må port 8088 åpnes i Azure: velg maskinen, **Networking**,
   **Add inbound port rule**, port 8088, TCP.

5. I ZELQA: åpne Nett, skriv `http://SERVERENS-ADRESSE:8088`, og trykk på stjerna. Siden
   lagres som snarveien «Surfy», og søk går til din egen server i stedet for DuckDuckGo.

Jobben lager bare `/opt/surfy`, `/var/lib/surfy` og tjenesten `surfy`. Den stopper uten å
endre noe hvis et av navnene eller porten er i bruk. Ingenting annet fjernes, omstartes
eller endres. Surfy får høyst halve én prosessor og 1 GB minne.

Hvilke nettsteder som leses, står i `/opt/surfy/sites.txt` på serveren. Surfy leser dem på
nytt hvert døgn og følger `robots.txt`.

Vil du fjerne Surfy igjen:
`sudo systemctl disable --now surfy && sudo rm /etc/systemd/system/surfy.service && sudo rm -r /opt/surfy /var/lib/private/surfy /var/lib/surfy`
