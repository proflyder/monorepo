---
name: spawn-worker
description: Starts a BB child thread that does one bounded research or implementation task in its own worktree, and cleans it up afterwards. Use when delegating work to a worker, or before running bb thread spawn. Not for work a worker thread was itself given (workers never spawn).
---

# Spawn a worker

Policy (who delegates, which provider and model): [docs/AGENT-SETUP.md](../../../docs/AGENT-SETUP.md#workers).
A worker thread (`bb status` shows a parent) never uses this skill.

1. Write the assignment to a file: objective, context and paths, edit scope, constraints, acceptance
   criteria, validation commands, expected report (findings, changed files, checks, blockers).
   Paste the forbidden list from [prompt-rules.md](prompt-rules.md) into it verbatim.
2. Spawn:

   ```bash
   bb thread spawn --parent-self --new-environment worktree --base-branch develop \
     --provider claude-code --model claude-opus-5-6 --reasoning-level low \
     --permission-mode full --title "<short task>" --prompt-file <file>
   ```

   Sequential tasks on a shared checkout reuse `--environment <id>` instead of a new worktree.
   One writer per checkout; parallel research is fine.
3. Wait with `bb thread wait <id>`. Read the real diff and rerun the checks yourself; a self-report
   is not evidence. The primary commits, pushes and merges.
4. Clean up: in the worker's worktree remove `target/` and the Bazel output base
   (`bazel clean --expunge`), then delete the thread and its worktree.
