#!/usr/bin/env bash
set -euo pipefail

NS=home-assistant
FLUX_NS=flux-system
KUSTOMIZATION=kustomization.kustomize.toolkit.fluxcd.io/app-ha-executors
KUBECTL=${KUBECTL:-kubectl}
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
OUT=${1:-"$ROOT/local-data/local/backups/scheduler/$(date +%Y%m%d-%H%M%S)"}
HELPER=scheduler-backup-helper
WRITERS=(scheduler ha-bridge ha-scenario)

REPLICAS=()
SUSPENDED=false
SCALED=false
HELPER_CREATED=false

set_suspend() {
  $KUBECTL -n "$FLUX_NS" patch "$KUSTOMIZATION" --field-manager=flux --type=merge \
    -p "{\"spec\":{\"suspend\":$1}}"
}

restore() {
  local failed=0 i
  if $HELPER_CREATED; then
    $KUBECTL -n "$NS" delete pod "$HELPER" --ignore-not-found >/dev/null || failed=1
    HELPER_CREATED=false
  fi
  if $SCALED; then
    for i in "${!WRITERS[@]}"; do
      $KUBECTL -n "$NS" scale "deployment/${WRITERS[$i]}" --replicas="${REPLICAS[$i]}" || failed=1
    done
    SCALED=false
  fi
  if $SUSPENDED; then
    set_suspend false || failed=1
    SUSPENDED=false
  fi
  return $failed
}

cleanup() {
  local code=$?
  trap - EXIT INT TERM
  set +e
  if ! restore; then
    echo "could not restore the writers or Flux; check $NS and $KUSTOMIZATION by hand" >&2
    [[ $code != 0 ]] || code=1
  fi
  exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

for writer in "${WRITERS[@]}"; do
  count=$($KUBECTL -n "$NS" get "deployment/$writer" -o jsonpath='{.spec.replicas}')
  [[ "$count" =~ ^[0-9]+$ ]] || { echo "cannot read the replica count of $writer" >&2; exit 1; }
  REPLICAS+=("$count")
  echo "== $writer: $count replicas"
done
was_suspended=$($KUBECTL -n "$FLUX_NS" get "$KUSTOMIZATION" -o jsonpath='{.spec.suspend}')

mkdir -p "$OUT"
chmod 700 "$OUT"

echo "== quiescing writers"
if [[ "$was_suspended" != true ]]; then
  SUSPENDED=true
  set_suspend true
fi
SCALED=true
for writer in "${WRITERS[@]}"; do
  $KUBECTL -n "$NS" scale "deployment/$writer" --replicas=0
done

for writer in "${WRITERS[@]}"; do
  if ! $KUBECTL -n "$NS" wait --for=delete pod -l "app.kubernetes.io/name=$writer" --timeout=120s; then
    echo "writer $writer did not stop; refusing to copy its data" >&2
    exit 1
  fi
  if [[ -n "$($KUBECTL -n "$NS" get pods -l "app.kubernetes.io/name=$writer" -o name)" ]]; then
    echo "writer $writer still has pods; refusing to copy its data" >&2
    exit 1
  fi
done

echo "== mounting volumes read-only"
HELPER_CREATED=true
cat <<YAML | $KUBECTL apply -f -
apiVersion: v1
kind: Pod
metadata:
  name: $HELPER
  namespace: $NS
spec:
  restartPolicy: Never
  securityContext:
    runAsNonRoot: true
    runAsUser: 65534
    runAsGroup: 65534
    fsGroup: 65534
  containers:
    - name: copy
      image: busybox@sha256:fd7dc98638c8e305f4dc34e979f1c0fdfdcaeb0fbf8fcff77ae834b6da3d7e6e
      command: ["sh", "-c", "sleep 600"]
      securityContext:
        allowPrivilegeEscalation: false
        readOnlyRootFilesystem: true
        capabilities:
          drop: ["ALL"]
      volumeMounts:
        - {name: scheduler-data, mountPath: /scheduler-data, readOnly: true}
        - {name: bridge-data, mountPath: /bridge-data, readOnly: true}
        - {name: scenario-data, mountPath: /scenario-data, readOnly: true}
  volumes:
    - name: scheduler-data
      persistentVolumeClaim: {claimName: scheduler-data}
    - name: bridge-data
      persistentVolumeClaim: {claimName: ha-bridge-data}
    - name: scenario-data
      persistentVolumeClaim: {claimName: ha-scenario-data}
YAML
$KUBECTL -n "$NS" wait --for=condition=Ready "pod/$HELPER" --timeout=120s

echo "== copying state"
for volume in scheduler-data bridge-data scenario-data; do
  $KUBECTL -n "$NS" cp "$HELPER:/$volume" "$OUT/$volume"
done
( cd "$OUT" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 shasum -a 256 > SHA256SUMS )
cat "$OUT/SHA256SUMS"

echo "== restoring writers"
restore || { echo "could not restore the writers or Flux; check them by hand" >&2; exit 1; }
if [[ "${REPLICAS[0]}" != 0 ]]; then
  $KUBECTL -n "$NS" rollout status deployment/scheduler --timeout=180s
fi

echo "backup written to $OUT"
