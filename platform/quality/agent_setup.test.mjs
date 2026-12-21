import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { check, MAX_DESCRIPTION } from "./agent_setup.mjs";
import { buildIndex, frontmatter, HEADER } from "../agents/skill_index.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const INDEX_SCRIPT = path.join(HERE, "..", "agents", "skill_index.mjs");

function repo(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "agent-setup-"));
  const all = { "CLAUDE.md": "@AGENTS.md\n", "AGENTS.md": "# Agents\n", ...files };
  for (const [name, body] of Object.entries(all)) {
    if (body === null) {
      continue;
    }
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    fs.writeFileSync(path.join(root, name), body);
  }
  return root;
}

function skill(name, description, body = "") {
  return `---\nname: ${name}\ndescription: ${description}\n---\n\n# ${name}\n${body}`;
}

test("a valid setup passes", () => {
  const root = repo({
    ".claude/skills/merge/SKILL.md": skill("merge", "Merges a PR. Use when asked to merge.", "[ref](ref.md)\n"),
    ".claude/skills/merge/ref.md": "x\n",
  });
  assert.deepEqual(check(root), []);
});

test("description length, trigger phrase and name are checked", () => {
  const root = repo({
    ".claude/skills/long/SKILL.md": skill("long", `Use when ${"x".repeat(MAX_DESCRIPTION)}`),
    ".claude/skills/vague/SKILL.md": skill("vague", "Does things."),
    ".claude/skills/other/SKILL.md": skill("renamed", "Use before acting."),
    ".claude/skills/bare/SKILL.md": "# no frontmatter\n",
  });
  const problems = check(root).join("\n");
  assert.match(problems, /long\/SKILL\.md: description is \d+ chars/);
  assert.match(problems, /vague\/SKILL\.md: description lacks/);
  assert.match(problems, /other\/SKILL\.md: name 'renamed' differs/);
  assert.match(problems, /bare\/SKILL\.md: frontmatter has no name/);
  assert.match(problems, /bare\/SKILL\.md: frontmatter has no description/);
});

test("broken reference links fail, external links and anchors pass", () => {
  const body = "[a](missing.md) [b](https://example.com) [c](ok.md#part)\n";
  const root = repo({
    ".claude/skills/s/SKILL.md": skill("s", "Use when testing.", body),
    ".claude/skills/s/ok.md": "x\n",
  });
  assert.deepEqual(check(root), [".claude/skills/s/SKILL.md: link 'missing.md' does not resolve"]);
});

test("CLAUDE.md must be exactly the import and AGENTS.md stays short", () => {
  const root = repo({ "CLAUDE.md": "@AGENTS.md\nmore\n", "AGENTS.md": "line\n".repeat(200) });
  const problems = check(root).join("\n");
  assert.match(problems, /CLAUDE\.md: must contain exactly/);
  assert.match(problems, /AGENTS\.md: 200 lines/);
  assert.match(check(repo({ "CLAUDE.md": null })).join("\n"), /CLAUDE\.md/);
});

test("frontmatter parsing tolerates quotes and rejects unterminated blocks", () => {
  assert.deepEqual(frontmatter('---\nname: "a"\ndescription: b: c\n---\n'), { name: "a", description: "b: c" });
  assert.deepEqual(frontmatter("---\nname: a\n"), {});
  assert.deepEqual(frontmatter("name: a\n"), {});
});

test("the index lists every skill with frontmatter, sorted, under the header", () => {
  const root = repo({
    ".claude/skills/b/SKILL.md": skill("b", "Use when B."),
    ".claude/skills/a/SKILL.md": skill("a", "Use when A."),
    ".claude/skills/c/notes.md": "no skill file\n",
  });
  assert.equal(buildIndex(path.join(root, ".claude/skills")), `${HEADER}\n\n- a: Use when A.\n- b: Use when B.`);
  assert.equal(buildIndex(path.join(root, "absent")), "");
});

test("the index hook exits 0 and prints nothing on a broken root", () => {
  const result = spawnSync(process.execPath, [INDEX_SCRIPT], {
    env: { ...process.env, CLAUDE_PROJECT_DIR: "/nonexistent/root" },
    encoding: "utf8",
  });
  assert.equal(result.status, 0);
  assert.equal(result.stdout, "");
});

test("the repository itself passes", () => {
  assert.deepEqual(check(path.resolve(HERE, "..", "..")), []);
});
