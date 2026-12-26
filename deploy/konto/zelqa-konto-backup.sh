#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Nightly dump of the account database, readable by root only. Keeps 14 days.
set -eu
umask 077
dir=/var/backups/zelqa-konto
install -d -o root -g root -m 0700 "$dir"
tmp=$dir/.ny.dump
trap 'rm -f "$tmp"' EXIT
# The dump is written by root's shell; only the reading side runs as postgres.
runuser -u postgres -- pg_dump -Fc zelqakonto >"$tmp"
[ -s "$tmp" ]
mv "$tmp" "$dir/zelqakonto-$(date +%F).dump"
find "$dir" -name 'zelqakonto-*.dump' -mtime +13 -delete
