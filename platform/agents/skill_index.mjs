#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

export const HEADER =
  "Repository skills. Check this list before acting on a request. If a skill fits even partly, " +
  "load it with the Skill tool before doing the work, and load it again after a compaction; " +
  "do not work from memory. Text for people (PR, commit, docs, chat drafts) goes through human-writing.";

export function frontmatter(text) {
  const lines = text.split(/\r?\n/);
  if (lines[0]?.trim() !== "---") {
    return {};
  }
  const meta = {};
  for (const line of lines.slice(1)) {
    if (line.trim() === "---") {
      return meta;
    }
    const match = /^([A-Za-z0-9_-]+):\s*(.*)$/.exec(line);
    if (match) {
      meta[match[1]] = match[2].trim().replace(/^["']|["']$/g, "");
    }
  }
  return {};
}

export function buildIndex(skillsDir) {
  const rows = [];
  const names = fs.existsSync(skillsDir) ? fs.readdirSync(skillsDir).sort() : [];
  for (const name of names) {
    const file = path.join(skillsDir, name, "SKILL.md");
    if (!fs.existsSync(file)) {
      continue;
    }
    const meta = frontmatter(fs.readFileSync(file, "utf8"));
    if (meta.name && meta.description) {
      rows.push(`- ${meta.name}: ${meta.description}`);
    }
  }
  return rows.length ? [HEADER, "", ...rows].join("\n") : "";
}

export function main(root = process.env.CLAUDE_PROJECT_DIR) {
  try {
    const repo = root || path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
    const text = buildIndex(path.join(repo, ".claude", "skills"));
    if (text) {
      process.stdout.write(`${text}\n`);
    }
  } catch {
    return 0;
  }
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main();
}
