---
name: authoring
description: Decides where a new piece of agent guidance belongs (skill, AGENTS.md rule, CI check, hook, permission deny, memory or nothing) and writes it in the repo's format. Use before adding or changing a skill, hook, plugin, AGENTS.md rule, settings.json or memory entry, and when someone asks for one. Not for prose style (use human-writing).
---

# Authoring agent setup

Read [docs/AGENT-SETUP.md](../../../docs/AGENT-SETUP.md) first; it holds the decision table, the
facts behind it and the push-back list.

1. Search `.claude/skills/`, `AGENTS.md` and memory for an existing home. Extend before adding.
2. Pick the cheapest enforcer that works: CI check > permission deny > hook > AGENTS.md row >
   skill > memory. Advisory rules are labelled advisory.
3. Skill: `.claude/skills/<name>/SKILL.md`, checklist body, references one level deep, description
   per the style in the doc (what it does, then "Use when", then "Not for X (use Y)").
4. AGENTS.md: one line in the rules table with its enforcer; long specs go next to the code.
5. Run `mise run lint:agents` and `node --test platform/quality/agent_setup.test.mjs`.
6. Push back, in writing, on anything from the doc's "Push back" list before doing it.
