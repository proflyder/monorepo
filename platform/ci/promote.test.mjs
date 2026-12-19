import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import {
  expandTags,
  formatNativeSummary,
  formatPrebuilt,
  formatSummary,
  githubRepositoryFor,
  imageRef,
  manifestContent,
  nativeSignerIdentityPattern,
  parseDigest,
  planNativePromotion,
  readTagAfterWrite,
  planPromotion,
  preparePrHead,
  pullRequestForCommit,
  pullRequestNumber,
  readHistory,
  resolvePrHeadDelta,
  resolveUnitHistory,
  resolveNativeHistory,
  deltaAffectsUnit,
  runNativePromotion,
  runPromotion,
  sameManifestContent,
  signerIdentityPattern,
  treeTag,
  verifyArgs,
  verifyNativeReleases,
  verifyReleaseVersion,
  VERSION_ANNOTATION,
} from "./promote.mjs";

const TREE = "a".repeat(40);
const COMMIT = "b".repeat(40);
const REPO = "acme/home-lab";
const DIGEST_A = "sha256:" + "1".repeat(64);
const DIGEST_B = "sha256:" + "2".repeat(64);
const DIGEST_C = "sha256:" + "3".repeat(64);

function recorder(handlers) {
  const calls = [];
  const exec = (command, args) => {
    calls.push([command, ...args]);
    for (const [match, reply] of handlers) {
      if (match(command, args)) {
        if (reply instanceof Error) {
          throw reply;
        }
        return typeof reply === "function" ? reply(command, args) : reply;
      }
    }
    throw new Error(`unexpected command: ${command} ${args.join(" ")}`);
  };
  return { calls, exec };
}

function isDigestOf(ref, digest) {
  return (command, args) => command === "crane" && args[0] === "digest" && args[1] === ref;
}

const isCraneDigest = (command, args) => command === "crane" && args[0] === "digest";
const isCraneLs = (command, args) => command === "crane" && args[0] === "ls";
const isCraneTag = (command, args) => command === "crane" && args[0] === "tag";
const isGhVerify = (command) => command === "gh";

function tagsWritten(calls) {
  return calls.filter(([command, action]) => command === "crane" && action === "tag");
}

test("treeTag requires the full git tree hash", () => {
  assert.equal(treeTag(TREE), `tree-${TREE}`);
  assert.throws(() => treeTag(""), /tree must be/);
  assert.throws(() => treeTag("abc123"), /tree must be/);
  assert.throws(() => treeTag("A".repeat(40)), /tree must be/);
});

test("imageRef only accepts an image component, never a path", () => {
  assert.equal(imageRef("ha-bridge"), "ghcr.io/proflyder/ha-bridge");
  assert.throws(() => imageRef("../evil"), /invalid image name/);
  assert.throws(() => imageRef("a/b"), /invalid image name/);
  assert.throws(() => imageRef(""), /invalid image name/);
});

test("parseDigest accepts only a full sha256 digest", () => {
  assert.equal(parseDigest(` ${DIGEST_A}\n`), DIGEST_A);
  assert.equal(parseDigest("sha256:abc"), null);
  assert.equal(parseDigest(""), null);
  assert.equal(parseDigest("sha512:" + "1".repeat(64)), null);
});

test("signer pattern is bound to the caller repository and CI workflows", () => {
  const pattern = signerIdentityPattern(REPO);
  assert.equal(
    pattern,
    "^https://github\\.com/acme/home-lab/\\.github/workflows/(ci|_images|_unit|_python|_attest)\\.yml@",
  );
  const regex = new RegExp(pattern);
  assert.ok(regex.test("https://github.com/acme/home-lab/.github/workflows/_attest.yml@refs/pull/7/merge"));
  assert.ok(regex.test("https://github.com/acme/home-lab/.github/workflows/_unit.yml@refs/pull/7/merge"));
  assert.ok(regex.test("https://github.com/acme/home-lab/.github/workflows/_images.yml@refs/pull/7/merge"));
  assert.ok(regex.test("https://github.com/acme/home-lab/.github/workflows/ci.yml@refs/pull/7/merge"));
  assert.ok(!regex.test("https://github.com/acme/home-lab/.github/workflows/deploy-home.yml@refs/heads/develop"));
  assert.ok(!regex.test("https://github.com/evil/home-lab/.github/workflows/ci.yml@refs/pull/7/merge"));
  assert.throws(() => signerIdentityPattern("nope"), /invalid GitHub repository/);
});

test("verify args pin repository and the signing workflow identity", () => {
  const args = verifyArgs({ repository: REPO, reference: `ghcr.io/proflyder/scheduler@${DIGEST_A}` });
  assert.deepEqual(args.slice(0, 2), ["attestation", "verify"]);
  assert.equal(args[2], `oci://ghcr.io/proflyder/scheduler@${DIGEST_A}`);
  assert.deepEqual(args.slice(3, 5), ["--repo", REPO]);
  assert.equal(args[5], "--cert-identity-regex");
  assert.equal(args[6], signerIdentityPattern(REPO));
  assert.ok(!args.includes("--signer-repo"));
});

