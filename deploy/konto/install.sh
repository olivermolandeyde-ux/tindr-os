#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Installs the ZELQA account service next to whatever already runs on the server. Adds only its own
# users, directories and units. Run as root from the directory holding these files and a verified
# `caddy` binary. PostgreSQL is set up
# separately, see README.md. Does not open the firewall, start anything or touch the password.
set -eu

for u in zelqakonto zelqahttps; do
    id "$u" >/dev/null 2>&1 || useradd --system --user-group --no-create-home --shell /usr/sbin/nologin "$u"
done

install -d -o root -g root -m 0755 /opt/zelqa-konto
install -o root -g root -m 0644 konto.py Caddyfile sett-passord.sh /opt/zelqa-konto/
install -o root -g root -m 0755 caddy /opt/zelqa-konto/caddy
install -o root -g root -m 0700 zelqa-konto-backup.sh /opt/zelqa-konto/

install -d -o root -g zelqakonto -m 0750 /etc/zelqa-konto
if [ ! -e /etc/zelqa-konto/noekkel.pem ]; then
    NOEKKELFIL=/etc/zelqa-konto/noekkel.pem /usr/bin/python3 -I /opt/zelqa-konto/konto.py lag-noekkel >/dev/null
    chown zelqakonto:zelqakonto /etc/zelqa-konto/noekkel.pem
    chmod 0400 /etc/zelqa-konto/noekkel.pem
fi

install -o root -g root -m 0644 zelqa-konto.service zelqa-konto-https.service \
    zelqa-konto-backup.service zelqa-konto-backup.timer /etc/systemd/system/
systemctl daemon-reload
