#!/usr/bin/env bash
set -euo pipefail

[[ $# -eq 4 ]] || { echo "usage: setup-line.sh VERSION PROGRAM_SHA256 BUNDLE_SHA256 NODE" >&2; exit 2; }
[[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$2$3" =~ ^[0-9a-f]{128}$ && "$4" =~ ^[a-z0-9-]{1,40}$ ]] ||
  { echo "setup-line: a value has a wrong form" >&2; exit 2; }

sed -e 's/^ *//' -e "s/@VERSION@/$1/" -e "s/@PROGRAM@/$2/g" -e "s/@BUNDLE@/$3/" -e "s/@NODE@/$4/" \
  "$(dirname "$0")/setup-line.ps1" | tr -d '\r' | paste -sd ' ' -