test("an existing, attested tree image is promoted without rebuilding", () => {
  const treeRef = `ghcr.io/proflyder/scheduler:tree-${TREE}`;
  const digestRef = `ghcr.io/proflyder/scheduler@${DIGEST_A}`;
  const { calls, exec } = recorder([
    [isDigestOf(treeRef), DIGEST_A],
    [isGhVerify, ""],
    [isCraneTag, ""],
    [isCraneDigest, DIGEST_A],
  ]);

  const result = planPromotion({
    images: ["scheduler"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
  });

  assert.equal(result.mode, "prebuilt");
  assert.deepEqual(result.digests, { scheduler: DIGEST_A });
  assert.deepEqual(tagsWritten(calls), [
    ["crane", "tag", digestRef, COMMIT],
    ["crane", "tag", digestRef, "develop"],
  ]);
  const firstTag = calls.findIndex(([command, action]) => command === "crane" && action === "tag");
  const verify = calls.findIndex(([command]) => command === "gh");
  assert.ok(verify >= 0 && verify < firstTag);
  assert.equal(result.decisions[0].status, "promoted");
  assert.deepEqual(
    calls.filter(([command, action]) => command === "crane" && action === "digest")
      .map((call) => call[2])
      .slice(1),
    [`ghcr.io/proflyder/scheduler:${COMMIT}`, "ghcr.io/proflyder/scheduler:develop"],
  );
});

test("a missing tree tag falls back to the build path", () => {
  const treeRef = `ghcr.io/proflyder/mcp-gateway:tree-${TREE}`;
  const { calls, exec } = recorder([
    [isDigestOf(treeRef), new Error("MANIFEST_UNKNOWN: manifest unknown")],
  ]);
  const result = planPromotion({
    images: ["mcp-gateway"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
  });
  assert.equal(result.mode, "build");
  assert.deepEqual(result.digests, {});
  assert.equal(result.decisions[0].status, "missing");
  assert.match(result.decisions[0].detail, /MANIFEST_UNKNOWN/);
  assert.equal(tagsWritten(calls).length, 0);
});

test("readHistory parses first-parent commit/tree pairs newest-first", () => {
  const older = "c".repeat(40);
  const olderTree = "d".repeat(40);
  const seen = [];
  const exec = (command, args) => {
    seen.push([command, ...args]);
    return `${COMMIT} ${TREE}\n${older} ${olderTree}\n`;
  };
  assert.deepEqual(readHistory(exec, 25), [
    { commit: COMMIT, tree: TREE },
    { commit: older, tree: olderTree },
  ]);
  assert.deepEqual(seen[0], [
    "git",
    "log",
    "--first-parent",
    "-n25",
    "--format=%H %T",
    "HEAD",
  ]);
  assert.throws(() => readHistory(() => "not a pair\n"), /invalid history entry/);
});

test("history search finds the newest verified tree when the current tree has none", () => {
  const olderCommit = "c".repeat(40);
  const olderTree = "d".repeat(40);
  const olderTag = `tree-${olderTree}`;
  const ref = "ghcr.io/proflyder/scheduler";
  const { calls, exec } = recorder([
    [isCraneLs, `develop\nlatest\nsha-${olderCommit.slice(0, 12)}\n${olderTag}\n`],
    [isDigestOf(`${ref}:tree-${TREE}`), new Error("MANIFEST_UNKNOWN: manifest unknown")],
    [isDigestOf(`${ref}:${olderTag}`), DIGEST_A],
    [isGhVerify, ""],
    [isCraneTag, ""],
    [isCraneDigest, DIGEST_A],
  ]);

  const result = planPromotion({
    images: ["scheduler"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    history: [
      { commit: COMMIT, tree: TREE },
      { commit: "e".repeat(40), tree: "f".repeat(40) },
      { commit: olderCommit, tree: olderTree },
    ],
    allowHistory: true,
  });

  assert.equal(result.mode, "prebuilt");
  assert.deepEqual(result.digests, { scheduler: DIGEST_A });
  assert.equal(result.decisions[0].status, "promoted");
  assert.equal(result.decisions[0].source, olderCommit);
  assert.deepEqual(tagsWritten(calls), [
    ["crane", "tag", `${ref}@${DIGEST_A}`, COMMIT],
    ["crane", "tag", `${ref}@${DIGEST_A}`, "develop"],
  ]);
  assert.match(formatSummary(result), new RegExp(`from ${olderCommit.slice(0, 12)}`));
});

test("sibling images resolve from history and are never tagged", () => {
  const olderCommit = "c".repeat(40);
  const olderTree = "d".repeat(40);
  const olderTag = `tree-${olderTree}`;
  const scheduler = "ghcr.io/proflyder/scheduler";
  const bridge = "ghcr.io/proflyder/ha-bridge";
  const { calls, exec } = recorder([
    [isCraneLs, `${olderTag}\n`],
    [isDigestOf(`${scheduler}:tree-${TREE}`), DIGEST_A],
    [isDigestOf(`${bridge}:tree-${TREE}`), new Error("MANIFEST_UNKNOWN: manifest unknown")],
    [isDigestOf(`${bridge}:${olderTag}`), DIGEST_B],
    [isGhVerify, ""],
    [isCraneTag, ""],
    [isCraneDigest, DIGEST_A],
  ]);

  const result = planPromotion({
    images: ["scheduler"],
    optionalImages: ["ha-bridge"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    history: [{ commit: olderCommit, tree: olderTree }],
  });

  assert.equal(result.mode, "prebuilt");
  assert.deepEqual(result.digests, { scheduler: DIGEST_A, "ha-bridge": DIGEST_B });
  const sibling = result.decisions.find((decision) => decision.image === "ha-bridge");
  assert.equal(sibling.status, "reused");
  assert.equal(sibling.optional, true);
  assert.equal(sibling.source, olderCommit);
  assert.deepEqual(
    tagsWritten(calls).map((call) => call[2]),
    [`${scheduler}@${DIGEST_A}`, `${scheduler}@${DIGEST_A}`],
  );
});

test("failed provenance verification falls back and tags nothing", () => {
  const treeRef = `ghcr.io/proflyder/wakegrant:tree-${TREE}`;
  const { calls, exec } = recorder([
    [isDigestOf(treeRef), DIGEST_A],
    [isGhVerify, new Error("no attestations found")],
  ]);
  const result = planPromotion({
    images: ["wakegrant"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
  });
  assert.equal(result.mode, "build");
  assert.equal(result.decisions[0].status, "unverified");
  assert.equal(tagsWritten(calls).length, 0);
});

test("one unusable image falls back for the whole unit before any tag", () => {
  const okRef = `ghcr.io/proflyder/scheduler:tree-${TREE}`;
  const badRef = `ghcr.io/proflyder/ha-bridge:tree-${TREE}`;
  const { calls, exec } = recorder([
    [isDigestOf(okRef), DIGEST_A],
    [isDigestOf(badRef), DIGEST_B],
    [
      isGhVerify,
      (command, args) => {
        if (String(args[2]).includes("ha-bridge")) {
          throw new Error("certificate identity mismatch");
        }
        return "";
      },
    ],
  ]);
  const result = planPromotion({
    images: ["scheduler", "ha-bridge"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
  });
  assert.equal(result.mode, "build");
  assert.deepEqual(
    result.decisions.map((decision) => [decision.image, decision.status]),
    [["scheduler", "verified"], ["ha-bridge", "unverified"]],
  );
  assert.equal(tagsWritten(calls).length, 0);
});

test("a tag that resolves to a different digest falls back", () => {
  const treeRef = `ghcr.io/proflyder/currency-bot:tree-${TREE}`;
  const repoRef = "ghcr.io/proflyder/currency-bot";
  const { calls, exec } = recorder([
    [isDigestOf(treeRef), DIGEST_A],
    [isGhVerify, ""],
    [isCraneTag, ""],
    [isCraneDigest, DIGEST_B],
  ]);
  const result = planPromotion({
    images: ["currency-bot"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
  });
  assert.equal(result.mode, "build");
  assert.equal(result.decisions[0].status, "tag-failed");
  assert.match(result.decisions[0].detail, /resolves to/);
  assert.ok(tagsWritten(calls).some((call) => call[2] === `${repoRef}@${DIGEST_A}`));
});

test("invalid input fails the step instead of falling back", () => {
  const exec = () => {
    throw new Error("no command may run");
  };
  assert.throws(
    () => planPromotion({ images: ["scheduler"], tree: "short", commit: COMMIT, repository: REPO, exec }),
    /tree must be/,
  );
  assert.throws(
    () => planPromotion({ images: [], tree: TREE, commit: COMMIT, repository: REPO, exec }),
    /no images to promote/,
  );
  assert.throws(
    () => planPromotion({ images: ["scheduler"], tree: TREE, commit: "HEAD", repository: REPO, exec }),
    /commit must be/,
  );
  assert.throws(
    () => planPromotion({ images: ["scheduler"], tree: TREE, commit: COMMIT, repository: "", exec }),
    /invalid GitHub repository/,
  );
});

test("the workflow contract: promoted digests land in GITHUB_OUTPUT/ENV", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "promote-"));
  const output = path.join(dir, "output");
  const envFile = path.join(dir, "env");
  const summaryFile = path.join(dir, "summary");
  const treeRef = `ghcr.io/proflyder/scheduler:tree-${TREE}`;
  const { exec } = recorder([
    [isDigestOf(treeRef), DIGEST_A],
    [isGhVerify, ""],
    [isCraneTag, ""],
    [isCraneDigest, DIGEST_A],
  ]);
  try {
    const result = runPromotion({
      args: { images: ["scheduler"], tree: TREE, commit: COMMIT, repository: REPO },
      exec,
      env: {
        GITHUB_REPOSITORY: REPO,
        GITHUB_OUTPUT: output,
        GITHUB_ENV: envFile,
        GITHUB_STEP_SUMMARY: summaryFile,
      },
      log: () => {},
    });
    assert.equal(result.mode, "prebuilt");
    assert.equal(
      fs.readFileSync(output, "utf8"),
      `prebuilt_digests=scheduler=${DIGEST_A}\nmode=prebuilt\n`,
    );
    assert.equal(fs.readFileSync(envFile, "utf8"), "IMAGE_PROMOTION=prebuilt\n");
    assert.match(fs.readFileSync(summaryFile, "utf8"), /path: `prebuilt`/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("an unavailable tree emits an empty digest list and mode=build (deploy refuses)", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "promote-"));
  const output = path.join(dir, "output");
  const envFile = path.join(dir, "env");
  const { exec } = recorder([
    [(command, args) => command === "crane" && args[0] === "digest",
      new Error("MANIFEST_UNKNOWN")],
  ]);
  try {
    const result = runPromotion({
      args: { images: ["scheduler"], tree: TREE, commit: COMMIT, repository: REPO },
      exec,
      env: { GITHUB_OUTPUT: output, GITHUB_ENV: envFile },
      log: () => {},
    });
    assert.equal(result.mode, "build");
    assert.equal(fs.readFileSync(output, "utf8"), "prebuilt_digests=\nmode=build\n");
    assert.equal(fs.readFileSync(envFile, "utf8"), "IMAGE_PROMOTION=build\n");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("native signer pattern is bound to ci/_native and the repository", () => {
  const pattern = nativeSignerIdentityPattern(REPO);
  const regex = new RegExp(pattern);
  assert.ok(regex.test("https://github.com/acme/home-lab/.github/workflows/_native.yml@refs/pull/7/merge"));
  assert.ok(regex.test("https://github.com/acme/home-lab/.github/workflows/ci.yml@refs/pull/7/merge"));
  assert.ok(!regex.test("https://github.com/acme/home-lab/.github/workflows/deploy-home.yml@refs/heads/develop"));
  assert.ok(!regex.test("https://github.com/evil/home-lab/.github/workflows/_native.yml@refs/pull/7/merge"));
});

test("native tag templates expand version and commit", () => {
  assert.deepEqual(
    expandTags(["{version}", "sha-{commit12}", "latest"], { version: "v0.5.1008", commit: COMMIT }),
    ["v0.5.1008", "sha-bbbbbbbbbbbb", "latest"],
  );
  assert.deepEqual(expandTags(["latest"], { version: "1.2.3", commit: COMMIT }), ["latest"]);
  assert.throws(() => expandTags([], { version: "v1.2.3", commit: COMMIT }), /no publish tags/);
  assert.throws(() => expandTags(["latest"], { version: "nope", commit: COMMIT }), /version must be/);
  assert.throws(() => expandTags(["bad tag"], { version: "v1.2.3", commit: COMMIT }), /invalid publish tag/);
});

function nativeHandlers({ ref, tree, digest, existing = {}, manifests = {}, candidate = null }) {
  const treeRef = `${ref}:tree-${tree}`;
  const tagged = new Map();
  const candidateManifest = candidate || artifactManifest();
  const tagOf = (args) => String(args[args.length - 1]).slice(
    String(args[args.length - 1]).lastIndexOf(":") + 1,
  );
  return [
    [
      (command, args) => command === "crane" && args[0] === "digest" && args[1] === treeRef,
      digest,
    ],
    [isGhVerify, ""],
    [
      isCraneTag,
      (command, args) => {
        const source = String(args[1]).slice(String(args[1]).lastIndexOf("@") + 1);
        tagged.set(tagOf(args), parseDigest(source) || digest);
        return "";
      },
    ],
    [
      (command, args) => command === "crane" && args[0] === "digest",
      (command, args) => {
        const tag = tagOf(args);
        if (tagged.has(tag)) {
          return tagged.get(tag);
        }
        if (Object.hasOwn(existing, tag)) {
          const value = existing[tag];
          if (value instanceof Error) throw value;
          return value;
        }
        throw new Error("MANIFEST_UNKNOWN: manifest unknown");
      },
    ],
    [
      (command, args) => command === "crane" && args[0] === "manifest",
      (command, args) => {
        const target = String(args[1]);
        if (target === `${ref}@${digest}`) {
          return candidateManifest;
        }
        const tag = target.slice(target.lastIndexOf(":") + 1);
        if (Object.hasOwn(manifests, tag)) {
          const value = manifests[tag];
          if (value instanceof Error) throw value;
          return value;
        }
        throw new Error("MANIFEST_UNKNOWN: manifest unknown");
      },
    ],
  ];
}

const LAYER_DIGESTS = {
  "HomeKompLogon.dll": `sha256:${"d".repeat(64)}`,
  "cp-selftest.exe": `sha256:${"e".repeat(64)}`,
  SHA256SUMS: `sha256:${"a".repeat(64)}`,
};

function artifactManifest({
  artifactType = "application/vnd.example.windows-logon-provider.v1",
  layerDigests = LAYER_DIGESTS,
  annotations = { "org.opencontainers.image.created": "2026-01-01T00:00:00Z" },
} = {}) {
  return JSON.stringify({
    schemaVersion: 2,
    mediaType: "application/vnd.oci.image.manifest.v1+json",
    artifactType,
    config: {
      mediaType: "application/vnd.oci.empty.v1+json",
      digest: `sha256:${"0".repeat(64)}`,
      size: 2,
    },
    layers: Object.entries(layerDigests).map(([title, layerDigest]) => ({
      mediaType:
        title.endsWith(".dll") || title.endsWith(".exe")
          ? "application/vnd.microsoft.portable-executable"
          : "text/plain",
      digest: layerDigest,
      size: 123,
      annotations: { "org.opencontainers.image.title": title },
    })),
    annotations,
  });
}

test("native artifact is promoted to version and latest without rebuilding", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { calls, exec } = recorder(
    nativeHandlers({ ref, tree: TREE, digest: DIGEST_A, existing: { latest: DIGEST_B } }),
  );
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "v0.5.1008",
    tags: ["{version}", "latest"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.digest, DIGEST_A);
  assert.deepEqual(tagsWritten(calls), [
    ["crane", "tag", `${ref}@${DIGEST_A}`, "v0.5.1008"],
    ["crane", "tag", `${ref}@${DIGEST_A}`, "latest"],
  ]);
  assert.equal(result.decisions.find((item) => item.tag === "latest").status, "moved");
  assert.equal(result.decisions.find((item) => item.tag === "v0.5.1008").status, "tagged");
});

test("a fresh sha tag that GHCR does not serve yet is read again until it settles", () => {
  const ref = "ghcr.io/proflyder/bulb-engine-windows";
  const handlers = nativeHandlers({ ref, tree: TREE, digest: DIGEST_A });
  const sha = `sha-${COMMIT.slice(0, 12)}`;
  const tagged = new Set();
  let lagging = 2;
  const pauses = [];
  const { exec } = recorder([
    [
      (command, args) => {
        if (command === "crane" && args[0] === "tag") {
          tagged.add(args[2]);
        }
        return false;
      },
      "",
    ],
    [
      (command, args) =>
        command === "crane" &&
        args[0] === "digest" &&
        args[1] === `${ref}:${sha}` &&
        tagged.has(sha) &&
        lagging > 0,
      () => {
        lagging -= 1;
        throw new Error("MANIFEST_UNKNOWN: manifest unknown");
      },
    ],
    ...handlers,
  ]);
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "0.1.62",
    tags: ["{version}", "sha-{commit12}"],
    githubRepository: REPO,
    exec,
    pause: (ms) => pauses.push(ms),
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.decisions.find((item) => item.tag === sha).status, "tagged");
  assert.deepEqual(pauses, [1000, 2000]);
});

test("readTagAfterWrite gives up with the registry error after the last delay", () => {
  const pauses = [];
  const exec = () => {
    throw new Error("MANIFEST_UNKNOWN: manifest unknown");
  };
  assert.throws(
    () =>
      readTagAfterWrite(exec, "ghcr.io/proflyder/x:sha-1", {
        pause: (ms) => pauses.push(ms),
        delays: [5, 10],
      }),
    /MANIFEST_UNKNOWN/,
  );
  assert.deepEqual(pauses, [5, 10]);
});

test("a missing native tree tag is not deployable (no build path)", () => {
  const ref = "ghcr.io/proflyder/windows-logon-provider";
  const { calls, exec } = recorder([
    [
      (command, args) => command === "crane" && args[0] === "digest",
      new Error("MANIFEST_UNKNOWN: manifest unknown"),
    ],
  ]);
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "1.2.3",
    tags: ["{version}", "sha-{commit12}"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(result.mode, "build");
  assert.equal(result.decisions[0].status, "missing");
  assert.equal(tagsWritten(calls).length, 0);
  assert.match(formatNativeSummary(result), /not deployable: .*DECISIONS 36/);
});

test("runNativePromotion fails the deploy step instead of building", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "promote-native-"));
  const summaryFile = path.join(dir, "summary");
  const { exec } = recorder([
    [
      (command, args) => command === "crane" && args[0] === "digest",
      new Error("MANIFEST_UNKNOWN: manifest unknown"),
    ],
  ]);
  try {
    assert.throws(
      () =>
        runNativePromotion({
          args: { repository: ref, tree: TREE, commit: COMMIT, version: "v0.5.1008", tags: ["{version}"] },
          exec,
          env: { GITHUB_REPOSITORY: REPO, GITHUB_STEP_SUMMARY: summaryFile },
          log: () => {},
        }),
      /the pull request must publish tree-<hash>.*re-run PR CI/s,
    );
    assert.match(fs.readFileSync(summaryFile, "utf8"), /not deployable/);
    assert.match(fs.readFileSync(summaryFile, "utf8"), /does not build/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("unverified native provenance falls back and tags nothing", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { calls, exec } = recorder([
    [
      (command, args) => command === "crane" && args[0] === "digest",
      DIGEST_A,
    ],
    [isGhVerify, new Error("no attestations found")],
  ]);
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "v0.5.1008",
    tags: ["{version}", "latest"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(result.mode, "build");
  assert.equal(result.decisions[0].status, "unverified");
  assert.equal(tagsWritten(calls).length, 0);
});

test("the version guard accepts an unused computed version", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      candidate: artifactManifest({
        annotations: { [VERSION_ANNOTATION]: "v0.6.55" },
      }),
    }),
  );
  const result = verifyReleaseVersion({ repository: ref, tree: TREE, exec });
  assert.equal(result.version, "v0.6.55");
  assert.equal(result.status, "available");
  assert.equal(result.digest, DIGEST_A);
  assert.equal(tagsWritten(calls).length, 0);
});

test("the version guard refuses a reused version with different content", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const changed = artifactManifest({
    layerDigests: { ...LAYER_DIGESTS, "pulsar-aarch64.bin": `sha256:${"9".repeat(64)}` },
  });
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "v0.6.54": DIGEST_B },
      manifests: { "v0.6.54": changed },
      candidate: artifactManifest({
        annotations: { [VERSION_ANNOTATION]: "v0.6.54" },
      }),
    }),
  );
  assert.throws(
    () => verifyReleaseVersion({ repository: ref, tree: TREE, exec }),
    /v0\.6\.54 is already published with different content.*VERSION floor/s,
  );
  assert.equal(tagsWritten(calls).length, 0);
});

