#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Reads the mailbox password from a hidden prompt and stores it so only the service user can read it.
# Run on the server with a terminal: sudo sh /opt/zelqa-konto/sett-passord.sh
set -eu

dest=/etc/zelqa-konto/smtp-passord
printf 'Passord til support@konfidensiell.no: ' >&2
trap 'stty echo' EXIT INT TERM
stty -echo
IFS= read -r pw
stty echo
printf '\n' >&2
[ -n "$pw" ] || { echo 'Tomt passord, ingenting lagret.' >&2; exit 1; }

umask 077
tmp=$(mktemp /etc/zelqa-konto/.pw.XXXXXX)
printf '%s\n' "$pw" >"$tmp"
chown zelqakonto:zelqakonto "$tmp"
chmod 0400 "$tmp"
mv -f "$tmp" "$dest"
echo 'Lagret.' >&2
