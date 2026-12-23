# Git: branches, pull requests, rollout

How changes reach `develop` and the home. Agent rules: `AGENTS.md`; CI and unit
routing: `TESTING.md`; service deploy:
`projects/home/kubernetes/scheduler/README.md`.

## Branches

| Branch | Purpose | Published |
|---|---|---|
| `develop` | main and only long-lived branch; the home deploys from it | only through PRs |
| `<type>/<name>` | work branch for one change | yes, for the PR |
| archive refs, tags | local | never |

`<type>`: `feat`, `fix`, `chore`, `docs`, `ci`, `refactor`, `test`, `perf`.
`<name>`: lowercase letters, digits, `.`, `_`, `-` (for example
`fix/deploy-digest`).

## Flow

Branch from a fresh `origin/develop` (or a `git worktree`), commit, push the
branch (the pre-push guard runs), open a PR to `develop`. After a green `ci-ok`
merge with `mise run pr:merge <N>`; the branch is deleted. A merge into
`develop` makes `deploy-home` build and publish the affected units, Flux image
automation pins the new versions and Flux applies them. `warm-android` and
`warm-rust` warm the caches for PRs.

- One logical change is one branch and one PR.
- The PR title becomes the squash commit message: imperative, English, like the
  history (`Add ...`, `Fix ...`).
- The PR body says what and why, which checks ran, and the live impact
  (deploy, modes, devices). No secrets, real addresses or logs.
- A long-lived PR must be refreshed from `develop` and get a new `ci-ok` before
  merge, because merged code deploys at once. `mise run pr:merge` does this.
- Do not reuse a merged branch.

## Merge

Merge into `develop` only with `mise run pr:merge <N>`
(`platform/ci/safe-merge.mjs`). The script:

- requires an OPEN PR into `develop` without conflicts;
- if the base is stale, merges `develop` into the branch
  (`gh pr update-branch`) and waits for a green `ci-ok` on the new head
  (`--timeout <min>`, default 90);
- skips the refresh (a CI run costs 15 to 30 minutes) when the current head has
  a green `ci-ok`, the PR is `MERGEABLE`, the PR files and the new `develop`
  commits do not overlap (renames included), and the new commits do not touch
  `CI_GLOBAL_PATHS` (the invalidation paths of `units.mjs` plus lock files and
  CI scripts); `--always-refresh` disables the shortcut;
- tolerates up to five failed `gh` reads in a row while it waits; a red
  `ci-ok` still ends the wait at once;
- checks the base again right before merging (up to three refreshes) and runs
  `gh pr merge <N> --squash --admin --delete-branch --match-head-commit <head>`,
  so GitHub rejects a moved head;
- prints the merge sha and the `deploy-home` run link.

`--dry-run` prints the plan; `--no-update` only checks.

Queue: `mise run pr:merge --queue <N> <N>... [--deploy-wait]`. Every PR first
gets `gh pr ready` and `update-branch` so all CI runs go in parallel. Merges
happen one at a time in the given order with the same checks; after each merge
the remaining PRs are refreshed again (without waiting for the deploy). A PR
with a red `ci-ok` or a conflict is skipped; skipped PRs get one more try at
the end if `ci-ok` is not red. `--deploy-wait` prints the `deploy-home` run
after each merge and waits for all of them at the end. Each event is one line
`#<N> ...`; exit code 1 if anything was skipped.

Why not a manual `gh pr merge`: `ci-ok` checks the PR tree, and a squash onto a
moved `develop` produces a tree CI never saw. `deploy-home` does not check that:
it releases whatever lands (decision 79). The ruleset is not strict, so only the
base check right before merge closes the race.

## GitHub protection

Default branch ruleset (`develop`):

- no direct push, deletion or force-push; linear history;
- squash merge only, only through a PR;
- required check `ci-ok` (the CI summary from GitHub Actions);
- an admin can bypass only when merging a PR, as a deliberate UI action. Do not
  merge with a red `ci-ok`; fix it.

Ruleset of the machine branch `deploy/home-apps` (`Deploy pins branch`):

- no deletion or force-push, so pin history is never rewritten and a rollback
  is always a revert commit;
- plain push is not restricted: a personal repository cannot add GitHub Actions
  to the bypass list, so "only CI writes" cannot be expressed without a
  separate deploy key. Only the owner and Flux image automation (its own write
  deploy key) write there; commit by hand only for an emergency rollback.

## Local protection

`core.hooksPath=.githooks`. `pre-commit` checks staged files for code comments
(`platform/quality/no_comments.mjs --staged`). `commit-msg` runs
`platform/quality/commit_identity.mjs` (identity and attribution, see
`docs/AGENT-SETUP.md`). `pre-push`:

- allows only pushing the current `<type>/<name>` branch to the same remote
  name; `develop`, archive refs and tags are blocked;
- blocks branch deletion through push (GitHub deletes branches after merge);
- checks author, committer and trailers of every outgoing non-merge commit;
- requires a clean tree, no Gitleaks findings in outgoing commits, and clean
  `no_comments.mjs` and `audit_repository.mjs`.

Never bypass the guard (`--no-verify`, another `hooksPath`, mirror push). If the
main checkout has someone else's uncommitted changes, publish from a separate
`git worktree` of the same branch.

## Push account

Push and PRs use the repository owner's account. If the machine has several
GitHub accounts (a work SSH key, say), use HTTPS with `gh` as the credential
helper for this repository instead of the global SSH key:

```bash
git -c credential.helper= \
  -c 'credential.helper=!gh auth git-credential' \
  push https://github.com/<owner>/<repo>.git <type>/<name>
```

## Rollout and rollback

- Release: `.github/workflows/deploy-home.yml` on push to `develop`. Job
  `images` builds and publishes the affected images tagged `1.0.<N>`; Flux image
  automation writes digests to `deploy/home-apps`; Flux applies manifests from
  `develop`. CI has no direct access to K3s.
- Execution modes (`execute`, `shadow`, `control-*`) are Git state in
  `scheduler/manifests/kustomization.yaml`; drills use `flux suspend` plus an
  admin script, then `flux resume`.
- Roll back an app or a whole change with a new PR containing
  `git revert <squash-commit>`, not `kubectl rollout undo`; never rewrite
  `develop`. Emergency path with pins:
  `projects/home/kubernetes/flux/README.md` (Rollback).

## Versions and artifacts

PR CI only builds the native units (Pulsar, Windows logon provider,
bulb-engine); a push to `develop` builds them again and publishes release tags
with provenance. CI computes the version: `VERSION` holds major.minor, the patch
is the unit's commit count (`platform/ci/version.mjs`, decision 60); there is no
bump PR. A version tag is immutable. Details: `OPERATIONS.md` ("GHCR artifacts
and CI releases").

## Agents

- A worker works in a branch or separate worktree, may commit there, and does
  not push or open PRs.
- The primary checks the diff and the check results, publishes the branch,
  opens the PR, waits for `ci-ok`, merges and checks the deploy.
- Nested upstream repositories in `resources/` follow their own rules from
  `AGENTS.md`; this flow does not touch their branches or remotes.
