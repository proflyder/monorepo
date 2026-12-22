#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

skip() {
  echo "SKIP: $*"
}

for suite in projects/home-assistant/ha-voice projects/home-assistant/deploy projects/home/proxmox projects/home/windows-pc solutions/code-index solutions/windows-logon-provider projects/home/kubernetes/openbao projects/home/kubernetes/vaultwarden platform/workstation projects/station/scripts projects/station/tools/voice-recorder projects/station/tools/wakeword-personalize projects/station/pulsar/tools; do
  echo "== Python: $suite =="
  python3 -m unittest discover -s "$suite" -p 'test_*.py' -v
done

if command -v node >/dev/null 2>&1; then
  echo "== Node: platform/ci and platform/quality =="
  node --test platform/ci/*.test.mjs platform/quality/*.test.mjs
else
  skip "Node.js is not installed: platform CI/quality tests need node --test"
fi

echo "== Python: platform/quality static gate =="
python3 -m unittest discover -s platform/quality -p 'test_static.py' -v

if command -v node >/dev/null 2>&1; then
  echo "== JS: solutions/heartbeat =="
  node --test solutions/heartbeat/src/*.test.js
else
  skip "Node.js is not installed: solutions/heartbeat tests need node --test"
fi

if command -v cargo >/dev/null 2>&1; then
  echo "== Deploy tooling: home-deploy (Rust) =="
  cargo build -p home-deploy
  cargo test -p home-deploy
  HOME_DEPLOY="$ROOT/target/debug/home-deploy"
  export HOME_DEPLOY
else
  skip "Cargo is not installed: deploy scripts fall back to bazel/installed home-deploy"
fi

echo "== Scheduler deployment: deploy control =="
bash projects/home/kubernetes/scheduler/test_deploy_control.sh

if [[ -d projects/station/resources/quasar-connect-bot ]]; then
  echo "== Python: quasar-connect-bot (nested checkout) =="
  (cd projects/station/resources/quasar-connect-bot && python3 -m unittest discover -s tests -p 'test_*.py' -v)
else
  skip "quasar-connect-bot tests: projects/station/resources/quasar-connect-bot is not checked out"
fi

echo "ALL HERMETIC TESTS PASSED"