test("the version guard accepts a rebuilt tree with identical content", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "v0.6.54": DIGEST_B },
      manifests: { "v0.6.54": artifactManifest() },
      candidate: artifactManifest({
        annotations: { [VERSION_ANNOTATION]: "v0.6.54" },
      }),
    }),
  );
  const result = verifyReleaseVersion({ repository: ref, tree: TREE, exec });
  assert.equal(result.status, "unchanged");
  assert.equal(result.digest, DIGEST_B);
});

test("the version guard requires the published tree tag and its version annotation", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const missing = recorder([
    [(command, args) => command === "crane" && args[0] === "digest", new Error("MANIFEST_UNKNOWN")],
  ]);
  assert.throws(
    () => verifyReleaseVersion({ repository: ref, tree: TREE, exec: missing.exec }),
    /tree-.* is not published/,
  );
  const unannotated = recorder(
    nativeHandlers({ ref, tree: TREE, digest: DIGEST_A, candidate: artifactManifest() }),
  );
  assert.throws(
    () => verifyReleaseVersion({ repository: ref, tree: TREE, exec: unannotated.exec }),
    /no usable org\.opencontainers\.image\.version annotation/,
  );
});

test("verifyNativeReleases checks only publishing units and reports every failure", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const other = "ghcr.io/proflyder/windows-logon-provider";
  const changed = artifactManifest({
    layerDigests: { ...LAYER_DIGESTS, "pulsar-aarch64.bin": `sha256:${"9".repeat(64)}` },
  });
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "v0.6.54": DIGEST_B },
      manifests: { "v0.6.54": changed },
      candidate: artifactManifest({
        annotations: { [VERSION_ANNOTATION]: "v0.6.54" },
      }),
    }),
  );
  const lines = [];
  assert.throws(
    () =>
      verifyNativeReleases({
        units: [
          { id: "pulsar", publish: true, publish_repository: ref },
          { id: "logon-provider", publish: false, publish_repository: other },
        ],
        tree: TREE,
        exec,
        log: (line) => lines.push(line),
      }),
    (error) => {
      assert.match(error.message, /refused 1 native unit\(s\)/);
      assert.ok(error.message.includes(`pulsar: ${ref}:v0.6.54`));
      return true;
    },
  );
  assert.equal(lines.length, 0);
  assert.equal(
    calls.some(([command, ...args]) => command === "crane" && String(args[1]).includes(other)),
    false,
  );
});

