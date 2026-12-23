#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

BAZEL="${BAZELISK:-$(type -P bazel || type -P bazelisk || true)}"
[[ -n "$BAZEL" ]] || { echo "run-tests: bazel not found, run \`mise install\` or set BAZELISK" >&2; exit 1; }

status=0

echo "== install.sh and publish-oci.sh =="
python3 -m unittest discover -s . -p 'test_*.py' || status=1

if [[ "$(uname -sm)" == "Linux x86_64" ]]; then
  echo "== command-line tests against the static release binary =="
  "$BAZEL" test --test_output=all "--define=code_index_version=${RELEASE_VERSION:-0.0.0-test}" \
    //solutions/code-index/crates/code-index:release_cli_tests || status=1
fi

exit "$status"
