#!/usr/bin/env bash
#MISE description="Mocked-kubectl scheduler backup and deploy-control regression (no Bazel build needed)"
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$ROOT"
bash projects/home/kubernetes/scheduler/test_backup.sh
exec bash projects/home/kubernetes/scheduler/test_deploy_control.sh
