#!/usr/bin/env node

import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";

import { config } from "./units.mjs";

export const KEEP_DAYS = 7;
export const DAY_MS = 24 * 60 * 60 * 1000;
export const DEPLOY_VERSIONS_TO_KEEP = 5;
export const TREE_TAG = /^tree-[0-9a-f]{40}$/;
export const COMMIT_TAG = /^[0-9a-f]{40}$/;
export const SERVICE_RELEASE_TAG = /^1\.0\.\d+$/;
export const REFERRER_TAG = /^sha256-([0-9a-f]{64})(?:\..*)?$/;
export const PROTECTED_TAGS = [
  /^develop$/,
  /^latest$/,
  /^sha-[0-9a-f]{7,39}$/,
  /^[0-9a-f]{7,39}$/,
  /^v?\d+\.\d+\.\d+(?:[-+].*)?$/,
];
export const PINS_BRANCH = "deploy/home-apps";
export const PINS_PATH = "pins/home-app-images.yaml";
export const IMAGE_POLICIES_PATH = "projects/home/kubernetes/flux/image-automation/policies/images.yaml";
const PINNED_IMAGE = /ghcr\.io\/[A-Za-z0-9_.-]+\/([A-Za-z0-9_.-]+)(?::[A-Za-z0-9_][A-Za-z0-9_.-]*)?@(sha256:[0-9a-f]{64})/g;

function packageName(repository) {
  return String(repository || "").split("/").filter(Boolean).pop() || "";
}

export function deployImagePackages(unitsConfig = config) {
  const names = [];
  for (const unit of unitsConfig.units || []) {
    for (const image of unit.deploy?.images || []) {
      if (!names.includes(image)) {
        names.push(image);
      }
    }
    const native = packageName(unit.native?.publish_repository);
    if (native && !names.includes(native)) {
      names.push(native);
    }
  }
  return names.sort();
}

export function pinnedDigests(text, source = PINS_BRANCH) {
  const pins = new Map();
  for (const match of String(text || "").matchAll(PINNED_IMAGE)) {
    const [, name, digest] = match;
    if (!pins.has(name)) {
      pins.set(name, []);
    }
    if (!pins.get(name).some((entry) => entry.digest === digest)) {
      pins.get(name).push({ digest, reason: `pinned in ${source}` });
    }
  }
  return pins;
}

function scalar(raw) {
  const value = String(raw || "").trim();
  if (value.startsWith("'") && value.endsWith("'")) {
    return value.slice(1, -1).replace(/''/g, "'");
  }
  if (value.startsWith('"') && value.endsWith('"')) {
    return JSON.parse(value);
  }
  return value;
}

function field(doc, pattern) {
  const match = pattern.exec(doc);
  return match ? scalar(match[1]) : "";
}

export function imagePolicyPatterns(text) {
  const repositories = new Map();
  const policies = [];
  for (const doc of String(text || "").split(/^---\s*$/m)) {
    const kind = field(doc, /^kind:\s*(.+)$/m);
    const name = field(doc, /^ {2}name:\s*(.+)$/m);
    if (kind === "ImageRepository") {
      repositories.set(name, packageName(field(doc, /^ {2}image:\s*(.+)$/m)));
    } else if (kind === "ImagePolicy") {
      policies.push({
        repository: field(doc, /^ {4}name:\s*(.+)$/m),
        pattern: field(doc, /^ {4}pattern:\s*(.+)$/m),
      });
    }
  }
  const patterns = new Map();
  for (const policy of policies) {
    const image = repositories.get(policy.repository);
    if (!image || !policy.pattern) {
      continue;
    }
    if (!patterns.has(image)) {
      patterns.set(image, []);
    }
    patterns.get(image).push(new RegExp(policy.pattern));
  }
  return patterns;
}

function semverKey(tag) {
  const match = /^v?(\d+)\.(\d+)\.(\d+)$/.exec(tag);
  return match ? match.slice(1, 4).map(Number) : null;
}

function compareKeys(left, right) {
  for (let index = 0; index < 3; index += 1) {
    if (left[index] !== right[index]) {
      return left[index] - right[index];
    }
  }
  return 0;
}

export function policyLatestIds(versions, patterns = []) {
  const ids = new Map();
  for (const pattern of patterns) {
    let best = null;
    for (const version of versions) {
      for (const tag of tagList(version)) {
        const key = semverKey(tag);
        if (!key || !pattern.test(tag)) {
          continue;
        }
        if (!best || compareKeys(key, best.key) > 0) {
          best = { key, tag, id: idKey(version) };
        }
      }
    }
    if (best) {
      ids.set(best.id, best.tag);
    }
  }
  return ids;
}

