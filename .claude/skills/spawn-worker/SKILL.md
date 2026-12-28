---
name: spawn-worker
description: Starts a T3 Code child thread that does one bounded research or implementation task in its own worktree, and cleans it up afterwards. Use when delegating work to a worker, or before calling delegate_task. Not for work a worker thread was itself given (workers never spawn).
---

# Spawn a worker

Policy (who delegates, which provider and model): [docs/AGENT-SETUP.md](../../../docs/AGENT-SETUP.md#workers).
A worker (a thread started with `delegate_task`) never uses this skill.

1. Write the assignment: objective, context and paths, edit scope, constraints, acceptance
   criteria, validation commands, expected report (findings, changed files, checks, blockers).
   Paste the forbidden list from [prompt-rules.md](prompt-rules.md) into it verbatim.
2. Call the T3 tool `delegate_task`:

   ```json
   {
     "title": "<short task>",
     "task": "<assignment>",
     "isolation": "worktree",
     "target": {
       "providerInstanceId": "claudeAgent",
       "model": "claude-opus-5-6",
       "options": {"effort": "low"}
     }
   }
   ```

   The new checkout starts at the parent's commit, so the assignment names the branch the worker
   creates from `origin/develop` first. Sequential tasks on a shared checkout use
   `"isolation": "shared"`. One writer per checkout; parallel research is fine.
3. End the turn: T3 wakes the parent when the task ends. `task_status` with the `taskId` reads the
   result, `task_cancel` stops the task. Read the real diff and rerun the checks yourself; a
   self-report is not evidence. The primary commits, pushes and merges.
4. Clean up: in the worker's worktree remove `target/` and the Bazel output base
   (`bazel clean --expunge`), then delete the thread. That leaves its worktree under the T3 folder and
   its `t3/*` branch: check that `git status` there is clean and nothing is unpushed, then
   `git worktree remove <path>` and `git branch -D <branch>`.
