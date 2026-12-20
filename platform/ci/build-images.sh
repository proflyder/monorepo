#!/usr/bin/env bash
set -euo pipefail

REGISTRY="ghcr.io/proflyder"
RELEASE_TAG_RE='^[0-9]+\.[0-9]+\.[0-9]+$'
DIGEST_RE='^sha256:[0-9a-f]{64}$'

usage() {
  cat >&2 <<'EOF'
usage: build-images.sh --unit <id> --builder bazel --images "<a b>" \
  [--target-root <//pkg>] [--bazel-images <json>] \
  --push <true|false> [--tag <X.Y.Z>] [--pushed-file <path>]
EOF
  exit 2
}

unit=""
builder=""
images=""
target_root=""
bazel_images="{}"
push="false"
release_tag=""
pushed_file="${RUNNER_TEMP:-/tmp}/pushed.txt"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --unit) unit=${2:-}; shift 2 ;;
    --builder) builder=${2:-}; shift 2 ;;
    --images) images=${2:-}; shift 2 ;;
    --target-root) target_root=${2:-}; shift 2 ;;
    --bazel-images) bazel_images=${2:-}; shift 2 ;;
    --push) push=${2:-}; shift 2 ;;
    --tag) release_tag=${2:-}; shift 2 ;;
    --pushed-file) pushed_file=${2:-}; shift 2 ;;
    *) echo "unknown argument: $1" >&2; usage ;;
  esac
done

[[ -n "$unit" && -n "$images" ]] || usage
[[ "$builder" == "bazel" ]] || {
  echo "unknown image builder: '$builder'" >&2
  exit 2
}
case "$push" in
  true|false) ;;
  *) echo "--push must be true or false, got '$push'" >&2; exit 2 ;;
esac
if [[ "$push" == "true" ]]; then
  [[ "$release_tag" =~ $RELEASE_TAG_RE ]] || {
    echo "refusing to push without a release tag X.Y.Z: '$release_tag'" >&2
    exit 2
  }
fi

summary() {
  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    printf '%s\n' "$1" >> "$GITHUB_STEP_SUMMARY"
  fi
}

record() {
  printf '%s=%s\n' "$1" "$2" >> "$pushed_file"
}

mkdir -p "$(dirname "$pushed_file")"
: > "$pushed_file"

read -r -a image_list <<< "$images"

# The release image must be byte-identical to the built image. `push-image.sh`
# compares the digest the registry kept with the digest the build produced.
push_bazel_image() {
  local image=$1 target=$2 digest=$3 repo=$4
  platform/ci/push-image.sh bazel \
    --repository "$repo" \
    --target "$target" \
    --digest "$digest" \
    --tag "$release_tag"
  record "$image" "$digest"
  summary "- \`${image}\`: \`${repo}@${digest}\` (\`${release_tag}\`)"
}

build_bazel_image() {
  local image=$1 package=$2 target_root=$3
  local layout="bazel-bin/${package}/${image}_image"
  bazel build "${target_root}:${image}_image" \
    --platforms=//platform/bazel:linux_amd64
  local digest repo
  digest=$("$HOME_DEPLOY" oci digest "$layout")
  [[ "$digest" =~ $DIGEST_RE ]] || {
    echo "invalid digest for ${image}_image: '$digest'" >&2
    exit 1
  }
  repo="${REGISTRY}/${image}"
  if [[ "$push" == "true" ]]; then
    push_bazel_image "$image" "${target_root}:${image}_push" "$digest" "$repo"
  else
    summary "- \`${image}\`: \`${repo}@${digest}\`"
  fi
}

# Build the deploy CLI once in the same Bazel server; digest/push targets use it.
# Same platform as the unit checks and image targets: one analysis/server.
bazel build //platform/deploy-rs:home-deploy \
  --platforms=//platform/bazel:linux_amd64
HOME_DEPLOY="$PWD/bazel-bin/platform/deploy-rs/home-deploy"
[[ -x "$HOME_DEPLOY" ]] || {
  echo "missing $HOME_DEPLOY" >&2
  exit 1
}
export HOME_DEPLOY

image_root_of() {
  local image=$1 mapped
  mapped=$(printf '%s' "${bazel_images:-"{}"}" | jq -r --arg image "$image" '.[$image] // ""')
  printf '%s' "${mapped:-$target_root}"
}

for image in "${image_list[@]}"; do
  image_root=$(image_root_of "$image")
  if [[ "$image_root" != //* ]]; then
    echo "bazel unit '$unit' has no //package for ${image}: '$image_root'" >&2
    exit 2
  fi
  build_bazel_image "$image" "${image_root#//}" "$image_root"
done

# The deploy CLI image is a language-independent artifact: deploy-home extracts
# its binary and never compiles the tool on a deployment runner. Publish it for
# every affected deployable unit unless the unit already pushed it above.
if [[ "$push" == "true" ]]; then
  has_home_deploy=false
  for image in "${image_list[@]}"; do
    if [[ "$image" == "home-deploy" ]]; then
      has_home_deploy=true
    fi
  done
  if [[ "$has_home_deploy" == "false" ]]; then
    target_root="//projects/home/kubernetes/scheduler"
    package="${target_root#//}"
    bazel build "${target_root}:home-deploy_image" \
      --platforms=//platform/bazel:linux_amd64
    layout="bazel-bin/${package}/home-deploy_image"
    digest=$("$HOME_DEPLOY" oci digest "$layout")
    repo="${REGISTRY}/home-deploy"
    push_bazel_image home-deploy "${target_root}:home-deploy_push" "$digest" "$repo"
  else
    summary "- \`home-deploy\`: already built with the unit"
  fi
fi
