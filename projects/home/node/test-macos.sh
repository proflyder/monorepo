#!/usr/bin/env bash
set -euo pipefail

DIST="${1:?usage: test-macos.sh DIRECTORY}"
DIST="$(cd "$DIST" && pwd)"
cd "$(dirname "$0")"

work="$(mktemp -d "${TMPDIR:-/tmp}/mac-node-bundle.XXXXXX")"
trap 'rm -rf "$work"' EXIT

(cd "$DIST" && shasum -a 256 -c SHA256SUMS)
bundle="$work/mac-node-bundle-0.0.0.tar.gz"
cp "$DIST/mac-node-bundle.tar.gz" "$bundle"
cp "$DIST/mac-node" "$work/mac-node"
tar -xzf "$bundle" -C "$work"
cmp "$work/mac-node" "$work/bin/mac-node"
for program in mac-node hub-guard t3-adapter; do
  chmod 0755 "$work/bin/$program"
  codesign --verify --strict --verbose "$work/bin/$program"
  "$work/bin/$program" --version
done
mkdir "$work/state"
chmod 0700 "$work/state"
"$work/bin/hub-guard" init --state-dir "$work/state"
"$work/bin/mac-node" plan --config mac-node.example.json >/dev/null
[[ "$("$work/bin/mac-node" downloads --bundle "$bundle")" == "t3 https://"* ]]
python3 -m unittest discover -s . -p 'test_mac_*.py' -v