function tagList(version) {
  const tags = version?.metadata?.container?.tags;
  if (!Array.isArray(tags)) {
    return [];
  }
  return tags.filter((tag) => typeof tag === "string" && tag.length > 0);
}

function createdAt(version) {
  const value = Date.parse(String(version?.created_at || ""));
  return Number.isFinite(value) ? value : null;
}

function updatedAt(version) {
  const value = Date.parse(String(version?.updated_at || ""));
  return Number.isFinite(value) ? value : null;
}

function versionTime(version) {
  return createdAt(version) ?? updatedAt(version) ?? -Infinity;
}

function idKey(version) {
  return String(version?.id ?? "");
}

function digestOf(version) {
  return typeof version?.name === "string" ? version.name : "";
}

function isProtectedTag(tag) {
  return !SERVICE_RELEASE_TAG.test(tag) && PROTECTED_TAGS.some((pattern) => pattern.test(tag));
}

function isProtectedDigest(version, protectedDigests) {
  const digest = digestOf(version);
  return digest ? protectedDigests.find((entry) => entry.digest === digest) : undefined;
}

function isDeployVersion(tags) {
  return tags.some((tag) => COMMIT_TAG.test(tag) || SERVICE_RELEASE_TAG.test(tag));
}

function isReferrerVersion(tags) {
  return tags.length > 0 && tags.every((tag) => REFERRER_TAG.test(tag));
}

function referrerSubject(tags) {
  for (const tag of tags) {
    const match = REFERRER_TAG.exec(tag);
    if (match) {
      return `sha256:${match[1]}`;
    }
  }
  return null;
}

