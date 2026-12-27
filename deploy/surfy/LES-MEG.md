<!-- SPDX-License-Identifier: Apache-2.0 -->
# Surfy på serveren din

GitHub-jobben `surfy` bygger søkemotoren og installerer den. **Ikke** trykk «Re-run» på
den gamle, røde kjøringen: den bruker en eldre og mindre sikker oppskrift.

Du gjør dette én gang:

1. Åpne <https://github.com/olivermolandeyde-ux/tindr-os/settings/secrets/actions>.
2. Trykk **New repository secret** og lag disse. Skriv verdiene der, aldri i chatten.
   - `SURFY_HOST`: serverens adresse.
   - `SURFY_USER`: brukernavnet du logger inn med.
   - `SURFY_KEY`: den private SSH-nøkkelen (hele filen). Bruker du passord i stedet, lager
     du `SURFY_PASSWORD`.
   - `SURFY_KNOWN_HOSTS`: serverens fingeravtrykk, så jobben aldri gir passordet til en
     fremmed maskin. På PC-en din, etter at du har logget inn på serveren minst én gang:
     `ssh-keygen -F SERVERENS-ADRESSE` – lim inn linjene den skriver ut (uten de som
     begynner med `#`). Adressen må være skrevet likt som i `SURFY_HOST`.
3. Installer: åpne <https://github.com/olivermolandeyde-ux/tindr-os/branches>, trykk
   **New branch**, kall den `surfy-deploy` og velg kilden `claude/ui-grunnmur`. Da starter
   jobben. Ingenting installeres før du gjør dette. Skal du installere på nytt senere,
   sletter du grenen `surfy-deploy` og lager den igjen.
4. Surfy lytter på port 8088. Ikke åpne den porten utenfra. Hos deg står en
   HTTPS-tjener foran, og adressen er `https://surfy.konfidensiell.no`.

5. ZELQA søker der av seg selv og har den som snarveien «Surfy».

Oppdaterer du Surfy senere, vises nye ikoner og utdrag først når alle nettstedene er
lest på nytt, det kan ta en halvtime.

Jobben lager bare `/opt/surfy`, `/var/lib/surfy` og tjenesten `surfy`. Den stopper uten å
endre noe hvis et av navnene eller porten er i bruk. Ingenting annet fjernes, omstartes
eller endres. Surfy får høyst halve én prosessor og 1 GB minne.

Hvilke nettsteder som leses, står i `/opt/surfy/sites.txt` på serveren. Surfy leser dem på
nytt hvert døgn og følger `robots.txt`.

Vil du fjerne Surfy igjen:
`sudo systemctl disable --now surfy && sudo rm /etc/systemd/system/surfy.service && sudo rm -r /opt/surfy /var/lib/private/surfy /var/lib/surfy`
