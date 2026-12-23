#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "usage: push-image.sh --repository <repo> --target <//pkg:image_push> --digest <sha256:...> --tag <X.Y.Z>" >&2
  exit 2
}

repository=""
target=""
digest=""
tag=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --repository) repository=${2:-}; shift 2 ;;
    --target) target=${2:-}; shift 2 ;;
    --digest) digest=${2:-}; shift 2 ;;
    --tag) tag=${2:-}; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

[[ "$tag" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
  echo "refusing to push without a release tag X.Y.Z: '$tag'" >&2
  exit 2
}
[[ -n "$repository" && -n "$target" && -n "$digest" ]] || usage
[[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || {
  echo "invalid built digest: '$digest'" >&2
  exit 2
}

if [[ -n "${BAZELISK:-}" ]]; then
  bin=$BAZELISK
else
  bin=$(command -v bazel || true)
fi
[[ -n "$bin" ]] || { echo "bazel/bazelisk not found; set BAZELISK" >&2; exit 1; }
out=$("$bin" run "$target" \
  --platforms=//platform/bazel:linux_amd64 \
  -- --repository "$repository" --tag "$tag" 2>&1) || {
  printf '%s\n' "$out" >&2
  echo "pushing ${repository}:${tag} failed" >&2
  exit 1
}
pushed=$(printf '%s\n' "$out" | grep -oE 'sha256:[0-9a-f]{64}' | tail -1 || true)
[[ -n "$pushed" ]] || {
  printf '%s\n' "$out" >&2
  echo "could not read the pushed digest for ${repository}:${tag}" >&2
  exit 1
}
[[ "$pushed" == "$digest" ]] || {
  echo "pushed digest $pushed for ${repository}:${tag} does not match the built digest ${digest}" >&2
  exit 1
}