test("an existing version tag with different layer content is refused", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const changed = artifactManifest({
    layerDigests: { ...LAYER_DIGESTS, "pulsar-aarch64.bin": `sha256:${"9".repeat(64)}` },
  });
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "v0.5.1008": DIGEST_B },
      manifests: { "v0.5.1008": changed },
    }),
  );
  assert.throws(
    () =>
      planNativePromotion({
        repository: ref,
        tree: TREE,
        commit: COMMIT,
        version: "v0.5.1008",
        tags: ["{version}", "latest"],
        githubRepository: REPO,
        exec,
      }),
    /already exists with .*immutable by content/,
  );
  assert.equal(tagsWritten(calls).length, 0);
});

test("identical content with different annotations is a no-op", () => {
  const ref = "ghcr.io/proflyder/windows-logon-provider";
  const candidate = artifactManifest({
    annotations: {
      "org.opencontainers.image.created": "2026-02-02T00:00:00Z",
      "org.opencontainers.image.revision": COMMIT,
    },
  });
  const existingManifest = artifactManifest({
    annotations: {
      "org.opencontainers.image.created": "2026-01-01T00:00:00Z",
      "org.opencontainers.image.revision": "c".repeat(40),
    },
  });
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "1.2.3": DIGEST_B, "sha-bbbbbbbbbbbb": DIGEST_B },
      manifests: { "1.2.3": existingManifest, "sha-bbbbbbbbbbbb": existingManifest },
      candidate,
    }),
  );
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "1.2.3",
    tags: ["{version}", "sha-{commit12}"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.digest, DIGEST_B);
  assert.equal(tagsWritten(calls).length, 0);
  const kept = result.decisions.filter((item) => item.status === "unchanged");
  assert.deepEqual(kept.map((item) => item.tag), ["1.2.3", "sha-bbbbbbbbbbbb"]);
  for (const item of kept) {
    assert.equal(item.digest, DIGEST_B);
    assert.match(item.detail, /already published with identical content/);
  }
  assert.match(formatNativeSummary(result), /already published with identical content/);
});

test("latest follows the kept version tag digest, not the candidate", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const candidate = artifactManifest({
    annotations: { "org.opencontainers.image.created": "2026-02-02T00:00:00Z" },
  });
  const existingManifest = artifactManifest({
    annotations: { "org.opencontainers.image.created": "2026-01-01T00:00:00Z" },
  });
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "v0.5.1008": DIGEST_B, latest: DIGEST_C },
      manifests: { "v0.5.1008": existingManifest },
      candidate,
    }),
  );
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "v0.5.1008",
    tags: ["{version}", "latest"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.digest, DIGEST_B);
  assert.deepEqual(tagsWritten(calls), [["crane", "tag", `${ref}@${DIGEST_B}`, "latest"]]);
  assert.equal(result.decisions.find((item) => item.tag === "latest").status, "moved");
  assert.equal(result.decisions.find((item) => item.tag === "latest").digest, DIGEST_B);
});

test("latest is unchanged when it already points at the kept version digest", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const existingManifest = artifactManifest();
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "v0.5.1008": DIGEST_B, latest: DIGEST_B },
      manifests: { "v0.5.1008": existingManifest },
    }),
  );
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "v0.5.1008",
    tags: ["{version}", "latest"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(tagsWritten(calls).length, 0);
  assert.equal(result.decisions.find((item) => item.tag === "latest").status, "unchanged");
});

test("a sha tag follows the same content identity rule", () => {
  const ref = "ghcr.io/proflyder/windows-logon-provider";
  const changed = artifactManifest({
    layerDigests: { ...LAYER_DIGESTS, SHA256SUMS: `sha256:${"8".repeat(64)}` },
  });
  {
    const { calls, exec } = recorder(
      nativeHandlers({
        ref,
        tree: TREE,
        digest: DIGEST_A,
        existing: { "sha-bbbbbbbbbbbb": DIGEST_B },
        manifests: { "sha-bbbbbbbbbbbb": artifactManifest() },
      }),
    );
    const result = planNativePromotion({
      repository: ref,
      tree: TREE,
      commit: COMMIT,
      version: "1.2.3",
      tags: ["sha-{commit12}"],
      githubRepository: REPO,
      exec,
    });
    assert.equal(result.mode, "promoted");
    assert.equal(tagsWritten(calls).length, 0);
    assert.equal(result.decisions.find((item) => item.tag === "sha-bbbbbbbbbbbb").status, "unchanged");
  }
  {
    const { exec } = recorder(
      nativeHandlers({
        ref,
        tree: TREE,
        digest: DIGEST_A,
        existing: { "sha-bbbbbbbbbbbb": DIGEST_B },
        manifests: { "sha-bbbbbbbbbbbb": changed },
      }),
    );
    assert.throws(
      () =>
        planNativePromotion({
          repository: ref,
          tree: TREE,
          commit: COMMIT,
          version: "1.2.3",
          tags: ["sha-{commit12}"],
          githubRepository: REPO,
          exec,
        }),
      /already exists with .*immutable by content/,
    );
  }
});

test("manifestContent compares ordered layer identity and artifact type", () => {
  const base = manifestContent(artifactManifest());
  assert.equal(base.artifactType, "application/vnd.example.windows-logon-provider.v1");
  assert.deepEqual(base.layers.map((layer) => layer.title), [
    "HomeKompLogon.dll",
    "cp-selftest.exe",
    "SHA256SUMS",
  ]);
  const annotated = manifestContent(
    artifactManifest({ annotations: { "org.opencontainers.image.created": "later" } }),
  );
  assert.equal(sameManifestContent(base, annotated), true);
  const reordered = manifestContent(
    artifactManifest({
      layerDigests: {
        "cp-selftest.exe": LAYER_DIGESTS["cp-selftest.exe"],
        "HomeKompLogon.dll": LAYER_DIGESTS["HomeKompLogon.dll"],
        SHA256SUMS: LAYER_DIGESTS.SHA256SUMS,
      },
    }),
  );
  assert.equal(sameManifestContent(base, reordered), false);
  const otherType = manifestContent(artifactManifest({ artifactType: "application/vnd.other" }));
  assert.equal(sameManifestContent(base, otherType), false);
  assert.throws(() => manifestContent("not json"), /not valid JSON/);
  assert.throws(() => manifestContent("{}"), /neither layers nor manifests/);
});

