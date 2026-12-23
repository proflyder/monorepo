---
name: merge
description: Merges a pull request into develop through platform/ci/safe-merge.mjs so ci-ok covers the tree that lands, because deploy-home builds and deploys any merged tree. Use when asked to merge, land or ship a PR, or to merge several PRs in order. Not for opening PRs or deploying without a merge (use station-deploy for the speaker).
---

# Merge

Contract and why: [docs/GIT.md](../../../docs/GIT.md#merge). Never `gh pr merge` by hand.

1. One PR in CI at a time. While it runs, warm the next one (`gh pr update-branch <N>` only after
   the current merge lands; a refresh before that costs another CI run).
2. Run in the background, it waits up to 90 minutes:
   `mise run pr:merge <N>` (Bash `run_in_background`). Several PRs: `mise run pr:merge --queue <N> <M>`
   (`--deploy-wait` to wait for every deploy).
3. Plan only: `--dry-run`. Verify without touching anything: `--no-update`.
4. If it stops on a red `ci-ok` that belongs to an older head or a superseded run, check
   `gh pr checks <N>`; when the latest run is green or still running, rerun the same command.
   A red `ci-ok` on the current head is a real failure: fix the branch, do not retry.
5. Report the merge sha and the `deploy-home` run link it prints; open that run if the PR touched
   a deployed unit.
