#!/usr/bin/env bash
set -euo pipefail

DIST="${1:?usage: test-macos.sh DIRECTORY}"
DIST="$(cd "$DIST" && pwd)"
cd "$(dirname "$0")"

(cd "$DIST" && shasum -a 256 -c SHA256SUMS)
codesign --verify --verbose "$DIST/code-index-darwin-arm64"
CODE_INDEX_DIST="$DIST" python3 -m unittest discover -s . -p 'test_*.py' -v
