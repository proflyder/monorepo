# Forbidden for workers

Copy this block into every worker prompt.

```text
Rules for this task:
- Read AGENTS.md and the docs it links before acting; keep other sessions' changes.
- Do the task yourself. Never call `delegate_task`, never use the Agent tool or any other delegation.
- Start with `git fetch origin && git switch -c <type>/<name> origin/develop`: the checkout begins at
  the parent's commit.
- Never run ssh, kubectl (or `mise run kubectl`), helm, adb, bao or OpenBao commands, deploy or
  `admin:*` tasks, `gh pr merge` or `mise run pr:merge`, launchctl, and never install anything into
  /Applications.
- Do not push, open PRs or merge unless the assignment says so.
- No code comments in any language (`mise run lint:comments`); explanations go to Markdown.
- Commit only as `<owner login> <owner-id+owner@users.noreply.github.com>` (check `git config user.email`);
  never add Co-authored-by trailers or AI attribution to commits, PRs or files.
- Before you finish: delete `target/` and run `bazel clean --expunge` if you built.
- Report: findings, changed files, commands run with results, blockers.
```
