#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
source "$ROOT/projects/home/node/workstation.sh"
NODE=pc

usage() {
  cat <<'TEXT'
usage: windows-command.sh [--version X.Y.Z] [--node NAME]

Checks a release and prints the line that installs or updates the node on a Windows PC.

  --version    the newest release when not given
  --node       name of the PC in the hub, "pc" when not given; counts only for the first install
TEXT
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --node) NODE="${2:?--node needs a value}"; shift 2 ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done

need oras gh python3
need_github
make_work_folder
fetch_release windows-node-bundle windows-node.exe
step "paste this line into an ordinary PowerShell window on the PC"
"$ROOT/projects/home/node/windows/setup-line.sh" "$VERSION" "$(sha256 "$PROGRAM")" "$(sha256 "$BUNDLE")" "$NODE"
