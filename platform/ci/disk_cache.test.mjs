import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { enforceLimit, parseSize, treeBytes } from "./disk_cache.mjs";

function run(sizes, overrides = {}) {
  const events = [];
  const options = {
    limit: "10",
    measure: () => (sizes.length > 1 ? sizes.shift() : sizes[0]),
    shutdown: () => events.push("shutdown"),
    sleep: async () => events.push("sleep"),
    waitMs: 3,
    pollMs: 1,
    log: () => {},
    ...overrides,
  };
  return { events, done: enforceLimit(options) };
}

test("disk-cache: sizes use the units of the Bazel flag", () => {
  assert.equal(parseSize("4G"), 4294967296);
  assert.equal(parseSize("12"), 12);
  for (const value of ["", "0G", "4GB", "-1", undefined]) {
    assert.throws(() => parseSize(value), /not a size/);
  }
});

test("disk-cache: only file sizes count", () => {
  const root = mkdtempSync(path.join(tmpdir(), "disk-cache-"));
  try {
    mkdirSync(path.join(root, "cas/ab"), { recursive: true });
    writeFileSync(path.join(root, "cas/ab/one"), "12345");
    writeFileSync(path.join(root, "two"), "123");
    assert.equal(treeBytes(root), 8);
    assert.throws(() => treeBytes(path.join(root, "missing")), /ENOENT/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("disk-cache: the Bazel server stays up until its collector is done", async () => {
  const { events, done } = run([30, 20, 9]);
  await done;
  assert.deepEqual(events, ["sleep", "sleep", "shutdown"]);
});

test("disk-cache: a cache still over the limit fails the job", async () => {
  const { events, done } = run([30]);
  await assert.rejects(done, /30 bytes after garbage collection, limit 10/);
  assert.equal(events.at(-1), "shutdown");
});
