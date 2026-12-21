#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Builds the C app template with the ZELQA SDK.
# Usage: templates/app/build.sh [x86_64|aarch64] [OUTPUT]
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
ARCH="x86_64"
case "${1:-x86_64}" in
    x86|x86_64|amd64) ARCH="x86_64" ;;
    arm64|aarch64) ARCH="aarch64" ;;
    *) echo "usage: $0 [x86_64|aarch64] [OUTPUT]" >&2; exit 2 ;;
esac
OUT="${2:-$HERE/build/sdk-app-$ARCH.elf}"
mkdir -p "$(dirname "$OUT")"
"$ROOT/sdk/zelqa-cc" --arch "$ARCH" -o "$OUT" "$HERE/main.c"
echo "built $OUT"
