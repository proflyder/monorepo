#!/usr/bin/env node

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import process from "node:process";
import { pathToFileURL } from "node:url";

export const REGISTRY = "ghcr.io/proflyder";
export const RELEASE_LINE = "1.0";
export const MOVING_TAGS = ["develop"];
export const TAG_SETTLE_DELAYS_MS = [1000, 2000, 4000, 8000];

const IMAGE_NAME = /^[a-z0-9][a-z0-9._-]*$/;
const DIGEST = /^sha256:[0-9a-f]{64}$/;
const TREE = /^[0-9a-f]{40}$/;
const REPOSITORY = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

export function releaseVersion(count) {
  const value = Number(String(count ?? "").trim());
  if (!Number.isInteger(value) || value < 1) {
    throw new Error(`commit count must be a positive integer, got '${count}'`);
  }
  return `${RELEASE_LINE}.${value}`;
}

export function treeTag(tree) {
  if (!TREE.test(String(tree || ""))) {
    throw new Error(`tree must be a full 40-hex git tree hash, got '${tree}'`);
  }
  return `tree-${tree}`;
}

export function imageRef(image) {
  if (!IMAGE_NAME.test(String(image || ""))) {
    throw new Error(`invalid image name '${image}'`);
  }
  return `${REGISTRY}/${image}`;
}

export function parseDigest(value) {
  const text = String(value || "").trim();
  return DIGEST.test(text) ? text : null;
}

export function signerIdentityPattern(repository) {
  if (!REPOSITORY.test(String(repository || ""))) {
    throw new Error(`invalid GitHub repository '${repository}' (expected owner/repo)`);
  }
  const escaped = repository.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return `^https://github\\.com/${escaped}/\\.github/workflows/(ci|_unit|_python)\\.yml@`;
}

export function sleepSync(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

export function readTagAfterWrite(exec, reference, { pause = sleepSync, delays = TAG_SETTLE_DELAYS_MS } = {}) {
  let lastError = null;
  for (let attempt = 0; attempt <= delays.length; attempt += 1) {
    if (attempt > 0) {
      pause(delays[attempt - 1]);
    }
    try {
      return parseDigest(exec("crane", ["digest", reference]));
    } catch (error) {
      lastError = error;
    }
  }
  throw lastError;
}

function message(error) {
  return String(error?.message || error).split("\n")[0];
}

export function publishImages({ images, tree, version, repository, exec, pause = sleepSync }) {
  const source = treeTag(tree);
  const pattern = signerIdentityPattern(repository);
  const names = [...new Set(images.map((image) => String(image).trim()).filter(Boolean))];
  if (!names.length) {
    throw new Error("no images to publish");
  }
  const destinations = [version, ...MOVING_TAGS];
  const results = [];
  for (const image of names) {
    const ref = imageRef(image);
    let digest;
    try {
      digest = parseDigest(exec("crane", ["digest", `${ref}:${source}`]));
    } catch (error) {
      results.push({ image, status: "missing", detail: `${source} not found: ${message(error)}` });
      continue;
    }
    if (!digest) {
      results.push({ image, status: "missing", detail: `${source} did not resolve to a sha256 digest` });
      continue;
    }
    try {
      exec("gh", [
        "attestation", "verify", `oci://${ref}@${digest}`,
        "--repo", repository, "--cert-identity-regex", pattern,
      ]);
    } catch (error) {
      results.push({ image, status: "unverified", digest, detail: message(error) });
      continue;
    }
    let failure = null;
    for (const tag of destinations) {
      try {
        exec("crane", ["tag", `${ref}@${digest}`, tag]);
        const actual = readTagAfterWrite(exec, `${ref}:${tag}`, { pause });
        if (actual !== digest) {
          throw new Error(`${tag} resolves to ${actual || "an unknown digest"}`);
        }
      } catch (error) {
        failure = `could not tag ${tag}: ${message(error)}`;
        break;
      }
    }
    results.push(failure
      ? { image, status: "tag-failed", digest, detail: failure }
      : { image, status: "published", digest, detail: destinations.join(", ") });
  }
  return { source, version, results, ok: results.every((entry) => entry.status === "published") };
}

export function formatSummary(result) {
  const lines = [`### image release ${result.version} (from ${result.source})`, ""];
  for (const entry of result.results) {
    const digest = entry.digest ? ` \`${entry.digest}\`` : "";
    lines.push(`- \`${entry.image}\`: ${entry.status}${digest} — ${entry.detail}`);
  }
  return `${lines.join("\n")}\n`;
}

export function parseArgs(argv) {
  const args = { images: [], tree: "", count: "", repository: "" };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = argv[index + 1];
    switch (flag) {
      case "--images":
        args.images = String(value || "").split(/[\s,]+/).filter(Boolean);
        index += 1;
        break;
      case "--tree":
        args.tree = String(value || "");
        index += 1;
        break;
      case "--count":
        args.count = String(value || "");
        index += 1;
        break;
      case "--repository":
        args.repository = String(value || "");
        index += 1;
        break;
      default:
        throw new Error(`unrecognized argument: ${flag}`);
    }
  }
  return args;
}

export function spawnExec(command, args) {
  const result = spawnSync(command, args, { encoding: "utf8", env: process.env });
  if (result.error) {
    throw new Error(`${command}: ${result.error.message}`);
  }
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(" ")}: ${String(result.stderr || "").trim() || `exit ${result.status}`}`);
  }
  return String(result.stdout || "");
}

export function main(argv = process.argv.slice(2), { exec = spawnExec, env = process.env, log = console.log } = {}) {
  const args = parseArgs(argv);
  const version = releaseVersion(args.count);
  const result = publishImages({
    images: args.images,
    tree: args.tree,
    version,
    repository: args.repository || env.GITHUB_REPOSITORY || "",
    exec,
  });
  const summary = formatSummary(result);
  log(summary);
  if (env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(env.GITHUB_STEP_SUMMARY, summary, "utf8");
  }
  if (env.GITHUB_OUTPUT) {
    fs.appendFileSync(env.GITHUB_OUTPUT, `version=${version}\n`, "utf8");
  }
  return result.ok ? 0 : 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    process.exitCode = main();
  } catch (error) {
    console.error(error?.stack || String(error));
    process.exitCode = 1;
  }
}
