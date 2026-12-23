#!/usr/bin/env bash
set -euo pipefail
expected="https://127.0.0.1:16443"
if [[ -z "${KUBECONFIG:-}" ]]; then
  echo "with-kube-tunnel: KUBECONFIG is required; use \`mise run kubectl\`" >&2
  exit 1
fi
if [[ ! -f "$KUBECONFIG" ]]; then
  echo "with-kube-tunnel: KUBECONFIG file does not exist: $KUBECONFIG" >&2
  exit 1
fi
read_config() { kubectl config view --minify --kubeconfig="$KUBECONFIG" -o jsonpath="$1" 2>/dev/null || true; }
server="$(read_config '{.clusters[0].cluster.server}')"
if [[ "$server" != "$expected" ]]; then
  echo "with-kube-tunnel: refusing kubeconfig server '${server:-<empty>}', expected $expected" >&2
  exit 1
fi
config="${SSH_CONFIG:-$HOME/.ssh/home-lab/config}"
[[ -f "$config" ]] || { echo "no $config: run \`mise run secrets:pull\`" >&2; exit 1; }

work="$(mktemp -d "${TMPDIR:-/tmp}/kube-tunnel.XXXXXX")"
socket="$work/ssh"
cleanup() {
  ssh -F "$config" -S "$socket" -O exit k3s >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

port="$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
cluster="$(read_config '{.clusters[0].name}')"
(umask 077 && kubectl config view --raw --minify --flatten --kubeconfig="$KUBECONFIG" >"$work/config")
kubectl config set-cluster "$cluster" --server="https://127.0.0.1:$port" --kubeconfig="$work/config" >/dev/null
ssh -F "$config" -f -N -M -S "$socket" -o ExitOnForwardFailure=yes \
  -L "127.0.0.1:$port:127.0.0.1:6443" k3s
KUBECONFIG="$work/config" "$@"
