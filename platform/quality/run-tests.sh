#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
status=0

skip() {
  echo "SKIP: $*"
}

echo "== Python and JS units, platform tests, static gate =="
node platform/mise-tasks/lib/units-cli.mjs hermetic || status=1

echo "== Python: solutions/code-index =="
python3 -m unittest discover -s solutions/code-index -p 'test_*.py' -v || status=1

if command -v cargo >/dev/null 2>&1; then
  echo "== Deploy tooling: home-deploy (Rust) =="
  cargo build -p home-deploy || status=1
  cargo test -p home-deploy || status=1
  HOME_DEPLOY="$ROOT/target/debug/home-deploy"
  export HOME_DEPLOY
else
  skip "Cargo is not installed: deploy scripts fall back to bazel/installed home-deploy"
fi

echo "== Scheduler deployment: backup and deploy control =="
bash platform/mise-tasks/test/deploy-control.sh || status=1

if [[ -d projects/station/resources/quasar-connect-bot ]]; then
  echo "== Python: quasar-connect-bot (nested checkout) =="
  (cd projects/station/resources/quasar-connect-bot && python3 -m unittest discover -s tests -p 'test_*.py' -v) || status=1
else
  skip "quasar-connect-bot tests: projects/station/resources/quasar-connect-bot is not checked out"
fi

if [[ "$status" -ne 0 ]]; then
  echo "HERMETIC TESTS FAILED" >&2
  exit "$status"
fi
echo "ALL HERMETIC TESTS PASSED"
