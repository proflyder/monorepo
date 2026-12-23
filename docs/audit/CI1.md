# CI1. CI, build and platform

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. "Ran" in Evidence means the code was executed locally; no Bazel build, workflow run or live system was used.

## CI1-04. The Pulsar publish script cannot replace a version tag

- P2, bug, size S
- Where: `projects/station/pulsar/publish-oci.sh:119`, `projects/station/pulsar/publish-oci.sh:139`
- Problem: `deploy-services.yml` rebuilds a native unit under its released version and passes `--replace`, but this script honours `--replace` only for `--tag`, not for `--version`. A Pulsar rebuild therefore stops with "already exists". This breaks the recovery path of decision 61.
- Fix: S. Honour `--replace` for version tags. The change is under the Pulsar paths, so its merge is a Pulsar release.
- Left open: the workflow half is fixed; the script is changed together with other Pulsar work, so that it costs one release.

## CI1-07. The no-comments check stops reading a file after a here-string or an indented YAML heredoc

- P2, bug, size S
- Where: `platform/quality/no_comments.mjs:533`, `platform/quality/no_comments.mjs:597`, `platform/quality/no_comments.mjs:760`
- Problem: `<<< "$x"` is consumed one character at a time, so the lexer then sees `<< "$x"` as a heredoc with the tag `$x` and swallows the rest of the file. In YAML `run:` blocks indentation is replaced by spaces, so an `<<EOF` terminator never matches. Comments after either construct pass pre-commit, pre-push and `ci-ok`.
- Fix: S. Skip `<<<` as one token, strip the block indentation before matching terminators, add both cases to the tests, then remove the comments that appear.
- Left open: the corrected check reports 83 comments in four deploy and publish scripts of other modules. It goes in after they are removed.

## CI1-24. An error text in `resolve.sh` still describes image promotion

- P3, docs, size S
- Where: `platform/deploy/resolve.sh:43`
- Problem: With `DEPLOY_NO_BUILD=1` and no binary the message says that `deploy-home` passes a binary from a promoted image. Promotion is gone since decision 79.
- Fix: S. Say that `HOME_DEPLOY` must point at a built binary.
- Left open: the file is an input of every service image, so this text alone would release eleven units. Change it with the next edit under `platform/deploy/`.
