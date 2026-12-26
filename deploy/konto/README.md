# ZELQA account service

Accounts, one-time codes by e-mail and signed logins, at `https://konto.konfidensiell.no`.
It runs next to the mail setup on the same server and must never require stopping,
restarting or reconfiguring anything that belongs to the mail setup or the server.

## API

All requests are `POST` with a JSON body of at most 4 KB. Answers are JSON.

| Status | Body | Meaning |
| --- | --- | --- |
| 200 | `{"ok": true, ...}` | done |
| 400 | `{"ok": false}` | missing or malformed field |
| 403 | `{"ok": false}` | wrong code, password or token, or expired |
| 404 | `{"ok": false}` | unknown path |
| 429 | `{"ok": false}` | too many requests, try later |
| 503 | `{"ok": false}` | the service could not handle it |

Fields: `epost` is an ASCII address (compared in lower case), `kode` is 8 digits, `passord`
is 10 to 128 characters (Unicode, normalized to NFC), `token` is 64 hex characters,
`maskin` and `utfordring` are 32 hex characters.

### Accounts

| Path | Body | Success |
| --- | --- | --- |
| `/v1/konto/ny` | `{"epost", "passord"}` | `{"ok": true}`, a code is mailed |
| `/v1/konto/bekreft` | `{"epost", "kode"}` | `{"ok": true}`, the account is active |
| `/v1/konto/logginn` | `{"epost", "passord"}` | `{"ok": true, "token": "<64 hex>"}` |
| `/v1/konto/ut` | `{"token"}` | `{"ok": true}`, also for a token that is already dead |
| `/v1/konto/glemt` | `{"epost"}` | `{"ok": true}`, a code is mailed if the account exists |
| `/v1/konto/nytt-passord` | `{"epost", "kode", "passord"}` | `{"ok": true}`, all tokens stop working |
| `/v1/konto/slett` | `{"token", "passord"}` | `{"ok": true}`, everything about the user is deleted |

- The account does not exist until `bekreft`. The code belongs to the password sent in the
  same `ny` call, so a second `ny` replaces both.
- `ny` for an existing account answers the same; the owner gets a mail saying it exists and
  nothing is changed.
- `logginn` answers 403 alike for wrong password, unknown and unconfirmed address.
- A token lasts 30 days. Only its SHA-256 is stored. No endpoint only checks a token.

### Machine codes (unchanged)

| Path | Body | Success |
| --- | --- | --- |
| `/v1/registrer` | `{"epost"}` | `{"ok": true}`, a confirmation code is mailed |
| `/v1/bekreft` | `{"epost", "kode", "maskin"}` | `{"ok": true}`, machine bound to address |
| `/v1/glemt` | `{"maskin"}` | `{"ok": true}`, a login code is mailed if the machine is known |
| `/v1/logginn` | `{"maskin", "kode", "utfordring"}` | `{"ok": true, "signatur"}` |

`signatur` is a hex Ed25519 signature over `zelqa-logginn-1\n<maskin>\n<utfordring>\n`,
using the two strings exactly as they were sent.

## Limits

- Codes last 10 minutes, work once and allow 5 attempts. A new code replaces the old one.
- **3 mails per hour per address**, counted across all endpoints, and 3 per machine. Extra
  mails are dropped silently (the answer is still 200). 100 mails per hour in total.
- Per IP and hour: 10 requests that may send mail, 60 code checks and sign-outs, 30
  password checks (`konto/logginn`, `konto/slett`).
- After the third wrong password for an address the wait is 30 s, doubling up to 15 min.
  During the wait the answer is 429, whether or not the account exists.
- Passwords are hashed with Argon2id (19 MiB, 2 passes, `argon2-cffi`).
- A bound machine is never moved to another address. Delete it first.

## Data

PostgreSQL 16, local socket only (no network port), peer authentication, so there is no
database password. Stored: address, password hash, hashed tokens, machine id and times.
Codes, unconfirmed accounts and counters are in memory only and are lost when the service
restarts. Root-only dumps go to `/var/backups/zelqa-konto` at 03:30 UTC and are kept 14
days, so a deleted user remains in dumps that long. The dumps are on the same disk as the
database and do not include the signing key.

## Install

Adds users `zelqakonto` and `zelqahttps` (no sudo), `/opt/zelqa-konto`, `/etc/zelqa-konto`
and systemd units. Put a checksum-verified `caddy` binary next to these files.

`needrestart` must be suspended, otherwise apt may restart Docker and the mail server:

```sh
sudo NEEDRESTART_SUSPEND=1 apt-get install --no-install-recommends --no-upgrade \
    postgresql-16 python3-argon2 python3-psycopg2
```

Then copy `postgresql/zelqa.conf` and `postgresql/pg_hba.conf` into `/etc/postgresql/16/main/`
(see the file headers), install `postgresql/memory.conf` as the drop-in it names, add its
line to `environment`, restart **only** `postgresql@16-main`, and run `postgresql/setup.sql`
as `postgres`. After that:

```sh
sudo sh install.sh
sudo sh /opt/zelqa-konto/sett-passord.sh        # needs a terminal
sudo ufw allow 443/tcp
sudo systemctl enable --now zelqa-konto zelqa-konto-backup.timer
sudo systemctl enable --now zelqa-konto-https   # after DNS: konto A <server IP>, not proxied
```

An older SQLite database is copied over, and verified row by row, with:

```sh
sudo -u zelqakonto python3 -I /opt/zelqa-konto/konto.py flytt /var/lib/zelqa-konto/konto.db
```

## Operation

Print the public key (the private key is created on the server and never leaves it):

```sh
sudo python3 -I /opt/zelqa-konto/konto.py offentlig-noekkel
```

Delete a user completely (by address), or one machine binding (by machine id):

```sh
sudo -u zelqakonto python3 -I /opt/zelqa-konto/konto.py slett <epost|maskin>
```

Restore a dump into the empty database:

```sh
sudo cat /var/backups/zelqa-konto/<file>.dump | sudo -u postgres pg_restore -d zelqakonto --clean --if-exists
```

Tests: `sh test.sh` as a normal user. It starts a throwaway PostgreSQL in `/tmp` and needs
the packages above plus `python3-cryptography`.
