# platform

- `bazel/`: toolchains, platforms, CI downloader config ([README](bazel/README.md)).
- `ci/`: unit map `units.mjs`, routing, the `ci-ok` gate, versions,
  image builds, GHCR/Firebase cleanup, `safe-merge.mjs`.
- `quality/`: repository audit, static checks, the no-comments rule
  ([README](quality/README.md)).
- `deploy-rs/`: the `home-deploy` CLI ([README](deploy-rs/README.md));
  `deploy/`: `resolve.sh` and shared manifests ([README](deploy/README.md)).
- `android/`: Bazel rules, lint, detekt, signing and Android build tools.
- `mise-tasks/`: code behind `mise run ...`; `ops/`: backup registry;
  `workstation/`: workstation access to OpenBao.

CI and workflow rules: [`docs/TESTING.md`](../docs/TESTING.md); Git:
[`docs/GIT.md`](../docs/GIT.md).

## Code notes

- `android/BUILD.bazel`: the Firebase config is not committed. Without the
  gitignored symlink the app still builds and Firebase stays uninitialised.
  Without `--android_platforms` native libraries (libwebrtc) build for the host
  CPU and the APK will not install on a phone; `apk_abi_test` catches that.
- `android/apk_manifest_test.sh`: a library manifest is merged only if the
  library sets `exports_manifest`.
- `android/sign-release.sh`: the expected signer is mandatory; a missing one is
  an error, not a warning.
- `ci/affected.mjs`: invalidations with `deploy: false` rerun checks but not the
  deploy; Markdown inside an app tree does not publish an APK.
- `ci/check_units.mjs`: at most four images per unit, matching the number of
  static attestation steps in `_unit-publish.yml`.
- `ci/check_units.mjs` (`publishPermissionProblems`): PR workflows never reach
  `packages`/`attestations: write`; publish jobs run under
  `github.ref == 'refs/heads/develop'`.
- `ci/fad_cleanup.mjs`: every release with the maximum `createTime` counts as
  newest, so an upload race does not delete one of two fresh builds.
- `ci/safe-merge.mjs`: a compare response without a `files` array proves
  nothing and is not read as "no changes". After `update-branch` the compare
  API can return the old `behind_by` for a few seconds.
- `mise-tasks/test/bazel.sh`: `//...` includes Android targets, so it passes
  `--config=android`.
- `workstation/run.sh`: the interpreter comes from `mise which`, so asdf/pyenv
  shims earlier in `PATH` cannot replace `python3`.
- `workstation/with-kube-tunnel.sh`: the K3s API is closed to the LAN, so the
  command runs inside its own SSH tunnel. Each call takes a free local port and
  a private copy of the kubeconfig that points at it, so parallel calls do not
  close each other's connection.
- `workstation/bin/vault`: fnox calls `vault`; `bao` is compatible for the KV
  operations it uses.
