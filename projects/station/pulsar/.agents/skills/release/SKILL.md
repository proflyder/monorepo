---
name: release
description: >-
  A pulsar release (a VERSION change, an OCI artifact in GHCR). Only on an explicit user request.
  Keywords: release, tag, version bump, VERSION, GHCR, publish, deploy, SHA256SUMS, release assets.
---

# Release

Only on an explicit user request. The contracts (OCI layer names, the version, updates from HA) are
`docs/development.md`, "CI and releases" and "Updates from HA"; the git rules are the root
`../../../docs/GIT.md`.

The monorepo publishes Pulsar releases: GitHub Releases and tags are forbidden. The station's update
source is `ghcr.io/proflyder/pulsar-firmware`.

## 1. Preconditions

- A branch `<type>/<name>` from a fresh `origin/develop`, a clean tree.
- The CI unit `pulsar` (`_native.yml`) green in the PR.

## 2. Checks

The `pre-publish-review` skill over the PR range.

## 3. Version

CI computes the version, do not edit it by hand: `projects/station/pulsar/VERSION` holds only the base
`vMAJOR.MINOR`, and the patch = the number of commits touching `projects/station/pulsar/**` in the
history of `HEAD^1` (`node platform/ci/version.mjs --unit pulsar`). There is no separate "bump the
version" commit: a merged Pulsar change is itself the release. `VERSION` is edited only on a
major.minor change.

## 4. PR and publish

1. An ordinary PR to `develop`; merge is a squash after a green `ci-ok`.
2. PR CI (`_native.yml`, `promote: false`) builds `aarch64` and `armhf` with the computed version,
   radio and `SHA256SUMS`, checks `--version` under qemu and does an `oras push` to
   `ghcr.io/proflyder/pulsar-firmware:tree-<hash>` with provenance and the
   `org.opencontainers.image.version` annotation. A push to `develop` runs `native-release`: it checks
   `tree-<hash>` and provenance, takes the version from the annotation and sets the tags `<version>`
   and `:latest` on the same digest; there is no rebuild. A broken release is rebuilt by hand
   (`deploy-services.yml`, the `pulsar` checkbox).
3. The version tag is immutable by content: re-publishing the same artifact is a no-op, different
   content under the same tag is an error. Do not overwrite an already published version, release the
   next one.

## 5. Monitoring

1. `gh run list --workflow deploy-home --branch develop --limit 1` and `gh run watch <id>`.
2. On a failure, `gh run view <id> --log-failed`, tell the user; do not edit the release silently.
3. Check the artifact: `oras manifest fetch ghcr.io/proflyder/pulsar-firmware:<version>` — layers
   `pulsar-aarch64.bin`, `pulsar-armhf.bin`, `SHA256SUMS`, `zigbee-*.ybl`; the
   `org.opencontainers.image.version` annotation.
4. Deploy to the station is the `deploy-station` job of the same workflow after approval in the
   `Station` Environment (only for firmware that already reads `pulsar-firmware`). Re-deploying an
   already published version is a `workflow_dispatch` deploy-home with `units=pulsar`.