export function planPackageCleanup(
  versions,
  {
    now = Date.now(),
    keepDays = KEEP_DAYS,
    protectedDigests = [],
    policyPatterns = [],
  } = {},
) {
  const list = Array.isArray(versions) ? versions.filter(Boolean) : [];
  if (!list.length) {
    return { newest: null, decisions: [], delete: [], keep: [] };
  }

  let newest = null;
  for (const version of list) {
    if (newest === null) {
      newest = version;
      continue;
    }
    const current = versionTime(version);
    const best = versionTime(newest);
    if (current > best || (current === best && Number(idKey(version)) > Number(idKey(newest)))) {
      newest = version;
    }
  }

  const existingDigests = new Set(list.map(digestOf).filter(Boolean));

  const deployVersions = list.filter((version) => {
    const tags = tagList(version);
    return !isReferrerVersion(tags) && isDeployVersion(tags);
  });
  deployVersions.sort((left, right) => {
    const delta = versionTime(right) - versionTime(left);
    return delta !== 0 ? delta : Number(idKey(right)) - Number(idKey(left));
  });
  const retainedDeployIds = new Set(
    deployVersions.slice(0, DEPLOY_VERSIONS_TO_KEEP).map(idKey),
  );

  const decisions = new Array(list.length);
  const deletedDigests = new Set();
  const policyLatest = policyLatestIds(list, policyPatterns);

  list.forEach((version, index) => {
    const tags = tagList(version);
    if (isReferrerVersion(tags)) {
      return;
    }
    const created = createdAt(version);
    const base = { id: version.id, tags, created_at: version.created_at ?? null };
    const decision = (action, reason) => ({ ...base, action, reason });

    if (idKey(version) === idKey(newest)) {
      decisions[index] = decision("keep", "newest version of the package");
      return;
    }
    if (created === null) {
      decisions[index] = decision("keep", "unknown creation date");
      return;
    }
    const ageDays = (now - created) / DAY_MS;
    if (ageDays < keepDays) {
      decisions[index] = decision("keep", `younger than ${keepDays} days (${ageDays.toFixed(1)}d)`);
      return;
    }
    const protectedDigest = isProtectedDigest(version, protectedDigests);
    if (protectedDigest) {
      decisions[index] = decision("keep", `protected digest (${protectedDigest.reason})`);
      return;
    }
    if (policyLatest.has(idKey(version))) {
      decisions[index] = decision(
        "keep",
        `latest ImagePolicy tag '${policyLatest.get(idKey(version))}'`,
      );
      return;
    }
    const protectedTag = tags.find(isProtectedTag);
    if (protectedTag) {
      decisions[index] = decision("keep", `protected tag '${protectedTag}'`);
      return;
    }
    if (isDeployVersion(tags)) {
      if (retainedDeployIds.has(idKey(version))) {
        decisions[index] = decision(
          "keep",
          `one of the ${DEPLOY_VERSIONS_TO_KEEP} newest deploy versions`,
        );
      } else {
        decisions[index] = decision(
          "delete",
          `deploy version older than ${keepDays} days beyond the newest ` +
            `${DEPLOY_VERSIONS_TO_KEEP} (${ageDays.toFixed(1)}d)`,
        );
      }
      return;
    }
    if (!tags.length) {
      decisions[index] = decision("delete", "untagged and older than the window");
      return;
    }
    const foreignTag = tags.find((tag) => !TREE_TAG.test(tag));
    if (foreignTag) {
      decisions[index] = decision("keep", `tag '${foreignTag}' is not a tree tag`);
      return;
    }
    decisions[index] = decision("delete", `only tree tags, ${ageDays.toFixed(1)}d old`);
  });

  for (let index = 0; index < list.length; index += 1) {
    if (decisions[index]?.action === "delete") {
      const digest = digestOf(list[index]);
      if (digest) {
        deletedDigests.add(digest);
      }
    }
  }

  list.forEach((version, index) => {
    const tags = tagList(version);
    if (!isReferrerVersion(tags)) {
      return;
    }
    const created = createdAt(version);
    const base = { id: version.id, tags, created_at: version.created_at ?? null };
    const decision = (action, reason) => ({ ...base, action, reason });

    if (idKey(version) === idKey(newest)) {
      decisions[index] = decision("keep", "newest version of the package");
      return;
    }
    if (created === null) {
      decisions[index] = decision("keep", "unknown creation date");
      return;
    }
    const ageDays = (now - created) / DAY_MS;
    if (ageDays < keepDays) {
      decisions[index] = decision("keep", `younger than ${keepDays} days (${ageDays.toFixed(1)}d)`);
      return;
    }
    const protectedDigest = isProtectedDigest(version, protectedDigests);
    if (protectedDigest) {
      decisions[index] = decision("keep", `protected digest (${protectedDigest.reason})`);
      return;
    }
    const subject = referrerSubject(tags);
    const protectedSubject = protectedDigests.find((entry) => entry.digest === subject);
    if (protectedSubject) {
      decisions[index] = decision(
        "keep",
        `referrer of protected digest ${subject} (${protectedSubject.reason})`,
      );
      return;
    }
    if (subject && deletedDigests.has(subject)) {
      decisions[index] = decision("delete", `subject digest ${subject} is deleted in this run`);
      return;
    }
    if (subject && !existingDigests.has(subject)) {
      decisions[index] = decision("delete", `subject digest ${subject} no longer exists in the package`);
      return;
    }
    decisions[index] = decision("keep", `subject digest ${subject} is kept`);
  });

  return {
    newest: newest?.id ?? null,
    decisions,
    delete: decisions.filter((item) => item.action === "delete"),
    keep: decisions.filter((item) => item.action === "keep"),
  };
}

const MANIFEST_TYPES = [
  "application/vnd.oci.image.index.v1+json",
  "application/vnd.oci.image.manifest.v1+json",
  "application/vnd.docker.distribution.manifest.list.v2+json",
  "application/vnd.docker.distribution.manifest.v2+json",
].join(", ");

async function registryJson(fetchImpl, url, headers) {
  const response = await fetchImpl(url, { headers });
  if (!response.ok) {
    throw new Error(`GET ${url}: HTTP ${response.status}`);
  }
  return response.json();
}

export async function indexChildren({ fetchImpl, token, owner, packageName, digests }) {
  const repository = `${owner}/${packageName}`;
  const { token: bearer } = await registryJson(
    fetchImpl,
    `https://ghcr.io/token?service=ghcr.io&scope=repository:${repository}:pull`,
    { Authorization: `Basic ${Buffer.from(`${owner}:${token}`).toString("base64")}` },
  );
  const children = [];
  for (const digest of digests) {
    const manifest = await registryJson(
      fetchImpl,
      `https://ghcr.io/v2/${repository}/manifests/${digest}`,
      { Authorization: `Bearer ${bearer}`, Accept: MANIFEST_TYPES },
    );
    for (const child of manifest.manifests ?? []) {
      children.push({ digest: child.digest, reason: `listed by kept index ${digest}` });
    }
  }
  return children;
}

