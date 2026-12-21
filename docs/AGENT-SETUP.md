# Agent setup

How the agent instructions in this repository are organised, why, and how to
grow them. Read it before adding a skill, hook, plugin, rule or memory entry
(the `authoring` skill points here).

## Pieces

| Piece | Where | Loaded |
|---|---|---|
| `CLAUDE.md` | root, only `@AGENTS.md` | every Claude Code session |
| `AGENTS.md` | root, under 200 lines | every session (Claude through the import, Codex and opencode directly) |
| Skills | `.claude/skills/<name>/SKILL.md` + reference files | name and description always; body on use |
| Skill index hook | `.claude/settings.json` SessionStart, `platform/agents/skill_index.mjs` | startup, resume, clear, compact |
| Lint | `platform/quality/agent_setup.mjs` (`mise run lint:agents`) | CI quality job, `mise run test:ci` |
| Long specs | next to the code (`docs/TESTING.md`, `docs/GIT.md`, module READMEs) | when linked and read |
| Memory | the user's machine, outside Git | `MEMORY.md` index every session |

## Facts the design rests on

- Claude Code picks a skill only from its name and description. The listing
  costs about 1% of the context window; when it overflows, descriptions of the
  least used skills are dropped and those skills stop triggering. Every new
  skill makes the others a little less likely to fire.
- After compaction only the most recent use of each skill comes back, the
  first 5k tokens each, 25k total. A long skill loses its tail; old skills are
  dropped. Hence short checklist bodies and the index re-printed on `compact`.
- Claude Code reads `AGENTS.md` only when no `CLAUDE.md` exists, so
  `CLAUDE.md` imports it. Anything else in `CLAUDE.md` would split the source
  of truth between agents.
- Always-loaded text over ~200 lines measurably lowers adherence; an `@import`
  does not reduce cost. Specs belong next to their code and get linked.
- A hook exiting 2 blocks; any other failure, crash or timeout lets the action
  through. A hook is a gate only if it is written to fail closed, and a
  fail-closed hook on every tool call stops all work when it breaks.
- Plugins cannot ship permission rules, and their hooks fire in every session
  of every repo where the plugin is enabled. Repository rules stay in the
  repository.
- `MEMORY.md` is an index cut at about 25 KB / 200 lines; the tail is silently
  lost. Memory is per machine and per user, invisible to CI and other agents.
- Measured activation studies are small but agree: descriptions written as
  triggers plus a session-start index raise skill use a lot; a description
  that summarises the workflow makes the agent follow the summary and skip
  the body.

## Where a new thing goes

Pick the cheapest place that actually works, in this order:

| If it is... | Put it in | Why |
|---|---|---|
| Checkable on the tree or a diff | a CI check in `platform/quality/` or `platform/ci/` + an AGENTS.md row naming it | runs for every agent and human, cannot be skipped |
| A command that must never run | a permission deny in `.claude/settings.json` | deterministic, no script to break |
| A must-not-fail rule about a tool call that CI cannot see | a hook with a narrow matcher | deterministic; only when misses were observed |
| A short rule every task needs | one AGENTS.md table row, marked advisory | always loaded, so it must be short |
| A procedure for a kind of task | a skill | loads only when needed |
| A fact about one user's machine or preferences | memory | not shared, not in Git |
| Already covered, or a one-off | nothing | every line costs context in every session |

## Writing a skill

- One directory per skill, `SKILL.md` with `name` (equals the directory) and
  `description`. Body is a checklist; details in reference files linked one
  level deep. Point at canonical docs instead of copying them.
- Description, at most 450 characters: first what the skill does, then
  "Use when ..." or "Use before ..." with the words people actually type and the
  files they touch, then "Not for X (use Y)" if another skill competes. Never
  describe the steps.
- Text for people inside a skill (PR, commit, docs) points at `human-writing`.
- Run `mise run lint:agents`; the index updates by itself.

## Checklist before adding anything

