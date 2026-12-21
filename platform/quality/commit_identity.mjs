#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import process from "node:process";
import { pathToFileURL } from "node:url";

export const ALLOWED_NAME = "proflyder";
export const OWNER_ID = "78737342";

export function allowedEmail(owner) {
  return `${OWNER_ID}+${owner}@users.noreply.github.com`;
}

export function ownerFromRemote(url) {
  return /github\.com[:/]([^/]+)\//.exec(url ?? "")?.[1] ?? "";
}

export function resolveOwner(env = process.env) {
  if (env.GITHUB_REPOSITORY_OWNER) {
    return env.GITHUB_REPOSITORY_OWNER;
  }
  try {
    return ownerFromRemote(execFileSync("git", ["remote", "get-url", "origin"], { encoding: "utf8" }));
  } catch {
    return "";
  }
}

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

export function identityProblems(role, email, where, allowed) {
  return email === allowed ? [] : [`${where}: ${role} email ${email || "(empty)"} is not ${allowed}`];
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

export function commitProblems(range, allowed) {
  const out = git(["log", "--no-merges", "--format=%H%x00%ae%x00%ce%x00%B%x1e", ...range]);
  const problems = [];
  for (const record of out.split("\x1e")) {
    const [sha, author, committer, body] = record.replace(/^\n/, "").split("\x00");
    if (!sha) {
      continue;
    }
    const where = `commit ${sha.slice(0, 12)}`;
    problems.push(
      ...identityProblems("author", author, where, allowed),
      ...identityProblems("committer", committer, where, allowed),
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
  const owner = resolveOwner(env);
  if (!owner) {
    throw new Error("cannot tell the repository owner (no GITHUB_REPOSITORY_OWNER, no github.com origin)");
  }
  const allowed = allowedEmail(owner);
  const problems = [];
  if (args.mode === "commit-msg") {
    problems.push(...messageProblems(stripComments(fs.readFileSync(args.file, "utf8")), "commit message"));
    problems.push(...identityProblems("author", emailOf(git(["var", "GIT_AUTHOR_IDENT"])), "commit", allowed));
    problems.push(...identityProblems("committer", emailOf(git(["var", "GIT_COMMITTER_IDENT"])), "commit", allowed));
  } else if (args.mode === "range") {
    problems.push(...commitProblems(args.range, allowed));
  } else if (args.mode === "pr") {
    problems.push(...commitProblems([`${env.PR_BASE || "origin/develop"}..HEAD`], allowed));
    problems.push(...messageProblems(env.PR_TITLE ?? "", "PR title"));
    problems.push(...messageProblems(env.PR_BODY ?? "", "PR body"));
  } else {
    throw new Error("use --commit-msg <file>, --range <rev-list args> or --pr");
  }
  return problems;
}

export function main(argv = process.argv.slice(2)) {
  let problems;
  const allowed = allowedEmail(resolveOwner() || "<owner>");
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
      `Commits must be authored and committed as ${ALLOWED_NAME} <${allowed}>, with no Co-authored-by ` +
        "trailers or AI attribution (docs/AGENT-SETUP.md, Commit identity). Fix: " +
        `git config user.name "${ALLOWED_NAME}" && git config user.email ${allowed}, ` +
        "then amend or rebuild your own unpublished commits.\n",
    );
    return 1;
  }
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main();
}
