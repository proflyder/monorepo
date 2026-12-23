# CI1. CI, build and platform

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. "Ran" in Evidence means the code was executed locally; no Bazel build, workflow run or live system was used.

## CI1-04. The Pulsar publish script cannot replace a version tag

- P2, bug, size S
- Where: `projects/station/pulsar/publish-oci.sh:119`, `projects/station/pulsar/publish-oci.sh:139`
- Problem: `deploy-services.yml` rebuilds a native unit under its released version and passes `--replace`, but this script honours `--replace` only for `--tag`, not for `--version`. A Pulsar rebuild therefore stops with "already exists". This breaks the recovery path of decision 61.
- Fix: S. Honour `--replace` for version tags. The change is under the Pulsar paths, so its merge is a Pulsar release.

## CI1-07. The no-comments check stops reading a file after a here-string or an indented YAML heredoc

- P2, bug, size S
- Where: `platform/quality/no_comments.mjs:533`, `platform/quality/no_comments.mjs:597`, `platform/quality/no_comments.mjs:760`
- Problem: `<<< "$x"` is consumed one character at a time, so the lexer then sees `<< "$x"` as a heredoc with the tag `$x` and swallows the rest of the file. In YAML `run:` blocks indentation is replaced by spaces, so an `<<EOF` terminator never matches. Comments after either construct pass pre-commit, pre-push and `ci-ok`.
- Fix: S. Skip `<<<` as one token, strip the block indentation before matching terminators, add both cases to the tests, then remove the comments that appear.

## CI1-13. The repository cache for Android is not refreshed by merges

- P3, performance, size S
- Where: `.github/workflows/_deploy-home.yml:58`, `.github/workflows/_android.yml:269`
- Problem: `warm-android` restores `bazel-repo-android-*` but never saves it. Only a manual run on `develop` does. After a change to `MODULE.bazel.lock` or `maven_install.json` every Android job downloads the difference again until someone starts such a run. `warm-rust` saves its cache.
- Fix: S. Add the same save and prune steps to `warm-android`.

## CI1-14. Release reports leave out some failures

- P3, bug, size S
- Where: `.github/workflows/_native.yml:139`, `.github/workflows/_native.yml:397`
- Problem: The test step is `continue-on-error` and the report step has no `if: always()`. When the build fails too, the report is skipped and the failed test shows as a passed step.
- Fix: S. Add `if: always()` on both report steps.

## CI1-15. The fast path of `pr:merge` ignores several global inputs

- P3, design, size S
- Where: `platform/ci/safe-merge.mjs:21`, `platform/ci/units.mjs` (invalidations)
- Problem: `CI_GLOBAL_PATHS` decides whether `develop` moved in a way that needs a new CI run, but it is a second list. It lacks `Cargo.toml`, `crate-universe.lock`, `rust-toolchain.toml`, `mise.lock`, `BUILD.bazel`, `requirements-test.txt` and `platform/mise-tasks/**`. A PR can merge on an old green run after a toolchain bump landed in `develop`.
- Fix: S. Derive the list from the `units.mjs` invalidations.

## CI1-16. One failed `gh` call ends a long merge wait

- P3, bug, size S
- Where: `platform/ci/safe-merge.mjs:451`, `platform/ci/safe-merge.mjs:1113`
- Problem: `waitForCi` polls for up to 90 minutes, and any single network error or 5xx from `gh` throws and ends the wait. In queue mode the PR is marked as skipped, although CI is still running.
- Fix: S. Tolerate a few consecutive read failures inside the polling loops.

## CI1-17. A second `mise run kubectl` dies when the first one finishes

- P3, bug, size S
- Where: `platform/workstation/with-kube-tunnel.sh:21`
- Problem: If port 16443 is already open, the script reuses the tunnel without owning it. The process that opened it closes it on exit. A long `kubectl logs -f` or `helm` started while a short command runs loses its connection when the short command ends.
- Fix: S. Use a free local port per call with a matching `--server`, or an SSH ControlMaster with `ControlPersist` that no caller closes.

## CI1-18. `sign-release.sh --help` prints source code

- P3, bug, size S
- Where: `platform/android/sign-release.sh:5`
- Problem: `usage` prints lines 2 to 27 of the file, where the header comment used to be. After the comments were removed it prints the script body, also on wrong arguments, and never names the two arguments or the required variables. The same pattern is in eight scripts outside this scope, for example `projects/mobile/android/distribute.sh:33` and `projects/home/kubernetes/openbao/deploy.sh:15`.
- Fix: S. Print a heredoc in each script.
- Also reported as: AND1-18, AND5-19

## CI1-19. `mise run coverage` crashes without a private nested checkout and prints fixed results

- P3, bug, size S
- Where: `platform/quality/report_coverage.py:37`, `platform/quality/report_coverage.py:151`, `platform/quality/coverage.sh:11`
- Problem: The script reads `projects/station/resources/quasar-connect-bot/tests/test_pairing.py` unconditionally. That directory is not in Git, so a clean clone or worktree gets an error after the full test run; `run-tests.sh` skips the same suite when it is absent. The report also contains E2E results as constants ("3/3 passed", dated 2026-10-26) and percentages that are assigned weights, not measurements.
- Fix: S. Guard the read and drop the fixed results. Deleting the task is reasonable if nobody reads the report.

