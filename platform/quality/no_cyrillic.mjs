#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

export const ALLOWLIST_PATH = "platform/quality/cyrillic-allowlist.txt";
const CYRILLIC = /\p{Script=Cyrillic}/u;

export function globToRegExp(glob) {
  let out = "";
  for (let i = 0; i < glob.length; i += 1) {
    const ch = glob[i];
    if (ch === "*" && glob[i + 1] === "*") {
      const slash = glob[i + 2] === "/";
      out += slash ? "(?:.*/)?" : ".*";
      i += slash ? 2 : 1;
    } else if (ch === "*") {
      out += "[^/]*";
    } else if (ch === "?") {
      out += "[^/]";
    } else {
      out += ch.replace(/[.+^${}()|[\]\\]/g, "\\$&");
    }
  }
  return new RegExp(`^${out}$`);
}

export function parseAllowlist(text) {
  const entries = [];
  const problems = [];
  text.split("\n").forEach((raw, index) => {
    const line = raw.trim();
    if (!line) {
      return;
    }
    const match = /^(\S+)\s+(\S.*)$/.exec(line);
    if (!match) {
      problems.push(`${ALLOWLIST_PATH}:${index + 1}: entry needs a path glob and a reason`);
      return;
    }
    entries.push({ glob: match[1], reason: match[2], regex: globToRegExp(match[1]), line: index + 1 });
  });
  return { entries, problems };
}

export function hasCyrillic(buffer) {
  if (buffer.includes(0)) {
    return false;
  }
  return CYRILLIC.test(buffer.toString("utf8"));
}

export function firstCyrillicLine(text) {
  const lines = text.split("\n");
  const index = lines.findIndex((line) => CYRILLIC.test(line));
  return index === -1 ? null : { line: index + 1, text: lines[index].trim().slice(0, 120) };
}

export function check(files, allowlistText) {
  const { entries, problems } = parseAllowlist(allowlistText);
  const used = new Set();
  const violations = [];
  for (const { file, text } of files) {
    const entry = entries.find((candidate) => candidate.regex.test(file));
    if (entry) {
      used.add(entry);
      continue;
    }
    const hit = firstCyrillicLine(text);
    violations.push(`${file}:${hit.line}: ${hit.text}`);
  }
  const stale = entries
    .filter((entry) => !used.has(entry))
    .map((entry) => `${ALLOWLIST_PATH}:${entry.line}: ${entry.glob} matches no file with Cyrillic, remove it`);
  return { violations, problems: [...problems, ...stale] };
}

function trackedFiles(root) {
  return execFileSync("git", ["ls-files", "-z"], { cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 })
    .split("\0")
    .filter(Boolean);
}

export function main(root = process.cwd()) {
  const files = [];
  for (const file of trackedFiles(root)) {
    if (file === ALLOWLIST_PATH) {
      continue;
    }
    let buffer;
    try {
      buffer = fs.readFileSync(path.join(root, file));
    } catch {
      continue;
    }
    if (hasCyrillic(buffer)) {
      files.push({ file, text: buffer.toString("utf8") });
    }
  }
  const allowlist = fs.readFileSync(path.join(root, ALLOWLIST_PATH), "utf8");
  const { violations, problems } = check(files, allowlist);
  for (const line of [...violations, ...problems]) {
    console.error(line);
  }
  if (violations.length || problems.length) {
    console.error(
      `\n${violations.length} file(s) with Cyrillic outside ${ALLOWLIST_PATH}, ${problems.length} allowlist problem(s). ` +
        "Translate the text to English, or add the file with a reason if Russian is shown or spoken at runtime.",
    );
    return 1;
  }
  console.log(`No Cyrillic outside ${ALLOWLIST_PATH} (${files.length} allowlisted files).`);
  return 0;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  process.exit(main());
}