export async function planWithIndexes(versions, options, readChildren) {
  const plan = planPackageCleanup(versions, options);
  if (!plan.delete.some((item) => !item.tags.length)) {
    return plan;
  }
  const digests = new Map(versions.map((version) => [version.id, digestOf(version)]));
  const kept = plan.keep.filter((item) => item.tags.length).map((item) => digests.get(item.id));
  const children = await readChildren(kept.filter(Boolean));
  return planPackageCleanup(versions, {
    ...options,
    protectedDigests: [...(options.protectedDigests ?? []), ...children],
  });
}

export function normalizeApiVersion(version) {
  return {
    id: version.id,
    name: version.name,
    created_at: version.created_at,
    updated_at: version.updated_at,
    metadata: { container: { tags: Array.isArray(version.tags) ? version.tags : [] } },
  };
}

export function formatPackageSummary(name, plan, { dryRun }) {
  const mode = dryRun ? "dry run" : "delete";
  const lines = [`### GHCR cleanup / ${name} (${mode})`, ""];
  if (!plan.decisions.length) {
    lines.push("- no versions found");
    return `${lines.join("\n")}\n`;
  }
  for (const item of plan.decisions) {
    const tags = item.tags.length ? item.tags.map((tag) => `\`${tag}\``).join(", ") : "untagged";
    lines.push(`- \`${item.id}\` ${tags} — **${item.action}**: ${item.reason}`);
  }
  lines.push(
    "",
    `- delete: ${plan.delete.length}, keep: ${plan.keep.length}`,
  );
  return `${lines.join("\n")}\n`;
}

export async function fetchVersions(github, { owner, ownerType, packageName }) {
  if (ownerType === "Organization") {
    return github.paginate(github.rest.packages.getAllPackageVersionsForPackageOwnedByOrg, {
      package_type: "container",
      package_name: packageName,
      org: owner,
      per_page: 100,
    });
  }
  return github.paginate(github.rest.packages.getAllPackageVersionsForPackageOwnedByUser, {
    package_type: "container",
    package_name: packageName,
    username: owner,
    per_page: 100,
  });
}

export async function deleteVersion(github, { owner, ownerType, packageName, versionId }) {
  if (ownerType === "Organization") {
    return github.rest.packages.deletePackageVersionForOrg({
      package_type: "container",
      package_name: packageName,
      org: owner,
      package_version_id: versionId,
    });
  }
  return github.rest.packages.deletePackageVersionForUser({
    package_type: "container",
    package_name: packageName,
    username: owner,
    package_version_id: versionId,
  });
}

function isNotFound(error) {
  return Number(error?.status) === 404;
}

export async function readPins(github, { owner, repo }) {
  const response = await github.rest.repos.getContent({
    owner,
    repo,
    path: PINS_PATH,
    ref: PINS_BRANCH,
  });
  const content = response?.data?.content;
  if (typeof content !== "string") {
    throw new Error(`${PINS_BRANCH}:${PINS_PATH} has no content`);
  }
  return Buffer.from(content, "base64").toString("utf8");
}

