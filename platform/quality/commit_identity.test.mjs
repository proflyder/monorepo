import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { allowedEmail, emailOf, ownerFromRemote, identityProblems, messageProblems, parseArgs, stripComments } from "./commit_identity.mjs";

const ALLOWED_EMAIL = allowedEmail("acme");
const SCRIPT = path.join(path.dirname(fileURLToPath(import.meta.url)), "commit_identity.mjs");

test("trailers and AI attribution are rejected with a line number", () => {
  assert.deepEqual(messageProblems("fix: thing\n\nbody\n"), []);
  assert.deepEqual(messageProblems("docs: CLAUDE.md import\n"), []);
  assert.match(messageProblems("x\n\nCo-authored-by: A <a@b>\n")[0], /message:3: Co-authored-by/);
  assert.match(messageProblems("x\n\nco-authored-by: A <a@b>\n")[0], /Co-authored-by/);
  assert.match(messageProblems("Generated with a tool\n")[0], /Generated with/);
  assert.match(messageProblems("x by Claude\n")[0], /Claude/);
  assert.match(messageProblems("x <noreply@anthropic.com>\n").join(), /anthropic/);
});

test("only the allowed email passes", () => {
  assert.deepEqual(identityProblems("author", ALLOWED_EMAIL, "c", ALLOWED_EMAIL), []);
  assert.match(identityProblems("author", "x@localhost", "c", ALLOWED_EMAIL)[0], /author email x@localhost/);
  assert.match(identityProblems("committer", "", "c", ALLOWED_EMAIL)[0], /\(empty\)/);
  assert.equal(ownerFromRemote("https://github.com/acme/repo.git"), "acme");
  assert.equal(ownerFromRemote("git@github.com:acme/repo.git"), "acme");
  assert.equal(emailOf("Name <a@b> 1700000000 +0000"), "a@b");
});

test("git comment lines are ignored and arguments parse", () => {
  assert.equal(stripComments("subject\n# Co-authored-by: hint\n"), "subject\n");
  assert.deepEqual(parseArgs(["--range", "a", "--not", "--remotes=origin"]).range, ["a", "--not", "--remotes=origin"]);
  assert.throws(() => parseArgs(["--bogus"]), /unrecognized/);
});

function repoWith(email, message) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "identity-"));
  const env = { ...process.env, GITHUB_REPOSITORY_OWNER: "acme", GIT_AUTHOR_NAME: "N", GIT_AUTHOR_EMAIL: email, GIT_COMMITTER_NAME: "N", GIT_COMMITTER_EMAIL: email };
  execFileSync("git", ["init", "-q", dir]);
  execFileSync("git", ["-C", dir, "commit", "-q", "--allow-empty", "--no-verify", "-m", message], { env });
  return { dir, env };
}

test("range mode checks real commits", () => {
  const good = repoWith(ALLOWED_EMAIL, "ok");
  assert.equal(spawnSync(process.execPath, [SCRIPT, "--range", "HEAD"], { cwd: good.dir, env: good.env }).status, 0);
  const bad = repoWith("x@localhost", "ok\n\nCo-authored-by: A <a@b>");
  const result = spawnSync(process.execPath, [SCRIPT, "--range", "HEAD"], { cwd: bad.dir, env: bad.env, encoding: "utf8" });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /author email x@localhost/);
  assert.match(result.stderr, /Co-authored-by/);
});

test("commit-msg mode checks the message file and the configured identity", () => {
  const { dir, env } = repoWith(ALLOWED_EMAIL, "ok");
  const file = path.join(dir, "MSG");
  fs.writeFileSync(file, "subject\n");
  assert.equal(spawnSync(process.execPath, [SCRIPT, "--commit-msg", file], { cwd: dir, env }).status, 0);
  const other = { ...env, GIT_AUTHOR_EMAIL: "x@localhost" };
  assert.equal(spawnSync(process.execPath, [SCRIPT, "--commit-msg", file], { cwd: dir, env: other }).status, 1);
});
