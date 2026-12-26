import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  DAY_MS,
  deployImagePackages,
  IMAGE_POLICIES_PATH,
  indexChildren,
  PINS_BRANCH,
  PINS_PATH,
  formatPackageSummary,
  imagePolicyPatterns,
  main,
  pinnedDigests,
  planPackageCleanup,
  planWithIndexes,
  policyLatestIds,
  runGithubScript,
} from "./ghcr_cleanup.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const NOW = Date.parse("2026-11-04T00:00:00Z");
const TREE = (char) => `tree-${char.repeat(40)}`;

function version(id, created, tags, name) {
  return {
    id,
    name,
    created_at: created,
    metadata: { container: { tags } },
  };
}

const SHA40 = (char) => char.repeat(40);
const DIGEST = (char) => `sha256:${char.repeat(64)}`;
const REFERRER = (char, suffix = "") => `sha256-${char.repeat(64)}${suffix}`;

function summary(plan) {
  return Object.fromEntries(plan.decisions.map((item) => [item.id, item]));
}

test("deploy images and native publish repositories of units.mjs are considered", () => {
  assert.deepEqual(deployImagePackages(), [
    "agent-host",
    "bulb-engine-windows",
    "code-index",
    "currency-bot",
    "ha-bridge",
    "ha-config-sync",
    "ha-control",
    "ha-scenario",
    "health-exporter",
    "home-deploy",
    "hub-relay",
    "intercom",
    "mac-node-bundle",
    "mcp-gateway",
    "node-bundle",
    "phone-push",
    "pulsar-firmware",
    "scheduler",
    "secrets-gateway",
    "voice-proxy",
    "wakegrant",
    "windows-logon-provider",
    "windows-node-bundle",
  ]);
});

