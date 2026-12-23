#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
# shellcheck source=platform/deploy/resolve.sh
source "$ROOT/platform/deploy/resolve.sh"
usage() {
  cat <<'EOF'
Usage: apply-runtime.sh [--bootstrap]

Applies the storage (PV/PVC) of the runtime chart. HelmRelease/runtime in Flux
owns the workloads. Needs KUBECONFIG, RUNTIME_PRIVATE_VALUES and
HEALTH_EXPORTER_IMAGE.

  --bootstrap  also install the release with Helm, for a cluster without Flux
  -h, --help   show this text
EOF
}

BOOTSTRAP=0
for arg in "$@"; do
  case "$arg" in
    --bootstrap) BOOTSTRAP=1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $arg" >&2; usage >&2; exit 2 ;;
  esac
done

: "${KUBECONFIG:?Set KUBECONFIG to a private admin kubeconfig}"
: "${RUNTIME_PRIVATE_VALUES:?Set RUNTIME_PRIVATE_VALUES to the private runtime values}"
: "${HEALTH_EXPORTER_IMAGE:?Set HEALTH_EXPORTER_IMAGE to the digest-pinned ghcr.io/proflyder/health-exporter image}"
KUBECTL=${KUBECTL:-kubectl}

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
chmod 700 "$TMP"

helm template runtime "$ROOT/projects/home-assistant/deploy/chart" \
  -n home-assistant -f "$RUNTIME_PRIVATE_VALUES" > "$TMP/render.yaml"

home_deploy runtime split \
  --render "$TMP/render.yaml" \
  --private "$RUNTIME_PRIVATE_VALUES" \
  --storage-out "$TMP/storage.yaml" \
  --values-out "$TMP/values.yaml" \
  --health-exporter-image "$HEALTH_EXPORTER_IMAGE" >/dev/null
chmod 600 "$TMP/storage.yaml" "$TMP/values.yaml"

if [[ -s "$TMP/storage.yaml" ]]; then
  "$KUBECTL" -n home-assistant apply -f "$TMP/storage.yaml"
fi

if [[ "$BOOTSTRAP" == 0 ]]; then
  echo "runtime storage applied; Flux owns the workloads (HelmRelease/runtime)"
  exit 0
fi

helm upgrade --install runtime "$ROOT/projects/home-assistant/deploy/chart" \
  -n home-assistant -f "$TMP/values.yaml" --wait --timeout 8m