test("an identical existing tag is a no-op", () => {
  const ref = "ghcr.io/proflyder/windows-logon-provider";
  const { calls, exec } = recorder(
    nativeHandlers({
      ref,
      tree: TREE,
      digest: DIGEST_A,
      existing: { "1.2.3": DIGEST_A, "sha-bbbbbbbbbbbb": DIGEST_A },
    }),
  );
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "1.2.3",
    tags: ["{version}", "sha-{commit12}"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(result.mode, "promoted");
  assert.equal(tagsWritten(calls).length, 0);
  assert.deepEqual(
    result.decisions.filter((item) => item.status === "unchanged").map((item) => item.tag),
    ["1.2.3", "sha-bbbbbbbbbbbb"],
  );
});

test("native invalid input fails the step instead of falling back", () => {
  const exec = () => {
    throw new Error("no command may run");
  };
  assert.throws(
    () =>
      planNativePromotion({
        repository: "https://example.test/x",
        tree: TREE,
        commit: COMMIT,
        version: "v1.2.3",
        tags: ["latest"],
        githubRepository: REPO,
        exec,
      }),
    /invalid native repository/,
  );
  assert.throws(
    () =>
      planNativePromotion({
        repository: "ghcr.io/proflyder/pulsar-firmware",
        tree: "short",
        commit: COMMIT,
        version: "v1.2.3",
        tags: ["latest"],
        githubRepository: REPO,
        exec,
      }),
    /tree must be/,
  );
});

test("output formats carry the digest list and the chosen path", () => {
  assert.equal(formatPrebuilt({ scheduler: DIGEST_A, "ha-bridge": DIGEST_B }), `scheduler=${DIGEST_A},ha-bridge=${DIGEST_B}`);
  assert.equal(formatPrebuilt({}), "");
  const summary = formatSummary({
    mode: "build",
    tag: `tree-${TREE}`,
    decisions: [{ image: "scheduler", status: "missing", detail: "not found" }],
    reason: "not every image is available and verified",
  });
  assert.match(summary, /image promotion \(tree-/);
  assert.match(summary, /`scheduler`: missing — not found/);
  assert.match(summary, /path: `build`/);
  assert.match(summary, /not deployable: not every image/);
});

const PR_HEAD = "c".repeat(40);
const PR_HEAD_TREE = "d".repeat(40);
const REF = imageRef("scheduler");

function prHeadImageHandlers({ ref = REF, headTree = PR_HEAD_TREE, digest = DIGEST_A } = {}) {
  const currentTag = `${ref}:tree-${TREE}`;
  const headTag = `${ref}:tree-${headTree}`;
  return [
    [
      (command, args) => command === "crane" && args[0] === "digest" && args[1] === currentTag,
      new Error("MANIFEST_UNKNOWN: manifest unknown"),
    ],
    [
      (command, args) => command === "crane" && args[0] === "digest" && args[1] === headTag,
      digest,
    ],
    [isGhVerify, ""],
    [isCraneTag, ""],
    [isCraneDigest, digest],
  ];
}

test("a delta that does not touch the unit promotes the PR-head tree", () => {
  const { calls, exec } = recorder(prHeadImageHandlers());
  const result = planPromotion({
    images: ["scheduler"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    allowPrHead: true,
    unit: "scheduler",
    prHead: { number: 204, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: ["docs/STATE.md"] },
  });
  assert.equal(result.mode, "prebuilt");
  assert.equal(result.digests.scheduler, DIGEST_A);
  const decision = result.decisions.find((entry) => entry.image === "scheduler");
  assert.equal(decision.source, PR_HEAD);
  assert.match(decision.detail, new RegExp(`from PR head ${PR_HEAD.slice(0, 12)}`));
  assert.match(decision.detail, /does not affect scheduler/);
  assert.equal(tagsWritten(calls).length, 2);
  assert.match(formatSummary(result), new RegExp(`from ${PR_HEAD.slice(0, 12)}`));
});

test("a delta that touches the unit is refused instead of promoted", () => {
  const { calls, exec } = recorder([
    [
      (command, args) => command === "crane" && args[0] === "digest",
      new Error("MANIFEST_UNKNOWN: manifest unknown"),
    ],
  ]);
  const result = planPromotion({
    images: ["scheduler"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    allowPrHead: true,
    unit: "scheduler",
    prHead: { number: 204, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: true, changed: ["scheduler/src/main.rs"] },
  });
  assert.equal(result.mode, "build");
  assert.deepEqual(result.digests, {});
  assert.match(result.reason, /bring develop into the PR/);
  assert.match(result.decisions[0].detail, /changes scheduler/);
  assert.equal(tagsWritten(calls).length, 0);
});

test("a missing pull request refuses the fallback", () => {
  const { exec } = recorder([
    [
      (command, args) => command === "crane" && args[0] === "digest",
      new Error("MANIFEST_UNKNOWN: manifest unknown"),
    ],
  ]);
  const result = planPromotion({
    images: ["scheduler"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    allowPrHead: true,
    unit: "scheduler",
    prHead: { error: `no pull request found for ${COMMIT.slice(0, 12)}` },
  });
  assert.equal(result.mode, "build");
  assert.match(result.reason, /PR head fallback failed: no pull request found/);
  assert.match(result.decisions[0].detail, /PR head fallback failed/);
});

test("the PR-head tree still needs verified provenance", () => {
  const handlers = prHeadImageHandlers();
  handlers[2] = [isGhVerify, new Error("no attestations found")];
  const { calls, exec } = recorder(handlers);
  const result = planPromotion({
    images: ["scheduler"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    allowPrHead: true,
    unit: "scheduler",
    prHead: { number: 204, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: [] },
  });
  assert.equal(result.mode, "build");
  assert.equal(tagsWritten(calls).length, 0);
});

test("native promotion falls back to the PR-head artifact when the delta is unrelated", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { calls, exec } = recorder(
    nativeHandlers({ ref, tree: PR_HEAD_TREE, digest: DIGEST_A }),
  );
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "v0.5.1008",
    tags: ["{version}", "latest"],
    githubRepository: REPO,
    exec,
    allowPrHead: true,
    unit: "pulsar",
    prHead: { number: 204, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: [] },
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.digest, DIGEST_A);
  assert.equal(result.source, PR_HEAD);
  const verified = result.decisions.find((entry) => entry.status === "verified");
  assert.match(verified.detail, /from PR head/);
  assert.deepEqual(tagsWritten(calls), [
    ["crane", "tag", `${ref}@${DIGEST_A}`, "v0.5.1008"],
    ["crane", "tag", `${ref}@${DIGEST_A}`, "latest"],
  ]);
});

test("native promotion refuses a delta that touches the native unit", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { calls, exec } = recorder([
    [
      (command, args) => command === "crane" && args[0] === "digest",
      new Error("MANIFEST_UNKNOWN: manifest unknown"),
    ],
  ]);
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "v0.5.1008",
    tags: ["{version}"],
    githubRepository: REPO,
    exec,
    allowPrHead: true,
    unit: "pulsar",
    prHead: { number: 204, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: true, changed: [] },
  });
  assert.equal(result.mode, "build");
  assert.equal(result.decisions[0].status, "missing");
  assert.match(result.decisions[0].detail, /changes pulsar/);
  assert.equal(tagsWritten(calls).length, 0);
});

test("pullRequestNumber reads the squash subject", () => {
  assert.equal(pullRequestNumber("feat(home): x (#204)\n\nbody"), 204);
  assert.equal(pullRequestNumber("  docs: y (#7)  "), 7);
  assert.equal(pullRequestNumber("no number here"), null);
  assert.equal(pullRequestNumber(""), null);
});

function prExec({ pulls = null, pull = null, message = "", head = PR_HEAD, treeSha = PR_HEAD_TREE, diff = "" } = {}) {
  return (command, args) => {
    if (command === "gh") {
      if (args[1]?.endsWith("/pulls")) {
        if (pulls === null) {
          throw new Error("gh: Not Found");
        }
        return JSON.stringify(pulls);
      }
      if (pull === null) {
        throw new Error("gh: Not Found");
      }
      return JSON.stringify(pull);
    }
    if (command === "git" && args[0] === "fetch") {
      return "";
    }
    if (command === "git" && args[0] === "rev-parse" && args[1] === "FETCH_HEAD^{commit}") {
      return `${head}\n`;
    }
    if (command === "git" && args[0] === "rev-parse" && args[1] === `${PR_HEAD}^{tree}`) {
      return `${treeSha}\n`;
    }
    if (command === "git" && args[0] === "diff") {
      return diff;
    }
    throw new Error(`unexpected command: ${command} ${args.join(" ")}`);
  };
}

const PR_API = [{ number: 204, head: { sha: PR_HEAD, repo: { full_name: REPO } } }];

test("resolvePrHeadDelta reports a docs-only delta as unrelated", async () => {
  const exec = prExec({ pulls: PR_API, diff: "docs/STATE.md\ndocs/STATE.md\n" });
  const compute = async (argv) => {
    assert.deepEqual(argv.slice(0, 4), ["--base", PR_HEAD, "--head", COMMIT]);
    assert.ok(argv.includes("--changed-file"));
    return {
      result: { deploySelected: new Set(["quality"]), changed: ["docs/STATE.md"] },
      entries: { native: [] },
    };
  };
  const result = await resolvePrHeadDelta({
    exec,
    compute,
    repository: REPO,
    commit: COMMIT,
    unit: "scheduler",
  });
  assert.equal(result.number, 204);
  assert.equal(result.head, PR_HEAD);
  assert.equal(result.tree, PR_HEAD_TREE);
  assert.deepEqual(result.changed, ["docs/STATE.md"]);
  assert.equal(result.affectsUnit, false);
});

test("resolvePrHeadDelta flags a delta that routes to the unit", async () => {
  const exec = prExec({ pulls: PR_API, diff: "projects/home/scheduler/src/main.rs\n" });
  const compute = async () => ({
    result: { deploySelected: new Set(["scheduler"]), changed: ["projects/home/scheduler/src/main.rs"] },
    entries: { native: [] },
  });
  const result = await resolvePrHeadDelta({
    exec,
    compute,
    repository: REPO,
    commit: COMMIT,
    unit: "scheduler",
  });
  assert.equal(result.affectsUnit, true);
});

test("resolvePrHeadDelta refuses without a pull request", async () => {
  const exec = prExec({ pulls: null, message: "chore: no pr reference" });
  const result = await resolvePrHeadDelta({
    exec,
    compute: async () => {
      throw new Error("compute must not run");
    },
    repository: REPO,
    commit: COMMIT,
    unit: "scheduler",
  });
  assert.match(result.error, /no pull request found/);
});

test("resolvePrHeadDelta resolves the PR number from the squash subject", async () => {
  const pull = { number: 204, head: { sha: PR_HEAD, repo: { full_name: REPO } } };
  const exec = prExec({ pulls: null, pull, diff: "" });
  const result = await resolvePrHeadDelta({
    exec,
    compute: async () => {
      throw new Error("compute must not run for an empty delta");
    },
    repository: REPO,
    commit: COMMIT,
    unit: "scheduler",
    commitMessage: "feat(home): group catalog entries (#204)",
  });
  assert.equal(result.number, 204);
  assert.equal(result.affectsUnit, false);
});

test("resolvePrHeadDelta refuses a head that does not match the API", async () => {
  const exec = prExec({ pulls: PR_API, head: "e".repeat(40), diff: "" });
  const result = await resolvePrHeadDelta({
    exec,
    compute: async () => {
      throw new Error("compute must not run");
    },
    repository: REPO,
    commit: COMMIT,
    unit: "scheduler",
  });
  assert.match(result.error, /but the API reports/);
});

test("resolvePrHeadDelta refuses fork heads", async () => {
  const exec = prExec({
    pulls: [{ number: 9, head: { sha: PR_HEAD, repo: { full_name: "someone/fork" } } }],
  });
  const result = await resolvePrHeadDelta({
    exec,
    compute: async () => {
      throw new Error("compute must not run");
    },
    repository: REPO,
    commit: COMMIT,
    unit: "scheduler",
  });
  assert.match(result.error, /comes from a fork/);
});

test("resolvePrHeadDelta fails closed when routing fails", async () => {
  const exec = prExec({ pulls: PR_API, diff: "scheduler/src/main.rs\n" });
  const result = await resolvePrHeadDelta({
    exec,
    compute: async () => {
      throw new Error("bazel query failed");
    },
    repository: REPO,
    commit: COMMIT,
    unit: "scheduler",
  });
  assert.match(result.error, /cannot route the delta/);
});

test("a sibling image uses history first, then the PR head", () => {
  const sibling = imageRef("ha-bridge");
  const handlers = prHeadImageHandlers();
  handlers.unshift([isCraneLs, ""]);
  handlers.splice(1, 0, [
    (command, args) => command === "crane" && args[0] === "digest" && args[1] === `${sibling}:tree-${TREE}`,
    new Error("MANIFEST_UNKNOWN: manifest unknown"),
  ]);
  handlers.splice(2, 0, [
    (command, args) => command === "crane" && args[0] === "digest" && args[1] === `${sibling}:tree-${PR_HEAD_TREE}`,
    DIGEST_B,
  ]);
  const { calls, exec } = recorder(handlers);
  const result = planPromotion({
    images: ["scheduler"],
    optionalImages: ["ha-bridge"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    allowPrHead: true,
    unit: "scheduler",
    prHead: { number: 204, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: [] },
  });
  assert.equal(result.mode, "prebuilt");
  assert.equal(result.digests["ha-bridge"], DIGEST_B);
  const decision = result.decisions.find((entry) => entry.image === "ha-bridge");
  assert.equal(decision.status, "reused");
  assert.match(decision.detail, /from PR head/);
  assert.equal(tagsWritten(calls).filter((call) => String(call[2]).includes("ha-bridge")).length, 0);
});

test("githubRepositoryFor separates the PR repository from the publish repository", () => {
  assert.equal(githubRepositoryFor({ repository: REPO }, {}), REPO);
  assert.equal(githubRepositoryFor({ repository: REPO, native: true }, {}), "");
  assert.equal(
    githubRepositoryFor({ native: true, repository: "ghcr.io/proflyder/pulsar-firmware" }, {}),
    "",
  );
  assert.equal(
    githubRepositoryFor(
      { native: true, repository: "ghcr.io/proflyder/pulsar-firmware" },
      { GITHUB_REPOSITORY: REPO },
    ),
    REPO,
  );
  assert.equal(
    githubRepositoryFor(
      { native: true, repository: "ghcr.io/proflyder/pulsar-firmware", githubRepository: REPO },
      { GITHUB_REPOSITORY: "acme/other" },
    ),
    REPO,
  );
  assert.equal(githubRepositoryFor({}, { GITHUB_REPOSITORY: REPO }), REPO);
});

const PULSAR_PR = [{ number: 329, head: { sha: PR_HEAD, repo: { full_name: REPO } } }];

function prExecFor(apiRepository, { pulls = PULSAR_PR, diff = "" } = {}) {
  return (command, args) => {
    if (command === "gh") {
      const apiPath = String(args[1] || "");
      if (!apiPath.startsWith(`repos/${apiRepository}/`)) {
        throw new Error(`gh api query for the wrong repository: ${apiPath}`);
      }
      return JSON.stringify(pulls);
    }
    if (command === "git" && args[0] === "log") {
      return "feat(pulsar): upstream sync (#329)\n";
    }
    if (command === "git" && args[0] === "fetch") {
      return "";
    }
    if (command === "git" && args[0] === "rev-parse" && args[1] === "FETCH_HEAD^{commit}") {
      return `${PR_HEAD}\n`;
    }
    if (command === "git" && args[0] === "rev-parse" && args[1] === `${PR_HEAD}^{tree}`) {
      return `${PR_HEAD_TREE}\n`;
    }
    if (command === "git" && args[0] === "diff") {
      return diff;
    }
    throw new Error(`unexpected command: ${command} ${args.join(" ")}`);
  };
}

test("native promotion finds the PR through the GitHub repository, not the publish one", async () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { calls, exec } = recorder([
    [isGhVerify, ""],
    ...nativeHandlers({ ref, tree: PR_HEAD_TREE, digest: DIGEST_A }),
  ]);
  const gitAndGh = prExecFor(REPO, { diff: "docs/STATE.md\n" });
  const routed = (command, args) => {
    if (command === "gh" && args[0] === "api") {
      calls.push([command, ...args]);
      return gitAndGh(command, args);
    }
    if (command === "git") {
      calls.push([command, ...args]);
      return gitAndGh(command, args);
    }
    return exec(command, args);
  };
  const args = {
    native: true,
    repository: ref,
    githubRepository: REPO,
    tree: TREE,
    commit: COMMIT,
    version: "v0.6.2",
    tags: ["{version}", "latest"],
    allowPrHead: true,
    unit: "pulsar",
  };
  const prHead = await preparePrHead({
    args,
    exec: routed,
    compute: async () => ({
      result: { deploySelected: new Set(["quality"]), changed: ["docs/STATE.md"] },
      entries: { native: [] },
    }),
    env: { GITHUB_REPOSITORY: "acme/other" },
  });
  assert.equal(prHead.error, undefined);
  assert.equal(prHead.number, 329);
  assert.equal(prHead.tree, PR_HEAD_TREE);
  assert.equal(prHead.affectsUnit, false);
  const queries = calls.filter(([command, action]) => command === "gh" && action === "api");
  assert.deepEqual(
    queries.map((call) => call[2]),
    [`repos/${REPO}/commits/${COMMIT}/pulls`],
  );
  assert.ok(!calls.some((call) => call.some((part) => String(part).includes("repos/ghcr.io"))));

  const result = runNativePromotion({
    args,
    exec: routed,
    env: { GITHUB_REPOSITORY: "acme/other" },
    log: () => {},
    prHead,
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.digest, DIGEST_A);
  const verify = calls.find(([command, action]) => command === "gh" && action === "attestation");
  assert.deepEqual(verify.slice(4, 6), ["--repo", REPO]);
});

test("native promotion takes the GitHub repository from the environment when not passed", async () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { exec } = recorder(nativeHandlers({ ref, tree: PR_HEAD_TREE, digest: DIGEST_A }));
  const gitAndGh = prExecFor(REPO, { diff: "" });
  const routed = (command, args) =>
    command === "gh" && args[0] === "api" ? gitAndGh(command, args) : command === "git" ? gitAndGh(command, args) : exec(command, args);
  const prHead = await preparePrHead({
    args: {
      native: true,
      repository: ref,
      tree: TREE,
      commit: COMMIT,
      version: "v0.6.2",
      tags: ["{version}"],
      allowPrHead: true,
      unit: "pulsar",
    },
    exec: routed,
    env: { GITHUB_REPOSITORY: REPO },
  });
  assert.equal(prHead.error, undefined);
  assert.equal(prHead.number, 329);
});

test("native promotion without any GitHub repository fails closed before querying anything", async () => {  const exec = () => {
    throw new Error("no command may run");
  };
  const prHead = await preparePrHead({
    args: {
      native: true,
      repository: "ghcr.io/proflyder/pulsar-firmware",
      tree: TREE,
      commit: COMMIT,
      version: "v0.6.2",
      tags: ["{version}"],
      allowPrHead: true,
      unit: "pulsar",
    },
    exec,
    env: {},
  });
  assert.match(prHead.error, /invalid GitHub repository/);
});

test("resolvePrHeadDelta refuses a publish repository instead of calling the PR API", async () => {
  const exec = () => {
    throw new Error("no command may run");
  };
  const result = await resolvePrHeadDelta({
    exec,
    compute: async () => {
      throw new Error("compute must not run");
    },
    repository: "ghcr.io/proflyder/pulsar-firmware",
    commit: COMMIT,
    unit: "pulsar",
  });
  assert.match(result.error, /invalid GitHub repository/);
});

test("native promotion reads the version from the artifact annotation", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const candidate = artifactManifest({
    annotations: {
      "org.opencontainers.image.version": "v0.6.50",
      "org.opencontainers.image.created": "2026-01-01T00:00:00Z",
    },
  });
  const { calls, exec } = recorder(
    nativeHandlers({ ref, tree: TREE, digest: DIGEST_A, candidate }),
  );
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "",
    tags: ["{version}", "latest"],
    githubRepository: REPO,
    exec,
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.version, "v0.6.50");
  assert.deepEqual(result.tags, ["v0.6.50", "latest"]);
  assert.deepEqual(tagsWritten(calls), [
    ["crane", "tag", `${ref}@${DIGEST_A}`, "v0.6.50"],
    ["crane", "tag", `${ref}@${DIGEST_A}`, "latest"],
  ]);
});