## CI1-20. `home-deploy` is built and pushed to the same tag by every image job

- P3, design, size S
- Where: `platform/ci/build-images.sh:125`, `platform/ci/affected.mjs:2309`, `platform/ci/units.mjs:195`
- Problem: Each job of the `images` matrix also builds `home-deploy` and pushes it to the same `1.0.<N>` tag. A merge that affects ten units does that ten times in parallel. The reason in the script, that deployment extracts the binary, no longer applies, because Flux does the deploy.
- Fix: S. Publish it only from the `scheduler` unit, which already owns it, and make sure `platform/deploy-rs/**` selects that unit.

## CI1-21. Token rotation compares a local-time stamp with a UTC one as text

- P3, bug, size S
- Where: `platform/workstation/app_tokens.py:291`, `platform/workstation/app_tokens.py:395`
- Problem: `kubectl rollout restart` writes `restartedAt` in the local time zone with an offset, while `utc_now` gives `...Z`, and the two are compared as strings. West of UTC a correct restart looks older than the rotation, so `--rotate-service` fails at `verify` and leaves the previous token accepted. East of UTC the check passes even for a restart made hours earlier.
- Evidence: plausible. The comparison is confirmed by reading; the format written by `kubectl` is from knowledge of its source and was not checked on the pinned version.
- Fix: S. Parse both values into aware datetimes.

## CI1-22. VPN steps are copied between two workflows

- P3, workaround, size M
- Where: `.github/workflows/_android-release.yml:75`, `.github/workflows/_android-release.yml:180`, `.github/workflows/_cleanup.yml:65`, `.github/workflows/_cleanup.yml:156`
- Problem: Installing the client, writing credentials, connecting and disconnecting are repeated, and `_android-release.yml` contains the teardown twice. AGENTS.md puts shared steps in `.github/actions/<name>/`. The teardown first kills by pid file, but `openconnect` writes that file only with `--background`, which is not used, so `sudo pkill -f` does the work.
- Evidence: confirmed for the duplication; plausible for the pid file, which needs a check against the installed `openconnect` version.
- Fix: M. Make one composite action for connect and one for disconnect.

## CI1-23. Leftovers of removed mechanisms in the CI code

- P3, dead-code, size M
- Where: `platform/ci/affected.mjs:1807`, `platform/ci/affected.mjs:174`, `platform/ci/affected.mjs:2281`, `platform/ci/push-image.sh:75`, `platform/ci/ghcr_cleanup.mjs:29`, `platform/mise-tasks/lib/ops.mjs:319`
- Problem: Nothing uses the following: `depends_on` and `expandDependsOn` (no unit sets it); the `native.toolchain` fields; the `publish_tags` matrix field (no workflow reads it); the `docker` mode of `push-image.sh`; the empty `EXCLUDED_PACKAGES` and `PROTECTED_DIGESTS`; the rollback kinds `deploy-state` and `helm`, so the execution branch of `mise run rollback` cannot be reached. Tests and validation keep all of this alive.
- Fix: M. Delete the fields, branches and their tests.

## CI1-24. Outdated text about pins, promotion and Go

- P3, docs, size S
- Where: `docs/GIT.md:24`, `docs/GIT.md:66`, `platform/README.md:4`, `platform/mise-tasks/test.sh:2`, `platform/mise-tasks/build.sh:2`, `platform/deploy/resolve.sh:43`, `platform/mise-tasks/lib/ops.mjs:207`, `platform/mise-tasks/lib/ops.mjs:540`, `.github/workflows/deploy-services.yml:11`
- Problem: `GIT.md` says `deploy-home` pins digests and "fails closed" on an unseen tree; since decision 79 it publishes versioned images and Flux pins them, so an unseen tree is released. The platform README lists promotion and pins. Task descriptions mention Go. `ops.mjs` says it dispatches `deploy-home` when it starts `deploy-now`, and its usage lists a `--mode` flag that is rejected. The `scheduler` checkbox claims to include ha-bridge images but selects only `scheduler`.
- Fix: S. Correct the texts. The `GIT.md` one matters most, because it promises a protection that is gone.

## CI1-25. Two mise versions are pinned across the workflows

- P3, design, size S
- Where: `.github/workflows/_ci.yml:212`, `.github/workflows/_deploy-home.yml:32`, `.github/workflows/_quality.yml:41`, `.github/workflows/_android.yml:91`
- Problem: Six places pin 2026.11.3 and five pin 2026.11.4. A tool can resolve differently between jobs of one run, and every update has to touch eleven lines.
- Fix: S. Wrap `mise-action` in a composite action that holds the version.

## CI1-26. GHCR cleanup may delete provenance of images that are kept

- P3, bug, size S
- Where: `platform/ci/ghcr_cleanup.mjs:303`
- Problem: Untagged versions older than the window are deleted. Attestations pushed with `push-to-registry` are stored as an untagged manifest behind a `sha256-...` index tag. If the script does not follow that index, the provenance of a kept image disappears from the registry after a week.
- Evidence: plausible. The deletion rule is confirmed by reading; missing are a look at the real package listing and a check of whether any consumer reads the bundle from the registry instead of the GitHub API.
- Fix: S. Run the cleanup in dry-run mode and check the ids against the index; protect children of kept indexes if they are listed.
