#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

cat > "$TMP/kubectl" <<'STUB'
#!/usr/bin/env bash
echo "$*" >> "$CALL_LOG"
case "$*" in
  *"get deployment/ha-scenario"*) printf 1 ;;
  *"get deployment/ha-bridge"*) printf 0 ;;
  *"get deployment/scheduler"*) printf 1 ;;
  *"get kustomization"*) printf '%s' "${MOCK_SUSPENDED:-}" ;;
  *"get pods"*"name=ha-scenario"*) printf '%s' "${MOCK_STUCK_POD:-}" ;;
  *"apply -f -"*) cat > "$POD_FILE" ;;
  *" cp "*) mkdir -p "${@: -1}"; echo data > "${@: -1}/file" ;;
esac
STUB
chmod +x "$TMP/kubectl"
export KUBECTL="$TMP/kubectl" POD_FILE="$TMP/pod.yaml"

fail() { echo "FAIL: $1" >&2; exit 1; }
line() { grep -nF -- "$1" "$CALL_LOG" | tail -1 | cut -d: -f1; }
before() {
  local first second
  first=$(line "$1"); second=$(line "$2")
  [[ -n "$first" && -n "$second" && "$first" -lt "$second" ]] || fail "'$1' must run before '$2'"
}

export CALL_LOG="$TMP/ok.log"
"$DIR/backup.sh" "$TMP/out" >/dev/null
before '"suspend":true' 'scale deployment/scheduler --replicas=0'
before 'scale deployment/ha-scenario --replicas=0' 'cp scheduler-backup-helper:/scenario-data'
before 'cp scheduler-backup-helper:/scenario-data' 'scale deployment/ha-scenario --replicas=1'
before 'scale deployment/ha-scenario --replicas=1' '"suspend":false'
grep -q 'scale deployment/ha-bridge --replicas=1' "$CALL_LOG" && fail "a stopped bridge was started"
grep -q 'claimName: ha-scenario-data' "$POD_FILE" || fail "the scenario ledger is not mounted"
( cd "$TMP/out" && shasum -a 256 -c SHA256SUMS >/dev/null ) || fail "checksums"
[[ "$(wc -l < "$TMP/out/SHA256SUMS")" -eq 3 ]] || fail "three volumes expected"

export CALL_LOG="$TMP/suspended.log"
MOCK_SUSPENDED=true "$DIR/backup.sh" "$TMP/out2" >/dev/null
grep -q '"suspend"' "$CALL_LOG" && fail "an operator's suspend was changed"

export CALL_LOG="$TMP/stuck.log"
if MOCK_STUCK_POD=pod/ha-scenario-0 "$DIR/backup.sh" "$TMP/out3" >/dev/null 2>&1; then
  fail "a running writer must stop the backup"
fi
grep -q ' cp ' "$CALL_LOG" && fail "copied while a writer was running"
before 'scale deployment/scheduler --replicas=1' '"suspend":false'

grep -q 'local-data/local/backups/scheduler/' "$DIR/backup.sh" || fail "default directory"
echo "backup tests passed"
