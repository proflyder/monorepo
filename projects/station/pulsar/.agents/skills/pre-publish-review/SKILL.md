---
name: pre-publish-review
description: >-
  Mandatory review before git push and a PR: build, code, architecture, security, station safety, docs, tests; rounds until a clean pass. Keywords: pre-publish review, review before push, PR review, review rounds.
---

# Pre-publish review

Mandatory before `git push` and a PR. The rules are the root `../../../AGENTS.md` and
`../../../docs/GIT.md`, plus Pulsar's `AGENTS.md` ("Code rules", "Documentation", "Station safety")
and `docs/architecture.md`.

`git push` and a PR are only on the user's request or with their explicit confirmation; a clean
review round does not by itself authorize them.

## Range

`origin/develop...HEAD` plus the context of the touched files (read whole files around the changes).

## Step 0: the change's boundaries

The diff holds only the task's files; do not revert others' uncommitted changes. Push only the
working branch `<type>/<name>`, no tags and no `develop` (pre-push hook).

## Axes (each with its own independent reviewer)

1. **Privacy**: the diff has no IP, MAC, serial, token, station log, and nothing from
   `backup/ dump/ re/ ref/`.
2. **Build and tests**: `bazel test //projects/station/pulsar/satellite/...`; the installer —
   `bazel test //projects/station/pulsar/installer/...`; radio — `radio/build.sh`; ssh —
   `ssh/build.sh`.
3. **Code**: logic, races, edge cases, error handling, stale event ids.
4. **Architecture**: conformance to `docs/architecture.md` and `AGENTS.md`, "Code rules".
5. **Security**: network input (ESPHome, deCONZ, Sendspin, the arbiter UDP, the updater HTTPS),
   validation of downloaded assets.
6. **Station safety**: `AGENTS.md`, "Station safety".
7. **Docs and language**: no restating of code, the "why" sits with the code, each fact in one place,
   links and anchors resolve, language by the rules, `README.md` not stale.
8. **Tests on the merits**: pure logic (`logic.rs`, `led_fx`, `clock_fx`) covered, the FMA golden
   tests not re-pinned without a reason.

## A round

- Each axis is checked by an independent reviewer: a parallel agent if the harness can, else in turn,
  each re-reading the diff.
- Finding format: `file:line | severity | evidence | fix`.
- Fix every finding to fix; the next round is all axes again. The end is a full round with no finding
  to fix. There is no round limit.
- Out of scope: do not edit silently, collect a list for the user.

## Result

The number of rounds and the out-of-scope list. Then `push` the working branch / a PR on the user's
confirmation (a release — by the `release` skill).
