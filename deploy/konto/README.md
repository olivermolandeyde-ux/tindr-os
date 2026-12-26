# ZELQA account service

One-time codes by e-mail and signed logins, at `https://konto.konfidensiell.no`.
It runs next to the mail setup on the same server and must never require stopping,
restarting or reconfiguring anything that was there before.

## API

All requests are `POST` with a JSON body of at most 2 KB.

| Path | Body | Success |
| --- | --- | --- |
| `/v1/registrer` | `{"epost"}` | `{"ok": true}`, a confirmation code is mailed |
| `/v1/bekreft` | `{"epost", "kode", "maskin"}` | `{"ok": true}`, machine bound to address |
| `/v1/glemt` | `{"maskin"}` | `{"ok": true}`, a login code is mailed if the machine is known |
| `/v1/logginn` | `{"maskin", "kode", "utfordring"}` | `{"ok": true, "signatur"}` |

`maskin` and `utfordring` are 32 hex characters, `kode` is 8 digits. `signatur` is a hex
Ed25519 signature over `zelqa-logginn-1\n<maskin>\n<utfordring>\n`, using the two strings
exactly as they were sent. Errors are `{"ok": false}` with status 400 (bad input),
403 (wrong, used or expired code), 404 or 429 (too many requests from one IP).

## Rules

- Codes last 10 minutes, work once and allow 5 attempts. A new code replaces the old one.
- At most 3 mails per hour per address and per machine (dropped silently), 10 mail requests
  and 60 code checks per hour per IP, and 100 mails per hour in total.
- A bound machine is never moved to another address. Delete it first.
- Stored: address, machine id, time. Codes (keyed hashes) and counters are in memory only,
  so restarting the service drops pending codes.

## Install

Adds users `zelqakonto` and `zelqahttps` (no sudo), `/opt/zelqa-konto`, `/etc/zelqa-konto`
and two systemd units. Put a checksum-verified `caddy` binary next to these files, then:

```sh
sudo sh install.sh
sudo sh /opt/zelqa-konto/sett-passord.sh        # needs a terminal
sudo ufw allow 443/tcp
sudo systemctl enable --now zelqa-konto
sudo systemctl enable --now zelqa-konto-https   # after DNS: konto A <server IP>, not proxied
```

The signing key is created on the server, readable only by `zelqakonto`. Print the public key:

```sh
sudo python3 -I /opt/zelqa-konto/konto.py offentlig-noekkel
```

Delete a user completely (by address or machine id):

```sh
sudo -u zelqakonto python3 -I /opt/zelqa-konto/konto.py slett <epost|maskin>
```

Tests: `python3 -m unittest -v test_konto` (needs `python3-cryptography`).
