#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Installs Surfy on a Linux server with systemd, as root, from the folder this file is in.
# It only makes things of its own: /opt/surfy, /var/lib/surfy and surfy.service. It stops
# without changing anything if one of those names or the port is already someone else's.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
port=8088
dir=/opt/surfy
unit=/etc/systemd/system/surfy.service
mark='# Surfy from the tindr-os repository'

stop() {
    echo "surfy install: $1. Nothing was changed." >&2
    exit 1
}

[ "$(id -u)" = 0 ] || stop "must run as root"
command -v systemctl >/dev/null || stop "this server has no systemd"
if [ -e "$unit" ] && ! grep -qF "$mark" "$unit"; then
    stop "there is already another surfy.service"
fi
if [ -e "$dir" ] && [ ! -e "$dir/.surfy" ]; then
    stop "$dir exists and is not Surfy's"
fi
if ! systemctl is-active --quiet surfy && command -v ss >/dev/null &&
    ss -ltnH "sport = :$port" | grep -q .; then
    stop "port $port is in use"
fi

mkdir -p "$dir"
touch "$dir/.surfy"
# Beside and then renamed, so that a running program is never half written.
install -m 755 "$here/surfy" "$dir/surfy.new"
mv "$dir/surfy.new" "$dir/surfy"
# The list of sites is the owner's once it is there.
[ -e "$dir/sites.txt" ] || install -m 644 "$here/sites.txt" "$dir/sites.txt"

cat >"$unit" <<UNIT
$mark
[Unit]
Description=Surfy search
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=$dir/surfy $dir/sites.txt /var/lib/surfy/index.tsv 0.0.0.0:$port
DynamicUser=yes
StateDirectory=surfy
Restart=on-failure
RestartSec=10
# The server has other work: Surfy gets no more than this.
MemoryMax=1G
CPUQuota=50%
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes

[Install]
WantedBy=multi-user.target
UNIT

# Reads the unit files anew; no service is restarted by this.
systemctl daemon-reload
systemctl enable --quiet surfy
systemctl restart surfy
sleep 2
systemctl is-active --quiet surfy || { journalctl -u surfy -n 20 --no-pager; exit 1; }
echo "Surfy runs on port $port."
