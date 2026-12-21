#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import process from "node:process";
import { pathToFileURL } from "node:url";

export const ALLOWED_NAME = "Stanislav";
export const ALLOWED_EMAIL = "78737342+proflyder@users.noreply.github.com";
export const ALLOWED_IDENTITY = `${ALLOWED_NAME} <${ALLOWED_EMAIL}>`;

const FORBIDDEN_LINES = [
  [/^[ \t]*co-authored-by[ \t]*:/im, "Co-authored-by trailer"],
  [/generated with/i, "\"Generated with\" attribution"],
  [/\bClaude\b/, "AI attribution (\"Claude\")"],
  [/noreply@anthropic\.com/i, "AI attribution (noreply@anthropic.com)"],
];

export function messageProblems(text, where = "message") {
  const problems = [];
  for (const [pattern, label] of FORBIDDEN_LINES) {
    const match = pattern.exec(text);
    if (match) {
      const line = text.slice(0, match.index).split("\n").length;
      problems.push(`${where}:${line}: ${label} is not allowed`);
    }
  }
  return problems;
}

export function identityProblems(role, email, where) {
  return email === ALLOWED_EMAIL ? [] : [`${where}: ${role} email ${email || "(empty)"} is not ${ALLOWED_EMAIL}`];
}

export function stripComments(text) {
  return text
    .split("\n")
    .filter((line) => !line.startsWith("#"))
    .join("\n");
}

export function emailOf(ident) {
  return /<([^>]*)>/.exec(ident)?.[1] ?? "";
}

function git(args) {
  return execFileSync("git", args, { encoding: "utf8" });
}

export function commitProblems(range) {
  const out = git(["log", "--no-merges", "--format=%H%x00%ae%x00%ce%x00%B%x1e", ...range]);
  const problems = [];
  for (const record of out.split("\x1e")) {
    const [sha, author, committer, body] = record.replace(/^\n/, "").split("\x00");
    if (!sha) {
      continue;
    }
    const where = `commit ${sha.slice(0, 12)}`;
    problems.push(
      ...identityProblems("author", author, where),
      ...identityProblems("committer", committer, where),
      ...messageProblems(body ?? "", where),
    );
  }
  return problems;
}

export function parseArgs(argv) {
  const args = { mode: null, file: null, range: [], title: "", body: "" };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    if (flag === "--commit-msg") {
      args.mode = "commit-msg";
      args.file = argv[++index];
    } else if (flag === "--range") {
      args.mode = "range";
      args.range = argv.slice(index + 1);
      break;
    } else if (flag === "--pr") {
      args.mode = "pr";
    } else {
      throw new Error(`unrecognized argument: ${flag}`);
    }
  }
  return args;
}

export function run(argv, env = process.env) {
  const args = parseArgs(argv);
  const problems = [];
  if (args.mode === "commit-msg") {
    problems.push(...messageProblems(stripComments(fs.readFileSync(args.file, "utf8")), "commit message"));
    problems.push(...identityProblems("author", emailOf(git(["var", "GIT_AUTHOR_IDENT"])), "commit"));
    problems.push(...identityProblems("committer", emailOf(git(["var", "GIT_COMMITTER_IDENT"])), "commit"));
  } else if (args.mode === "range") {
    problems.push(...commitProblems(args.range));
  } else if (args.mode === "pr") {
    problems.push(...commitProblems([`${env.PR_BASE || "origin/develop"}..HEAD`]));
    problems.push(...messageProblems(env.PR_TITLE ?? "", "PR title"));
    problems.push(...messageProblems(env.PR_BODY ?? "", "PR body"));
  } else {
    throw new Error("use --commit-msg <file>, --range <rev-list args> or --pr");
  }
  return problems;
}

export function main(argv = process.argv.slice(2)) {
  let problems;
  try {
    problems = run(argv);
  } catch (error) {
    process.stderr.write(`commit identity check failed: ${error.message}\n`);
    return 1;
  }
  for (const problem of problems) {
    process.stderr.write(`${problem}\n`);
  }
  if (problems.length) {
    process.stderr.write(
      `Commits must be authored and committed as ${ALLOWED_IDENTITY}, with no Co-authored-by ` +
        "trailers or AI attribution (docs/AGENT-SETUP.md, Commit identity). Fix: " +
        `git config user.name "${ALLOWED_NAME}" && git config user.email ${ALLOWED_EMAIL}, ` +
        "then amend or rebuild your own unpublished commits.\n",
    );
    return 1;
  }
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main();
}