1. Does an existing skill, AGENTS.md row or doc already cover it? Extend that.
2. Can a CI check or permission deny enforce it instead?
3. Does it duplicate memory, or is it really one person's preference?
4. What does it cost? Description length against the listing budget,
   AGENTS.md against 200 lines, a hook against every matching call.
5. Who maintains it, and what breaks when it goes stale?

## Push back

Refuse, or argue in writing before doing, when asked for:

- a skill that duplicates or overlaps an existing one: merge them instead;
- a description that summarises the workflow: it replaces the body;
- a hook for a preference or style point: preferences go to advisory rows;
- a fail-closed hook on every tool (`*` matcher): one bug blocks all work;
- a rule with no enforcer presented as hard: label it advisory or add a check;
- secrets, private data, work-related names or internal URLs in the repo:
  they belong in OpenBao or nowhere (the `secrets` skill shows where);
  skills about devices or accounts point at the catalogue, never hold
  addresses or credentials (`router-admin`, `cloudflare`);
- large always-loaded text (long AGENTS.md sections, inlined specs): move it
  next to the code and link it.

## Commit identity

Every commit is authored and committed as
`<owner login> <owner-id+owner@users.noreply.github.com>`, with no
`Co-authored-by` trailers and no AI attribution ("Generated with", "Claude",
`noreply@anthropic.com`). The history is public, a local or work address
would leak, and tool trailers credit the wrong author. Set it per checkout
(`git config user.name` / `user.email`); worktrees share it.

| Where | Check |
|---|---|
| commit | `.githooks/commit-msg` |
| push | `.githooks/pre-push`, every outgoing non-merge commit |
| PR | quality job: all PR commits, title and body |
| merge | `safe-merge.mjs` writes the squash subject and body itself and sets the author email, so GitHub adds no trailers |

The address is the repository owner's GitHub noreply email; the script derives
it from `GITHUB_REPOSITORY_OWNER` or the `origin` URL, so the login is not
stored in the tree. The check prints the exact value. Existing history is not
rewritten. One list of rules:
`platform/quality/commit_identity.mjs`.

## Workers

The primary thread owns planning, architecture, decomposition, coordination,
review and acceptance. Research, implementation and test runs are delegated
only to BB child threads (`bb thread spawn --parent-self`), also when the user
asks for Codex workers. No in-process subagents or other delegation.

- A worker (`bb status` shows a parent) never spawns or hands its task to
  another thread or model, whatever its provider. Too large means report back.
- Default worker: provider `acp-opencode`, model
  `opencode-go/deepseek-v4.1-flash`, `--reasoning-level low`; `mode=plan` for
  research, `mode=build` for implementation (`mode` applies to `acp-opencode`
  only). Codex workers, when requested: provider `codex`, the primary's model,
  low reasoning.
- Never launch `opencode-go/deepseek-v4-pro`, another Pro model or a fallback
  without explicit approval for that specific escalation; first explain why
  Flash is not enough and which bounded task needs Pro. A timeout, failure or
  quota limit is not approval.
- Every assignment states objective, context and paths, edit scope,
  constraints, acceptance criteria, validation commands and the expected
  report (findings, changed files, checks, blockers). Workers read the
  applicable `AGENTS.md` and current sources and keep other sessions' work and
  the Git, privacy, Pulsar and device rules.
- Spawn with explicit project, environment, provider and model. Reuse one
  environment for sequential work on a shared checkout; separate worktrees
  when isolation is needed. Ignored files (secrets, local tools, build output)
  are not copied into worktrees.
- One write worker per shared checkout; parallel research is fine; concurrent
  writers need disjoint files or isolation.
- The primary inspects real diffs and validation evidence and owns commits;
  workers commit only when assigned. If delegation is unavailable, report the
  blocker instead of switching model or taking over. The primary may edit
  orchestration instructions and run review and integration checks itself.

Spawn command and the forbidden list: `.claude/skills/spawn-worker/`.
