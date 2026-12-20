import assert from "node:assert/strict";
import test from "node:test";

import { parseArgs, prune, supersededEntries } from "./cache_prune.mjs";

const DEV = "refs/heads/develop";
const entry = (id, key, created_at, ref = DEV) => ({ id, key, created_at, ref, size_in_bytes: 1048576 });
const FAMILY = "bazel-android-Linux-shared-";
const KEEP = `${FAMILY}h2-300-1`;

test("cache-prune: older entries of the family are superseded, the saved key stays", () => {
  const entries = [
    entry(1, `${FAMILY}h1-100-1`, "2026-12-01T00:00:00Z"),
    entry(2, `${FAMILY}h2-200-1`, "2026-12-02T00:00:00Z"),
    entry(3, KEEP, "2026-12-03T00:00:00Z"),
  ];
  const { kept, superseded } = supersededEntries(entries, { family: FAMILY, keep: KEEP });
  assert.equal(kept.id, 3);
  assert.deepEqual(superseded.map((item) => item.id), [1, 2]);
});

test("cache-prune: a newer concurrent entry survives", () => {
  const entries = [
    entry(3, KEEP, "2026-12-03T00:00:00Z"),
    entry(4, `${FAMILY}h2-400-1`, "2026-12-04T00:00:00Z"),
  ];
  assert.deepEqual(supersededEntries(entries, { family: FAMILY, keep: KEEP }).superseded, []);
});

test("cache-prune: other families, other refs and longer prefixes are untouched", () => {
  const entries = [
    entry(1, "bazel-rust-Linux-warm-h-1-1", "2026-12-01T00:00:00Z"),
    entry(2, `${FAMILY}h1-100-1`, "2026-12-01T00:00:00Z", "refs/pull/5/merge"),
    entry(3, KEEP, "2026-12-03T00:00:00Z"),
  ];
  assert.deepEqual(supersededEntries(entries, { family: FAMILY, keep: KEEP }).superseded, []);
  const warm = [
    entry(5, "bazel-rust-Linux-agent-host-h-1-1", "2026-12-01T00:00:00Z"),
    entry(6, "bazel-rust-Linux-warm-h-2-1", "2026-12-02T00:00:00Z"),
  ];
  assert.deepEqual(
    supersededEntries(warm, { family: "bazel-rust-Linux-warm-", keep: "bazel-rust-Linux-warm-h-2-1" }).superseded,
    [],
  );
});

test("cache-prune: nothing is deleted while the saved key is not listed", () => {
  const entries = [entry(1, `${FAMILY}h1-100-1`, "2026-12-01T00:00:00Z")];
  const result = supersededEntries(entries, { family: FAMILY, keep: KEEP });
  assert.equal(result.kept, null);
  assert.deepEqual(result.superseded, []);
});

test("cache-prune: a key outside its family is rejected", () => {
  assert.throws(() => supersededEntries([], { family: "bazel-repo-", keep: KEEP }), /not in family/);
});

test("cache-prune: deletes superseded entries, tolerates 404 and logs each", async () => {
  const calls = [];
  const fetchImpl = async (url, { method }) => {
    calls.push(`${method} ${url}`);
    if (method === "GET") {
      return Response.json({
        actions_caches: [
          entry(1, `${FAMILY}h1-100-1`, "2026-12-01T00:00:00Z"),
          entry(2, `${FAMILY}h1-200-1`, "2026-12-02T00:00:00Z"),
          entry(3, KEEP, "2026-12-03T00:00:00Z"),
        ],
      });
    }
    return new Response(null, { status: url.endsWith("/2") ? 404 : 204 });
  };
  const lines = [];
  const deleted = await prune({
    fetchImpl, token: "t", repository: "o/r", family: FAMILY, keep: KEEP, log: (line) => lines.push(line),
  });
  assert.deepEqual(deleted, [`${FAMILY}h1-100-1`, `${FAMILY}h1-200-1`]);
  assert.equal(calls.filter((call) => call.startsWith("DELETE")).length, 2);
  assert.ok(!calls.some((call) => call.endsWith("/caches/3")));
  assert.match(lines.join("\n"), /already gone .*h1-200-1/);
  assert.match(lines.join("\n"), /kept .*h2-300-1/);
});

test("cache-prune: arguments", () => {
  assert.deepEqual(parseArgs(["--family", "a-", "--keep", "a-1"]), { family: "a-", keep: "a-1" });
  assert.throws(() => parseArgs(["--family", "a-"]), /usage/);
});