test("an annotation that disagrees with an explicit version is refused", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const candidate = artifactManifest({
    annotations: { "org.opencontainers.image.version": "v0.6.50" },
  });
  const { exec } = recorder(nativeHandlers({ ref, tree: TREE, digest: DIGEST_A, candidate }));
  assert.throws(
    () =>
      planNativePromotion({
        repository: ref,
        tree: TREE,
        commit: COMMIT,
        version: "v0.6.51",
        tags: ["{version}"],
        githubRepository: REPO,
        exec,
      }),
    /must match the version the binary prints/,
  );
});

test("a native artifact without a version annotation and no override fails", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const { exec } = recorder(nativeHandlers({ ref, tree: TREE, digest: DIGEST_A }));
  assert.throws(
    () =>
      planNativePromotion({
        repository: ref,
        tree: TREE,
        commit: COMMIT,
        version: "",
        tags: ["{version}"],
        githubRepository: REPO,
        exec,
      }),
    /no usable org\.opencontainers\.image\.version annotation/,
  );
});

test("an existing version tag with different bytes is retagged only on request", () => {
  const ref = "ghcr.io/proflyder/pulsar-firmware";
  const candidate = artifactManifest({
    annotations: { "org.opencontainers.image.version": "v0.6.50" },
  });
  const changed = artifactManifest({
    layerDigests: { ...LAYER_DIGESTS, "HomeKompLogon.dll": `sha256:${"9".repeat(64)}` },
    annotations: { "org.opencontainers.image.version": "v0.6.50" },
  });
  const build = () =>
    recorder(
      nativeHandlers({
        ref,
        tree: TREE,
        digest: DIGEST_A,
        existing: { "v0.6.50": DIGEST_B },
        manifests: { "v0.6.50": changed },
        candidate,
      }),
    );

  const refused = build();
  assert.throws(
    () =>
      planNativePromotion({
        repository: ref,
        tree: TREE,
        commit: COMMIT,
        version: "",
        tags: ["{version}"],
        githubRepository: REPO,
        exec: refused.exec,
      }),
    /release tags are immutable by content/,
  );

  const allowed = build();
  const result = planNativePromotion({
    repository: ref,
    tree: TREE,
    commit: COMMIT,
    version: "",
    tags: ["{version}"],
    githubRepository: REPO,
    exec: allowed.exec,
    allowRetag: true,
  });
  assert.equal(result.mode, "promoted");
  const decision = result.decisions.find((item) => item.tag === "v0.6.50");
  assert.equal(decision.status, "retagged");
  assert.equal(decision.digest, DIGEST_A);
});

