#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Runs the tests against a throwaway PostgreSQL server in a temporary directory: its own data,
# a private socket and no network port. The installed database is not used. Run as a normal user.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin=/usr/lib/postgresql/16/bin
d=$(mktemp -d /tmp/zelqa_test.XXXXXX)
trap '"$bin/pg_ctl" -D "$d/data" -m immediate stop >/dev/null 2>&1 || true; rm -rf "$d"' EXIT
"$bin/initdb" -D "$d/data" -A trust -U test >/dev/null
"$bin/pg_ctl" -D "$d/data" -l "$d/log" -o "-c listen_addresses='' -k $d -c shared_buffers=16MB" -w start >/dev/null
cd "$here"
TEST_DATABASE="host=$d user=test dbname=postgres application_name=zelqa_test" python3 -B -m unittest -v test_konto
