#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";
import { frontmatter } from "../agents/skill_index.mjs";

export const MAX_DESCRIPTION = 450;
export const MAX_AGENTS_LINES = 200;
export const CLAUDE_IMPORT = "@AGENTS.md";
const TRIGGER = /Use (when|before)/;
const LINK = /\]\(([^)\s#]+)(?:#[^)]*)?\)/g;

export function checkSkill(dir, name) {
  const problems = [];
  const file = path.join(dir, "SKILL.md");
  const where = `.claude/skills/${name}/SKILL.md`;
  if (!fs.existsSync(file)) {
    return [`${where}: missing`];
  }
  const text = fs.readFileSync(file, "utf8");
  const meta = frontmatter(text);
  if (!meta.name) {
    problems.push(`${where}: frontmatter has no name`);
  } else if (meta.name !== name) {
    problems.push(`${where}: name '${meta.name}' differs from the directory`);
  }
  if (!meta.description) {
    problems.push(`${where}: frontmatter has no description`);
  } else {
    if (meta.description.length > MAX_DESCRIPTION) {
      problems.push(`${where}: description is ${meta.description.length} chars, limit ${MAX_DESCRIPTION}`);
    }
    if (!TRIGGER.test(meta.description)) {
      problems.push(`${where}: description lacks "Use when" or "Use before"`);
    }
  }
  for (const [, target] of text.matchAll(LINK)) {
    if (/^[a-z]+:/i.test(target)) {
      continue;
    }
    if (!fs.existsSync(path.resolve(dir, target))) {
      problems.push(`${where}: link '${target}' does not resolve`);
    }
  }
  return problems;
}

export function check(root) {
  const problems = [];
  const skills = path.join(root, ".claude", "skills");
  if (fs.existsSync(skills)) {
    for (const name of fs.readdirSync(skills).sort()) {
      if (fs.statSync(path.join(skills, name)).isDirectory()) {
        problems.push(...checkSkill(path.join(skills, name), name));
      }
    }
  }
  const claude = path.join(root, "CLAUDE.md");
  if (!fs.existsSync(claude) || fs.readFileSync(claude, "utf8").trim() !== CLAUDE_IMPORT) {
    problems.push(`CLAUDE.md: must contain exactly '${CLAUDE_IMPORT}'`);
  }
  const agents = path.join(root, "AGENTS.md");
  if (!fs.existsSync(agents)) {
    problems.push("AGENTS.md: missing");
  } else {
    const lines = fs.readFileSync(agents, "utf8").trimEnd().split("\n").length;
    if (lines >= MAX_AGENTS_LINES) {
      problems.push(`AGENTS.md: ${lines} lines, keep it under ${MAX_AGENTS_LINES}`);
    }
  }
  return problems;
}

export function main(root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..")) {
  const problems = check(root);
  for (const problem of problems) {
    process.stderr.write(`${problem}\n`);
  }
  if (problems.length) {
    process.stderr.write("Agent setup rules: docs/AGENT-SETUP.md\n");
    return 1;
  }
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main();
}