const CANCELLED_COMMIT = "e".repeat(40);
const CANCELLED_TREE = "f".repeat(40);
const LATER_HISTORY = [
  { commit: COMMIT, tree: TREE },
  { commit: CANCELLED_COMMIT, tree: CANCELLED_TREE },
  { commit: "9".repeat(40), tree: "8".repeat(40) },
];

function unitHistoryExec({ tags, diff = "docs/STATE.md\n" }) {
  return recorder([
    [isCraneLs, tags.join("\n")],
    [(command, args) => command === "git" && args[0] === "diff", diff],
  ]);
}

test("a unit changed by a cancelled deploy resolves to the merge that built it", async () => {
  const { calls, exec } = unitHistoryExec({ tags: [`tree-${CANCELLED_TREE}`, "tree-" + "8".repeat(40)] });
  const compute = async (argv) => {
    assert.deepEqual(argv.slice(0, 4), ["--base", CANCELLED_COMMIT, "--head", COMMIT]);
    return { result: { deploySelected: new Set(["android"]), changed: ["docs/STATE.md"] }, entries: { native: [] } };
  };
  const result = await resolveUnitHistory({
    exec,
    compute,
    images: ["agent-host"],
    tree: TREE,
    commit: COMMIT,
    unit: "agent-host",
    history: LATER_HISTORY,
  });
  assert.deepEqual(result, { commit: CANCELLED_COMMIT, tree: CANCELLED_TREE, changed: ["docs/STATE.md"] });
  assert.ok(calls.some(([command, action, , , base]) => command === "git" && action === "diff" && base === CANCELLED_COMMIT));
});

test("the unit history is skipped when the deploy commit tree is built", async () => {
  const { exec } = unitHistoryExec({ tags: [`tree-${TREE}`] });
  const result = await resolveUnitHistory({
    exec,
    compute: async () => assert.fail("routing is not needed"),
    images: ["agent-host"],
    tree: TREE,
    commit: COMMIT,
    unit: "agent-host",
    history: LATER_HISTORY,
  });
  assert.equal(result, null);
});

test("the unit history refuses a build older than the last change to the unit", async () => {
  const { exec } = unitHistoryExec({ tags: ["tree-" + "8".repeat(40)], diff: "projects/agent-host/src/main.rs\n" });
  const result = await resolveUnitHistory({
    exec,
    compute: async () => ({
      result: { deploySelected: new Set(["agent-host"]), changed: ["projects/agent-host/src/main.rs"] },
      entries: { native: [] },
    }),
    images: ["agent-host"],
    tree: TREE,
    commit: COMMIT,
    unit: "agent-host",
    history: LATER_HISTORY,
  });
  assert.match(result.error, /older than the last change to agent-host/);
});

test("the unit history fails closed when routing fails", async () => {
  const { exec } = unitHistoryExec({ tags: [`tree-${CANCELLED_TREE}`] });
  const result = await resolveUnitHistory({
    exec,
    compute: async () => {
      throw new Error("bazel query failed");
    },
    images: ["agent-host"],
    tree: TREE,
    commit: COMMIT,
    unit: "agent-host",
    history: LATER_HISTORY,
  });
  assert.match(result.error, /cannot route the delta/);
});