export async function runGithubScript({
  core,
  github,
  context,
  env = process.env,
  fetchImpl = fetch,
  policiesText = fs.readFileSync(path.join(env.GITHUB_WORKSPACE || ".", IMAGE_POLICIES_PATH), "utf8"),
}) {
  const dryRun = String(env.DRY_RUN || "false") === "true";
  const owner = context.repo.owner;
  const pins = pinnedDigests(await readPins(github, context.repo));
  const policies = imagePolicyPatterns(policiesText);
  if (!policies.size) {
    throw new Error(`${IMAGE_POLICIES_PATH} declares no ImagePolicy; refusing to clean up`);
  }
  const ownerType = context.payload?.repository?.owner?.type || "User";
  const packages = deployImagePackages();
  const summary = [];
  const failures = [];
  let deleted = 0;
  let selected = 0;

  core.info(
    `GHCR cleanup: ${packages.length} deploy package(s), owner ${owner} (${ownerType}), ` +
      `mode ${dryRun ? "dry run" : "delete"}, token ${env.TOKEN_SOURCE || "github.token"}`,
  );
  summary.push(
    `## GHCR cleanup (${dryRun ? "dry run" : "delete"})`,
    "",
    `- owner: \`${owner}\` (${ownerType})`,
    `- packages: ${packages.map((name) => `\`${name}\``).join(", ")}`,
    "",
  );

  for (const packageName of packages) {
    let versions;
    try {
      versions = await fetchVersions(github, { owner, ownerType, packageName });
    } catch (error) {
      if (isNotFound(error)) {
        core.info(`${packageName}: package not found, skipping`);
        summary.push(`### GHCR cleanup / ${packageName}`, "", "- package not found; skipped", "");
        continue;
      }
      throw error;
    }
    const plan = await planWithIndexes(
      versions,
      {
        protectedDigests: pins.get(packageName) || [],
        policyPatterns: policies.get(packageName) || [],
      },
      (digests) =>
        indexChildren({ fetchImpl, token: env.REGISTRY_TOKEN, owner, packageName, digests }),
    );
    core.info(
      `${packageName}: ${versions.length} version(s), ${plan.delete.length} to delete, ` +
        `${plan.keep.length} to keep`,
    );
    for (const item of plan.decisions) {
      core.info(
        `${packageName} ${item.id} [${item.tags.join(",") || "untagged"}] ${item.action}: ${item.reason}`,
      );
    }
    summary.push(formatPackageSummary(packageName, plan, { dryRun }));

    selected += plan.delete.length;
    if (dryRun) {
      continue;
    }
    for (const item of plan.delete) {
      try {
        await deleteVersion(github, { owner, ownerType, packageName, versionId: item.id });
        deleted += 1;
        core.info(`${packageName}: deleted version ${item.id}`);
      } catch (error) {
        const message = `${packageName} version ${item.id}: ${error?.message || error}`;
        failures.push(message);
        core.warning(`${message} (status ${error?.status ?? "unknown"})`);
        summary.push(`- **failed** \`${item.id}\`: ${error?.message || error}`);
      }
    }
  }

  summary.push(
    "",
    `- selected: ${selected}`,
    `- deleted: ${dryRun ? 0 : deleted}`,
    `- failures: ${failures.length}`,
    "",
  );
  await core.summary.addRaw(summary.join("\n")).write();

  if (failures.length) {
    const hint = String(env.TOKEN_SOURCE || "") === "GHCR_CLEANUP_TOKEN"
      ? "the GHCR_CLEANUP_TOKEN secret is set but was refused"
      : "GITHUB_TOKEN was refused; provision a GHCR_CLEANUP_TOKEN secret with package " +
        "delete permission and link it to this repository";
    throw new Error(
      `${failures.length} package version(s) could not be deleted; ${hint}. ` +
        "Example: " + failures[0],
    );
  }
  return { dryRun, packages, selected, deleted, failures };
}

function parseArgs(argv) {
  const args = { fixture: "", now: Date.now(), dryRun: true, help: false };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    switch (flag) {
      case "--fixture":
        args.fixture = argv[index + 1];
        index += 1;
        break;
      case "--now":
        args.now = Date.parse(argv[index + 1]);
        index += 1;
        break;
      case "--dry-run":
        args.dryRun = true;
        break;
      case "--delete":
        args.dryRun = false;
        break;
      case "--help":
        args.help = true;
        break;
      default:
        throw new Error(`unrecognized argument: ${flag}`);
    }
  }
  return args;
}

export function main(argv = process.argv.slice(2), log = console.log) {
  const args = parseArgs(argv);
  if (args.help) {
    log("usage: ghcr_cleanup.mjs --fixture <json> [--now <iso date>] [--dry-run]");
    return 0;
  }
  if (!args.fixture) {
    throw new Error("--fixture is required; the CLI never talks to GitHub");
  }
  if (!args.dryRun) {
    throw new Error("the local CLI is a dry run only; use the workflow to delete");
  }
  if (!Number.isFinite(args.now)) {
    throw new Error("--now must be an ISO date");
  }
  const fixture = JSON.parse(fs.readFileSync(args.fixture, "utf8"));
  const packages = fixture.packages || {};
  let selected = 0;
  for (const [name, versions] of Object.entries(packages)) {
    const plan = planPackageCleanup(versions, { now: args.now });
    selected += plan.delete.length;
    log(formatPackageSummary(name, plan, { dryRun: true }));
  }
  log(`dry run: ${selected} version(s) would be deleted`);
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    process.exitCode = main();
  } catch (error) {
    console.error(error?.stack || String(error));
    process.exitCode = 1;
  }
}