test("native release tags survive and stale tree tags are deleted", () => {
  const plan = planPackageCleanup(
    [
      version(6, "2026-11-03T00:00:00Z", [TREE("f")]),
      version(5, "2026-08-01T00:00:00Z", ["v0.5.1008", "latest"]),
      version(4, "2026-08-01T00:00:00Z", ["1.2.3"]),
      version(3, "2026-08-01T00:00:00Z", ["sha-0123456789ab"]),
      version(2, "2026-08-01T00:00:00Z", [TREE("b")]),
      version(1, "2026-08-01T00:00:00Z", []),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.delete.map((item) => item.id), [2, 1]);
  assert.equal(summary(plan)[6].reason, "newest version of the package");
  for (const id of [5, 4, 3]) {
    assert.equal(summary(plan)[id].action, "keep");
    assert.match(summary(plan)[id].reason, /protected tag/);
  }
});

test("stale tree-tagged versions are deleted, the newest is kept", () => {
  const plan = planPackageCleanup(
    [
      version(3, "2026-11-03T00:00:00Z", [TREE("c")]),
      version(2, "2026-10-01T00:00:00Z", [TREE("b")]),
      version(1, "2026-09-01T00:00:00Z", [TREE("a")]),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.delete.map((item) => item.id), [2, 1]);
  assert.equal(summary(plan)[3].reason, "newest version of the package");
});

test("versions younger than the window are kept", () => {
  const plan = planPackageCleanup(
    [
      version(2, "2026-11-04T00:00:00Z", [TREE("b")]),
      version(1, "2026-10-31T00:00:00Z", [TREE("a")]),
    ],
    { now: NOW },
  );
  assert.equal(plan.delete.length, 0);
  assert.match(summary(plan)[1].reason, /younger than 7 days/);
});

test("exactly seven days old is old enough", () => {
  const sevenDays = new Date(NOW - 7 * DAY_MS).toISOString();
  const plan = planPackageCleanup(
    [
      version(2, "2026-11-03T00:00:00Z", [TREE("b")]),
      version(1, sevenDays, [TREE("a")]),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.delete.map((item) => item.id), [1]);
});

test("develop, latest and semver tags are never deleted", () => {
  const plan = planPackageCleanup(
    [
      version(5, "2026-10-20T00:00:00Z", [TREE("e")]),
      version(4, "2026-08-01T00:00:00Z", ["develop"]),
      version(3, "2026-08-01T00:00:00Z", ["develop", TREE("d")]),
      version(2, "2026-08-01T00:00:00Z", ["v1.2.3"]),
      version(1, "2026-08-01T00:00:00Z", ["v2.0.0-rc.1"]),
      version(6, "2026-08-01T00:00:00Z", ["latest"]),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.delete.map((item) => item.id), []);
  assert.match(summary(plan)[4].reason, /protected tag 'develop'/);
  assert.match(summary(plan)[3].reason, /protected tag 'develop'/);
  assert.match(summary(plan)[2].reason, /protected tag 'v1\.2\.3'/);
  assert.match(summary(plan)[1].reason, /protected tag 'v2\.0\.0-rc\.1'/);
  assert.match(summary(plan)[6].reason, /protected tag 'latest'/);
});

test("only the five newest deploy versions are kept", () => {
  const versions = [];
  for (let day = 1; day <= 7; day += 1) {
    versions.push(version(day, `2026-09-0${day}T00:00:00Z`, [SHA40(String(day))]));
  }
  const plan = planPackageCleanup(versions, { now: NOW });
  assert.deepEqual(plan.delete.map((item) => item.id), [1, 2]);
  assert.equal(plan.keep.length, 5);
  assert.match(summary(plan)[3].reason, /one of the 5 newest deploy versions/);
  assert.match(summary(plan)[2].reason, /beyond the newest 5/);
});

test("service release tags 1.0.N rotate like deploy versions", () => {
  const versions = [];
  for (let day = 1; day <= 7; day += 1) {
    versions.push(version(day, `2026-09-0${day}T00:00:00Z`, [`1.0.${day}`]));
  }
  versions.push(version(8, "2026-08-01T00:00:00Z", ["v1.0.1"]));
  const plan = planPackageCleanup(versions, { now: NOW });
  assert.deepEqual(plan.delete.map((item) => item.id), [1, 2]);
  assert.match(summary(plan)[8].reason, /protected tag 'v1\.0\.1'/);
});

test("a single commit-sha version is kept inside the deploy window", () => {
  const plan = planPackageCleanup(
    [
      version(2, "2026-11-03T00:00:00Z", [TREE("b")]),
      version(1, "2026-08-01T00:00:00Z", [SHA40("a")]),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.delete.map((item) => item.id), []);
  assert.match(summary(plan)[1].reason, /one of the 5 newest deploy versions/);
});

test("a young deploy version is kept and still occupies one of the five slots", () => {
  const versions = [];
  for (let day = 1; day <= 6; day += 1) {
    versions.push(version(day, `2026-09-0${day}T00:00:00Z`, [SHA40(String(day))]));
  }
  versions.push(version(7, "2026-11-03T00:00:00Z", [SHA40("7")]));
  versions.push(version(8, "2026-11-03T12:00:00Z", [TREE("8")]));
  const plan = planPackageCleanup(versions, { now: NOW });
  assert.deepEqual(plan.delete.map((item) => item.id), [1, 2]);
  assert.match(summary(plan)[7].reason, /younger than 7 days/);
});

test("referrers are deleted with their subject digest", () => {
  const plan = planPackageCleanup(
    [
      version(3, "2026-11-03T00:00:00Z", [TREE("c")]),
      version(2, "2026-09-01T00:00:00Z", [REFERRER("a", ".att")], DIGEST("b")),
      version(1, "2026-09-01T00:00:00Z", [TREE("a")], DIGEST("a")),
    ],
    { now: NOW },
  );
  assert.deepEqual(summary(plan)[1].action, "delete");
  assert.equal(summary(plan)[2].action, "delete");
  assert.match(summary(plan)[2].reason, /subject digest sha256:aaaa+ is deleted in this run/);
});

test("referrers are kept when their subject is kept", () => {
  const plan = planPackageCleanup(
    [
      version(3, "2026-11-03T00:00:00Z", [TREE("c")]),
      version(2, "2026-09-01T00:00:00Z", [REFERRER("a")], DIGEST("b")),
      version(1, "2026-08-01T00:00:00Z", ["develop"], DIGEST("a")),
    ],
    { now: NOW },
  );
  assert.equal(summary(plan)[1].action, "keep");
  assert.equal(summary(plan)[2].action, "keep");
  assert.match(summary(plan)[2].reason, /subject digest sha256:aaaa+ is kept/);
});

test("referrers whose subject no longer exists are deleted", () => {
  const plan = planPackageCleanup(
    [
      version(2, "2026-11-03T00:00:00Z", [TREE("b")]),
      version(1, "2026-09-01T00:00:00Z", [REFERRER("f")], DIGEST("b")),
    ],
    { now: NOW },
  );
  assert.equal(summary(plan)[1].action, "delete");
  assert.match(summary(plan)[1].reason, /no longer exists in the package/);
});

test("referrers do not count toward the deploy window", () => {
  const versions = [];
  for (let day = 1; day <= 6; day += 1) {
    versions.push(version(day, `2026-09-0${day}T00:00:00Z`, [SHA40(String(day))], DIGEST(String(day))));
  }
  versions.push(version(20, "2026-09-01T00:00:00Z", [REFERRER("6")], DIGEST("f")));
  const plan = planPackageCleanup(versions, { now: NOW });
  assert.deepEqual(plan.delete.map((item) => item.id), [1]);
  assert.equal(summary(plan)[20].action, "keep");
});

test("a protected digest keeps a version and its referrer", () => {
  const protectedDigest = "sha256:238e0a0f3afe5f152e3d8b1de7a35452c016d68368e3bac24c5fde882869fca9";
  const plan = planPackageCleanup(
    [
      version(3, "2026-11-03T00:00:00Z", [TREE("c")]),
      version(2, "2026-09-01T00:00:00Z", [`sha256-${protectedDigest.slice(7)}`], DIGEST("b")),
      version(1, "2026-09-01T00:00:00Z", [TREE("a")], protectedDigest),
    ],
    {
      now: NOW,
      protectedDigests: [{ package: "voice-proxy", digest: protectedDigest, reason: "still pinned by a workload" }],
    },
  );
  assert.equal(summary(plan)[1].action, "keep");
  assert.match(summary(plan)[1].reason, /protected digest \(still pinned by a workload/);
  assert.equal(summary(plan)[2].action, "keep");
  assert.match(summary(plan)[2].reason, /referrer of protected digest/);
});

test("stale untagged versions are deleted", () => {
  const plan = planPackageCleanup(
    [
      version(3, "2026-11-02T00:00:00Z", [TREE("c")]),
      version(2, "2026-09-01T00:00:00Z", []),
      version(1, "2026-09-01T00:00:00Z", undefined),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.delete.map((item) => item.id), [2, 1]);
  assert.match(summary(plan)[1].reason, /untagged/);
});

test("unknown creation dates are kept", () => {
  const plan = planPackageCleanup(
    [
      version(2, "2026-11-03T00:00:00Z", [TREE("b")]),
      version(1, "not-a-date", [TREE("a")]),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.delete.map((item) => item.id), []);
  assert.match(summary(plan)[1].reason, /unknown creation date/);
});

test("the tie-break uses the newest id", () => {
  const same = "2026-09-01T00:00:00Z";
  const plan = planPackageCleanup(
    [
      version(7, same, [TREE("a")]),
      version(9, same, [TREE("b")]),
    ],
    { now: NOW },
  );
  assert.deepEqual(plan.keep.map((item) => item.id), [9]);
  assert.deepEqual(plan.delete.map((item) => item.id), [7]);
});

test("an empty package is a no-op", () => {
  const plan = planPackageCleanup([], { now: NOW });
  assert.equal(plan.newest, null);
  assert.deepEqual(plan.decisions, []);
});

test("the summary lists every decision and the dry-run mode", () => {
  const plan = planPackageCleanup(
    [
      version(2, "2026-11-03T00:00:00Z", [TREE("b")]),
      version(1, "2026-09-01T00:00:00Z", [TREE("a")]),
    ],
    { now: NOW },
  );
  const text = formatPackageSummary("scheduler", plan, { dryRun: true });
  assert.match(text, /GHCR cleanup \/ scheduler \(dry run\)/);
  assert.match(text, /`1` `tree-a+` — \*\*delete\*\*/);
  assert.match(text, /delete: 1, keep: 1/);
});

test("the CLI dry run reports the fixture decisions without GitHub", () => {
  const lines = [];
  const code = main(
    ["--fixture", path.join(HERE, "testdata", "ghcr-versions.json"), "--now", "2026-11-04T00:00:00Z"],
    (line) => lines.push(String(line)),
  );
  assert.equal(code, 0);
  const output = lines.join("\n");
  assert.match(output, /\*\*delete\*\*.*102|102.*\*\*delete\*\*/);
  assert.match(output, /dry run: 8 version\(s\) would be deleted/);
  assert.doesNotMatch(output, /103.*\*\*delete\*\*/);
  assert.doesNotMatch(output, /202.*\*\*delete\*\*/);
  assert.match(output, /303.*\*\*delete\*\*/);
  assert.match(output, /304.*\*\*delete\*\*/);
  assert.doesNotMatch(output, /115.*\*\*delete\*\*/);
});

test("the local CLI refuses to delete", () => {
  assert.throws(() => main(["--fixture", "unused.json", "--delete"]), /dry run only/);
  assert.throws(() => main([]), /--fixture is required/);
  assert.ok(fs.existsSync(path.join(HERE, "testdata", "ghcr-versions.json")));
});

test("digests pinned in deploy/home-apps are parsed per package", () => {
  const pins = pinnedDigests(
    [
      `  AGENT_HOST_IMAGE: "ghcr.io/proflyder/agent-host@${DIGEST("a")}"`,
      `  HOME_DEPLOY_IMAGE: "ghcr.io/proflyder/home-deploy@${DIGEST("b")}"`,
      `  AGAIN: "ghcr.io/proflyder/agent-host@${DIGEST("a")}"`,
      `  BUILD_ID: "f4a0e685ffec"`,
    ].join("\n"),
  );
  assert.deepEqual([...pins.keys()].sort(), ["agent-host", "home-deploy"]);
  assert.deepEqual(pins.get("agent-host"), [{ digest: DIGEST("a"), reason: `pinned in ${PINS_BRANCH}` }]);
});

test("pins with and without a tag are both parsed", () => {
  const pins = pinnedDigests(
    [
      `  AGENT_HOST_IMAGE: "ghcr.io/proflyder/agent-host:1.0.715@${DIGEST("a")}" # {"$imagepolicy": "flux-system:agent-host"}`,
      `  HERMES_IMAGE: "ghcr.io/proflyder/hermes@${DIGEST("b")}"`,
    ].join("\n"),
  );
  const reason = `pinned in ${PINS_BRANCH}`;
  assert.deepEqual(Object.fromEntries(pins), {
    "agent-host": [{ digest: DIGEST("a"), reason }],
    hermes: [{ digest: DIGEST("b"), reason }],
  });
});

test("a pinned digest is kept even beyond the deploy window", () => {
  const versions = [1, 2, 3, 4, 5, 6, 7].map((id) =>
    version(id, `2026-10-0${id}T00:00:00Z`, [`1.0.${id}`], DIGEST(String(id))),
  );
  const plan = planPackageCleanup(versions, {
    now: NOW,
    protectedDigests: [{ digest: DIGEST("1"), reason: "pinned in deploy/home-apps" }],
  });
  const first = plan.decisions.find((item) => item.id === 1);
  assert.equal(first.action, "keep");
  assert.match(first.reason, /pinned in deploy\/home-apps/);
  assert.equal(plan.decisions.find((item) => item.id === 2).action, "delete");
});

test("the latest tag of each ImagePolicy is kept", () => {
  const versions = [
    version(1, "2026-10-01T00:00:00Z", ["1.0.9"], DIGEST("1")),
    version(2, "2026-10-02T00:00:00Z", ["1.0.10"], DIGEST("2")),
    version(3, "2026-10-03T00:00:00Z", ["1.0.3"], DIGEST("3")),
    version(4, "2026-10-04T00:00:00Z", ["1.0.4"], DIGEST("4")),
    version(5, "2026-10-05T00:00:00Z", ["1.0.5"], DIGEST("5")),
    version(6, "2026-10-06T00:00:00Z", ["1.0.6"], DIGEST("6")),
    version(7, "2026-10-07T00:00:00Z", ["1.0.7"], DIGEST("7")),
    version(8, "2026-10-08T00:00:00Z", ["1.0.8"], DIGEST("8")),
  ];
  const patterns = [/^1\.0\.[0-9]+$/];
  assert.deepEqual([...policyLatestIds(versions, patterns)], [["2", "1.0.10"]]);
  const plan = planPackageCleanup(versions, { now: NOW, policyPatterns: patterns });
  const latest = plan.decisions.find((item) => item.id === 2);
  assert.equal(latest.action, "keep");
  assert.match(latest.reason, /latest ImagePolicy tag '1\.0\.10'/);
  assert.equal(plan.decisions.find((item) => item.id === 1).action, "delete");
});

test("the committed ImagePolicies map every home-apps package and the firmware", () => {
  const text = fs.readFileSync(path.join(HERE, "..", "..", IMAGE_POLICIES_PATH), "utf8");
  const patterns = imagePolicyPatterns(text);
  assert.ok(patterns.get("agent-host")[0].test("1.0.42"));
  assert.ok(!patterns.get("agent-host")[0].test("tree-x"));
  assert.ok(patterns.get("pulsar-firmware")[0].test("v0.5.12"));
});

test("the workflow script protects pins and refuses to run without them", async () => {
  const policiesText = [
    "kind: ImageRepository",
    "metadata:",
    "  name: agent-host",
    "spec:",
    "  image: ghcr.io/proflyder/agent-host",
    "---",
    "kind: ImagePolicy",
    "metadata:",
    "  name: agent-host",
    "spec:",
    "  imageRepositoryRef:",
    "    name: agent-host",
    "  filterTags:",
    "    pattern: '^1\\.0\\.[0-9]+$'",
  ].join("\n");
  const versions = [1, 2, 3, 4, 5, 6, 7].map((id) => ({
    id,
    name: DIGEST(String(id)),
    created_at: `2026-10-0${id}T00:00:00Z`,
    metadata: { container: { tags: [`1.0.${id}`] } },
  }));
  const requested = [];
  const github = {
    paginate: async (_, { package_name: name }) => (name === "agent-host" ? versions : []),
    rest: {
      packages: {
        getAllPackageVersionsForPackageOwnedByUser: () => {},
        deletePackageVersionForUser: async () => {},
      },
      repos: {
        getContent: async (args) => {
          requested.push(args);
          const text = `  AGENT_HOST_IMAGE: "ghcr.io/proflyder/agent-host:1.0.1@${DIGEST("1")}"`;
          return { data: { content: Buffer.from(text).toString("base64") } };
        },
      },
    },
  };
  const lines = [];
  const core = {
    info: (line) => lines.push(line),
    warning: () => {},
    summary: { addRaw() { return this; }, write: async () => {} },
  };
  const context = { repo: { owner: "o", repo: "r" }, payload: {} };
  await runGithubScript({ core, github, context, env: { DRY_RUN: "true" }, policiesText });
  assert.deepEqual(requested, [{ owner: "o", repo: "r", path: PINS_PATH, ref: PINS_BRANCH }]);
  assert.ok(lines.some((line) => /agent-host 1 \[1\.0\.1\] keep: protected digest \(pinned in deploy\/home-apps\)/.test(line)));
  assert.ok(lines.some((line) => /agent-host 2 \[1\.0\.2\] delete/.test(line)));
  const missing = { ...github, rest: { ...github.rest, repos: { getContent: async () => ({ data: {} }) } } };
  await assert.rejects(
    runGithubScript({ core, github: missing, context, env: { DRY_RUN: "true" }, policiesText }),
    /has no content/,
  );
});

function registry(indexes) {
  const requests = [];
  const fetchImpl = async (url, { headers }) => {
    requests.push({ url, authorization: headers.Authorization });
    if (url.startsWith("https://ghcr.io/token?")) {
      return { ok: true, json: async () => ({ token: "pull" }) };
    }
    const digest = url.split("/manifests/")[1];
    const children = indexes[digest];
    return children
      ? { ok: true, json: async () => ({ manifests: children.map((child) => ({ digest: child })) }) }
      : { ok: false, status: 502 };
  };
  return { fetchImpl, requests };
}

const attested = [
  version(5, "2026-11-03T00:00:00Z", ["1.0.5"], DIGEST("5")),
  version(1, "2026-09-01T00:00:00Z", ["1.0.1"], DIGEST("1")),
  version(2, "2026-09-01T00:00:00Z", [REFERRER("1")], DIGEST("2")),
  version(3, "2026-09-01T00:00:00Z", [], DIGEST("3")),
  version(4, "2026-09-01T00:00:00Z", [], DIGEST("4")),
];

test("the untagged attestation behind a kept index is kept, other untagged versions go", async () => {
  const { fetchImpl, requests } = registry({
    [DIGEST("5")]: [],
    [DIGEST("1")]: [],
    [DIGEST("2")]: [DIGEST("3")],
  });
  const plan = await planWithIndexes(attested, { now: NOW }, (digests) =>
    indexChildren({ fetchImpl, token: "t", owner: "o", packageName: "p", digests }),
  );
  assert.equal(summary(plan)[3].action, "keep");
  assert.match(summary(plan)[3].reason, /listed by kept index sha256:2/);
  assert.deepEqual(plan.delete.map((item) => item.id), [4]);
  assert.ok(requests.slice(1).every((request) => request.authorization === "Bearer pull"));
});

test("an unreadable index stops the cleanup instead of deleting its attestation", async () => {
  const { fetchImpl } = registry({});
  await assert.rejects(
    planWithIndexes(attested, { now: NOW }, (digests) =>
      indexChildren({ fetchImpl, token: "t", owner: "o", packageName: "p", digests }),
    ),
    /HTTP 502/,
  );
});