test("a later merge that skips the unit promotes the build of the cancelled deploy", () => {
  const ref = imageRef("agent-host");
  const { calls, exec } = recorder([
    [(command, args) => isCraneDigest(command, args) && args[1] === `${ref}:tree-${TREE}`, new Error("MANIFEST_UNKNOWN")],
    [(command, args) => isCraneDigest(command, args) && args[1] === `${ref}:tree-${PR_HEAD_TREE}`, new Error("MANIFEST_UNKNOWN")],
    [isGhVerify, ""],
    [isCraneTag, ""],
    [isCraneDigest, DIGEST_A],
  ]);
  const result = planPromotion({
    images: ["agent-host"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    allowPrHead: true,
    unit: "agent-host",
    prHead: { number: 528, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: ["docs/STATE.md"] },
    unitHistory: { commit: CANCELLED_COMMIT, tree: CANCELLED_TREE, changed: ["docs/STATE.md"] },
  });
  assert.equal(result.mode, "prebuilt");
  assert.equal(result.digests["agent-host"], DIGEST_A);
  const decision = result.decisions[0];
  assert.equal(decision.source, CANCELLED_COMMIT);
  assert.match(decision.detail, /does not affect agent-host/);
  assert.equal(tagsWritten(calls).length, 2);
});

test("without a usable unit history the push still refuses to pin", () => {
  const { calls, exec } = recorder([[isCraneDigest, new Error("MANIFEST_UNKNOWN")]]);
  const result = planPromotion({
    images: ["agent-host"],
    tree: TREE,
    commit: COMMIT,
    repository: REPO,
    exec,
    allowPrHead: true,
    unit: "agent-host",
    prHead: { number: 528, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: [] },
    unitHistory: { error: "the newest build is older than the last change to agent-host" },
  });
  assert.equal(result.mode, "build");
  assert.match(result.decisions[0].detail, /older than the last change/);
  assert.equal(tagsWritten(calls).length, 0);
});

const PULSAR_REF = "ghcr.io/proflyder/pulsar-firmware";
const BULB_REF = "ghcr.io/proflyder/bulb-engine-windows";

test("native history: pulsar unchanged since its last published merge reuses that tree", async () => {
  const { calls, exec } = unitHistoryExec({ tags: [`tree-${CANCELLED_TREE}`, "tree-" + "8".repeat(40)], diff: "projects/mobile/android/BUILD.bazel\n" });
  const compute = async (argv) => {
    assert.deepEqual(argv.slice(0, 4), ["--base", CANCELLED_COMMIT, "--head", COMMIT]);
    return {
      result: { deploySelected: new Set(["android-app"]), changed: ["projects/mobile/android/BUILD.bazel"] },
      entries: { native: [{ id: "pulsar", publish: false }] },
    };
  };
  const result = await resolveNativeHistory({
    exec,
    compute,
    repository: PULSAR_REF,
    tree: TREE,
    commit: COMMIT,
    unit: "pulsar",
    history: LATER_HISTORY,
  });
  assert.deepEqual(result, { commit: CANCELLED_COMMIT, tree: CANCELLED_TREE, changed: ["projects/mobile/android/BUILD.bazel"] });
  assert.ok(calls.some(([command, action, ref]) => command === "crane" && action === "ls" && ref === PULSAR_REF));
});

test("native history: bulb-engine-windows refuses a published tree older than its last release change", async () => {
  const { exec } = unitHistoryExec({ tags: ["tree-" + "8".repeat(40)], diff: "solutions/bulb/engine/src/main.rs\n" });
  const result = await resolveNativeHistory({
    exec,
    compute: async () => ({
      result: { deploySelected: new Set(), changed: ["solutions/bulb/engine/src/main.rs"] },
      entries: { native: [{ id: "bulb-engine-windows", publish: true }] },
    }),
    repository: BULB_REF,
    tree: TREE,
    commit: COMMIT,
    unit: "bulb-engine-windows",
    history: LATER_HISTORY,
  });
  assert.match(result.error, /older than the last change to bulb-engine-windows/);
});

test("native history is skipped when the merged tree is published", async () => {
  const { exec } = unitHistoryExec({ tags: [`tree-${TREE}`] });
  const result = await resolveNativeHistory({
    exec,
    compute: async () => assert.fail("routing is not needed"),
    repository: BULB_REF,
    tree: TREE,
    commit: COMMIT,
    unit: "bulb-engine-windows",
    history: LATER_HISTORY,
  });
  assert.equal(result, null);
});

test("a native unit routed without a release trigger does not count as affected", async () => {
  const { exec } = recorder([[(command, args) => command === "git" && args[0] === "diff", "platform/ci/android_version_code.mjs\n"]]);
  const routed = (publish) => async () => ({
    result: { deploySelected: new Set(), changed: ["platform/ci/android_version_code.mjs"] },
    entries: { native: [{ id: "pulsar", publish }, { id: "bulb-engine-windows", publish }] },
  });
  for (const unit of ["pulsar", "bulb-engine-windows"]) {
    const quiet = await deltaAffectsUnit({ exec, compute: routed(false), base: CANCELLED_COMMIT, commit: COMMIT, unit });
    assert.equal(quiet.affectsUnit, false);
    const release = await deltaAffectsUnit({ exec, compute: routed(true), base: CANCELLED_COMMIT, commit: COMMIT, unit });
    assert.equal(release.affectsUnit, true);
  }
});

test("native promotion falls back to the newest published tree when the PR head is missing too", () => {
  const { calls, exec } = recorder([
    ...nativeHandlers({ ref: PULSAR_REF, tree: CANCELLED_TREE, digest: DIGEST_A }),
  ]);
  const result = planNativePromotion({
    repository: PULSAR_REF,
    tree: TREE,
    commit: COMMIT,
    tags: ["{version}", "latest"],
    githubRepository: REPO,
    exec,
    allowPrHead: true,
    unit: "pulsar",
    prHead: { number: 549, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: [] },
    unitHistory: { commit: CANCELLED_COMMIT, tree: CANCELLED_TREE, changed: [] },
    version: "v0.6.61",
  });
  assert.equal(result.mode, "promoted");
  assert.equal(result.source, CANCELLED_COMMIT);
  const verified = result.decisions.find((entry) => entry.status === "verified");
  assert.equal(verified.tag, `tree-${CANCELLED_TREE}`);
  assert.match(verified.detail, /newest published tree.*does not affect pulsar/);
  assert.ok(tagsWritten(calls).length > 0);
});

test("native promotion still fails closed when the history fallback has no candidate", () => {
  const { exec } = recorder([
    [(command, args) => command === "crane" && args[0] === "digest", new Error("MANIFEST_UNKNOWN")],
  ]);
  const result = planNativePromotion({
    repository: BULB_REF,
    tree: TREE,
    commit: COMMIT,
    tags: ["{version}"],
    githubRepository: REPO,
    exec,
    allowPrHead: true,
    unit: "bulb-engine-windows",
    prHead: { number: 549, head: PR_HEAD, tree: PR_HEAD_TREE, affectsUnit: false, changed: [] },
    unitHistory: { error: "no built tree-<hash> in the last 3 first-parent commits" },
    version: "v0.1.5",
  });
  assert.equal(result.mode, "build");
  assert.match(result.reason, /first-parent history fallback failed: no built tree/);
});

const LOGON_REF = "ghcr.io/proflyder/windows-logon-provider";

test("native history: a delta that runs logon-provider tests without releasing it reuses the published tree", async () => {
  const { exec } = unitHistoryExec({ tags: [`tree-${CANCELLED_TREE}`], diff: "platform/ci/promote.mjs\nMODULE.bazel\n" });
  const result = await resolveNativeHistory({
    exec,
    compute: async () => ({
      result: { deploySelected: new Set(["logon-provider", "pulsar"]), changed: ["MODULE.bazel#native"] },
      entries: { native: [{ id: "logon-provider", publish: false }, { id: "pulsar", publish: true }] },
    }),
    repository: LOGON_REF,
    tree: TREE,
    commit: COMMIT,
    unit: "logon-provider",
    history: LATER_HISTORY,
  });
  assert.equal(result.commit, CANCELLED_COMMIT);
  assert.equal(result.tree, CANCELLED_TREE);
});

test("native history: a logon-provider release change without a published tree still fails", async () => {
  const { exec } = unitHistoryExec({ tags: [`tree-${CANCELLED_TREE}`], diff: "solutions/windows-logon-provider/build.sh\n" });
  const result = await resolveNativeHistory({
    exec,
    compute: async () => ({
      result: { deploySelected: new Set(["logon-provider"]), changed: ["solutions/windows-logon-provider/build.sh"] },
      entries: { native: [{ id: "logon-provider", publish: true }] },
    }),
    repository: LOGON_REF,
    tree: TREE,
    commit: COMMIT,
    unit: "logon-provider",
    history: LATER_HISTORY,
  });
  assert.match(result.error, /older than the last change to logon-provider/);
});
