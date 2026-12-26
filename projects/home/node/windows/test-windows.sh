#!/usr/bin/env bash
set -euo pipefail

DIST="${1:?usage: test-windows.sh DIRECTORY}"
DIST="$(cd "$DIST" && pwd)"
HERE="$(cd "$(dirname "$0")" && pwd)"
[[ "${GITHUB_ACTIONS:-}" == "true" ]] || { echo "test: creates an account, so it runs only on a CI runner" >&2; exit 1; }

(cd "$DIST" && sha256sum -c SHA256SUMS)

WORK=/c/node-tests
OWNER_NAME="node owner"
OWNER_PASSWORD="Aa1!$(openssl rand -hex 5)"
export OWNER_NAME OWNER_PASSWORD
trap 'net user "$OWNER_NAME" //delete >/dev/null' EXIT

mkdir "$WORK" "$WORK/tests" "$WORK/programs" "$WORK/bundle"
tar -xzf "$DIST/checks.tar.gz" -C "$WORK/tests"
mv "$WORK/tests/fake-t3.exe" "$WORK/tests/hub-relay.exe" "$WORK/programs"
tar -xzf "$DIST/windows-node-bundle.tar.gz" -C "$WORK/bundle"
cmp "$DIST/windows-node.exe" "$WORK/bundle/bin/owner-node.exe"
for program in owner-node hub-guard t3-adapter; do
  "$WORK/bundle/bin/$program.exe" --version
done
mv "$WORK/bundle/bin/"*.exe "$WORK/programs"
"$HERE/test-setup-line.sh" "$WORK/programs/fake-t3.exe"

python3 - "$HERE/../components.json" > "$WORK/t3.txt" <<'PYTHON'
import json
import sys

t3 = json.load(open(sys.argv[1], encoding="utf-8"))["win32-x64"][0]
sys.stdout.reconfigure(newline="\n")
print(t3["sha256"], t3["url"])
PYTHON
read -r digest url < "$WORK/t3.txt"
curl -fsSL --retry 3 -o "$WORK/t3.zip" "$url"
echo "$digest  $WORK/t3.zip" | sha256sum -c

cp "$HERE/run-as-owner.ps1" "$WORK"
net user "$OWNER_NAME" "$OWNER_PASSWORD" //add >/dev/null
icacls "$(cygpath -w "$WORK")" //grant "$OWNER_NAME:(OI)(CI)RX" //t //q

powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$HERE/start-as-owner.ps1")" "$(cygpath -w "$WORK")"
