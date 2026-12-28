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
chmod 0755 "$work"/bin/*
codesign --verify --strict --verbose "$work"/bin/*
for program in mac-node hub-guard t3-adapter; do
  "$work/bin/$program" --version
done
"$work/bin/mac-node" plan --config mac-node.example.json >/dev/null
[[ "$("$work/bin/mac-node" downloads --bundle "$bundle")" == "t3 https://"* ]]
mkdir "$work/checks"
tar -xzf "$DIST/checks.tar.gz" -C "$work/checks"
FAKE_T3_BIN="$work/checks/fake-t3" HUB_RELAY_BIN="$work/checks/hub-relay" OWNER_NODE_BIN="$work/bin/mac-node" \
  HUB_GUARD_BIN="$work/bin/hub-guard" T3_ADAPTER_BIN="$work/bin/t3-adapter" \
  NODE_LAUNCHER_BIN="$work/bin/node-launcher" "$work/checks/owner_node_tests"
"$work/checks/thread-backup-unit_tests"
python3 -m unittest discover -s . -p 'test_mac_*.py' -v
