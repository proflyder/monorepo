import assert from "node:assert/strict";
import test from "node:test";

import { formatSummary, main, parseArgs, publishImages, releaseVersion, signerIdentityPattern, treeTag } from "./publish_images.mjs";

const TREE = "a".repeat(40);
const DIGEST = `sha256:${"1".repeat(64)}`;

function registry({ tags = {}, verify = () => {}, tagFails = new Set() } = {}) {
  const store = { ...tags };
  const calls = [];
  const exec = (command, args) => {
    calls.push([command, ...args]);
    if (command === "gh") {
      verify(args);
      return "";
    }
    if (args[0] === "digest") {
      if (!(args[1] in store)) {
        throw new Error("MANIFEST_UNKNOWN");
      }
      return `${store[args[1]]}\n`;
    }
    if (args[0] === "tag") {
      const [ref, digest] = args[1].split("@");
      if (tagFails.has(args[2])) {
        throw new Error("denied");
      }
      store[`${ref}:${args[2]}`] = digest;
      return "";
    }
    throw new Error(`unexpected ${command} ${args.join(" ")}`);
  };
  return { exec, store, calls };
}

test("releaseVersion: 1.0.<develop commit count>", () => {
  assert.equal(releaseVersion("561"), "1.0.561");
  assert.equal(releaseVersion(" 7\n"), "1.0.7");
  assert.throws(() => releaseVersion("0"));
  assert.throws(() => releaseVersion("abc"));
  assert.throws(() => releaseVersion(""));
});

test("treeTag and signer pattern refuse malformed input", () => {
  assert.equal(treeTag(TREE), `tree-${TREE}`);
  assert.throws(() => treeTag("abc"));
  assert.throws(() => signerIdentityPattern("not a repo"));
  assert.match("https://github.com/o/r/.github/workflows/_unit.yml@refs/heads/x", new RegExp(signerIdentityPattern("o/r")));
});

test("publishImages: verified tree tag gets the version and develop tags", () => {
  const { exec, store } = registry({ tags: { [`ghcr.io/proflyder/scheduler:tree-${TREE}`]: DIGEST } });
  const result = publishImages({ images: ["scheduler"], tree: TREE, version: "1.0.9", repository: "o/r", exec, pause: () => {} });
  assert.equal(result.ok, true);
  assert.equal(store["ghcr.io/proflyder/scheduler:1.0.9"], DIGEST);
  assert.equal(store["ghcr.io/proflyder/scheduler:develop"], DIGEST);
  assert.match(formatSummary(result), /scheduler`: published/);
});

test("publishImages: a missing tree tag fails that image and keeps going", () => {
  const { exec, store } = registry({ tags: { [`ghcr.io/proflyder/b:tree-${TREE}`]: DIGEST } });
  const result = publishImages({ images: ["a", "b"], tree: TREE, version: "1.0.2", repository: "o/r", exec, pause: () => {} });
  assert.equal(result.ok, false);
  assert.deepEqual(result.results.map((entry) => entry.status), ["missing", "published"]);
  assert.equal(store["ghcr.io/proflyder/a:1.0.2"], undefined);
});

test("publishImages: an unverified image is never tagged", () => {
  const { exec, calls } = registry({
    tags: { [`ghcr.io/proflyder/a:tree-${TREE}`]: DIGEST },
    verify: () => { throw new Error("no attestation"); },
  });
  const result = publishImages({ images: ["a"], tree: TREE, version: "1.0.2", repository: "o/r", exec, pause: () => {} });
  assert.equal(result.results[0].status, "unverified");
  assert.equal(calls.some((call) => call[1] === "tag"), false);
});

test("publishImages: a failed tag write is reported", () => {
  const { exec } = registry({ tags: { [`ghcr.io/proflyder/a:tree-${TREE}`]: DIGEST }, tagFails: new Set(["develop"]) });
  const result = publishImages({ images: ["a"], tree: TREE, version: "1.0.2", repository: "o/r", exec, pause: () => {} });
  assert.equal(result.results[0].status, "tag-failed");
});

test("parseArgs and main wire the CLI", () => {
  assert.throws(() => parseArgs(["--bogus"]));
  const { exec } = registry({ tags: { [`ghcr.io/proflyder/a:tree-${TREE}`]: DIGEST } });
  const status = main(["--images", "a", "--tree", TREE, "--count", "3", "--repository", "o/r"], { exec, env: {}, log: () => {} });
  assert.equal(status, 0);
});
