#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
# shellcheck source=platform/deploy/resolve.sh
source "$ROOT/platform/deploy/resolve.sh"

usage() {
  cat <<'EOF'
usage: deploy.sh [--skip-secrets]

Waits for the External Secrets Operator and ClusterSecretStore/openbao, then
applies the application ExternalSecrets and waits until they are Ready.

  --skip-secrets  only check the operator and the store

KUBECONFIG must point at a private admin kubeconfig.
EOF
}

APPLY_SECRETS=1
for arg in "$@"; do
  case "$arg" in
    --skip-secrets) APPLY_SECRETS=0 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

: "${KUBECONFIG:?Set KUBECONFIG to a private admin kubeconfig}"
command -v kubectl >/dev/null || { echo "kubectl is required" >&2; exit 1; }

kubectl get crd externalsecrets.external-secrets.io >/dev/null
kubectl -n external-secrets rollout status deployment/external-secrets --timeout=180s
kubectl wait --for=condition=Ready clustersecretstore/openbao --timeout=120s

if [[ "$APPLY_SECRETS" == 0 ]]; then
  echo "External Secrets Operator is Ready; skipped application ExternalSecrets"
  exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
chmod 700 "$TMP"

manifests=(
  "$ROOT/projects/home/kubernetes/scheduler/manifests/external-secrets.yaml"
  "$ROOT/projects/home/kubernetes/currency-bot/manifests/external-secrets.yaml"
  "$ROOT/projects/home/kubernetes/mcp-gateway/manifests/external-secrets.yaml"
  "$ROOT/projects/home/kubernetes/secrets-gateway/manifests/external-secrets.yaml"
  "$ROOT/projects/home/kubernetes/wakegrant/manifests/external-secrets.yaml"
)
for manifest in "${manifests[@]}"; do
  kubectl apply -f "$manifest"
done

home_deploy eso names --out "$TMP/names" "${manifests[@]}" >/dev/null
while IFS= read -r item; do
  [[ -n "$item" ]] || continue
  ns=${item%%/*}
  name=${item##*/}
  kubectl -n "$ns" wait --for=condition=Ready "externalsecret/$name" --timeout=120s
done < "$TMP/names"

echo "Application ExternalSecrets are Ready; ESO itself is managed by Flux"
