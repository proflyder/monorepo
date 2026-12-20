#!/usr/bin/env node

import process from "node:process";
import { pathToFileURL } from "node:url";

export const DEVELOP_REF = "refs/heads/develop";
export const PAGE_SIZE = 100;

function created(entry) {
  const value = Date.parse(String(entry?.created_at ?? ""));
  return Number.isFinite(value) ? value : NaN;
}

export function supersededEntries(entries, { family, keep, ref = DEVELOP_REF }) {
  if (!family || !keep || !keep.startsWith(family)) {
    throw new Error(`key '${keep}' is not in family '${family}'`);
  }
  const sameFamily = entries.filter(
    (entry) => entry.ref === ref && String(entry.key).startsWith(family),
  );
  const kept = sameFamily.filter((entry) => entry.key === keep);
  if (!kept.length) {
    return { kept: null, superseded: [] };
  }
  const newest = kept.reduce((a, b) => (created(b) > created(a) ? b : a));
  const cutoff = created(newest);
  if (!Number.isFinite(cutoff)) {
    return { kept: newest, superseded: [] };
  }
  const superseded = sameFamily
    .filter((entry) => entry.key !== keep && Number.isFinite(created(entry)) && created(entry) < cutoff)
    .sort((a, b) => created(a) - created(b));
  return { kept: newest, superseded };
}

async function api(fetchImpl, token, method, url) {
  const response = await fetchImpl(url, {
    method,
    headers: {
      Accept: "application/vnd.github+json",
      Authorization: `Bearer ${token}`,
      "X-GitHub-Api-Version": "2022-11-28",
    },
  });
  if (method === "DELETE" && response.status === 404) {
    return { gone: true };
  }
  if (!response.ok) {
    throw new Error(`${method} ${url}: HTTP ${response.status} ${await response.text()}`);
  }
  return method === "DELETE" ? {} : response.json();
}

export async function listFamily({ fetchImpl = fetch, token, repository, family, ref = DEVELOP_REF, apiUrl = "https://api.github.com" }) {
  const entries = [];
  for (let page = 1; ; page += 1) {
    const query = new URLSearchParams({ key: family, ref, per_page: String(PAGE_SIZE), page: String(page) });
    const body = await api(fetchImpl, token, "GET", `${apiUrl}/repos/${repository}/actions/caches?${query}`);
    const batch = body.actions_caches ?? [];
    entries.push(...batch);
    if (batch.length < PAGE_SIZE) {
      return entries;
    }
  }
}

export async function prune({ fetchImpl = fetch, token, repository, family, keep, ref = DEVELOP_REF, apiUrl = "https://api.github.com", log = console.log }) {
  const entries = await listFamily({ fetchImpl, token, repository, family, ref, apiUrl });
  const { kept, superseded } = supersededEntries(entries, { family, keep, ref });
  if (!kept) {
    log(`cache-prune: '${keep}' is not listed yet; nothing deleted in '${family}'`);
    return [];
  }
  const deleted = [];
  for (const entry of superseded) {
    const result = await api(fetchImpl, token, "DELETE", `${apiUrl}/repos/${repository}/actions/caches/${entry.id}`);
    const mb = Math.round((entry.size_in_bytes ?? 0) / 1048576);
    log(`cache-prune: ${result.gone ? "already gone" : "deleted"} ${entry.key} (${mb} MB, ${entry.created_at})`);
    deleted.push(entry.key);
  }
  log(`cache-prune: kept ${kept.key}; ${superseded.length} superseded entr${superseded.length === 1 ? "y" : "ies"} in '${family}'`);
  return deleted;
}

export function parseArgs(argv) {
  const args = {};
  for (let index = 0; index < argv.length; index += 2) {
    const name = argv[index];
    if (!["--family", "--keep"].includes(name) || argv[index + 1] === undefined) {
      throw new Error("usage: cache_prune.mjs --family <key prefix> --keep <saved key>");
    }
    args[name.slice(2)] = argv[index + 1];
  }
  if (!args.family || !args.keep) {
    throw new Error("usage: cache_prune.mjs --family <key prefix> --keep <saved key>");
  }
  return args;
}

async function main() {
  const { family, keep } = parseArgs(process.argv.slice(2));
  const ref = process.env.GITHUB_REF ?? "";
  if (ref !== DEVELOP_REF) {
    console.log(`cache-prune: ref '${ref}' is not develop; nothing deleted`);
    return;
  }
  await prune({
    token: process.env.GH_TOKEN,
    repository: process.env.GITHUB_REPOSITORY,
    apiUrl: process.env.GITHUB_API_URL ?? "https://api.github.com",
    family,
    keep,
  });
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main().catch((error) => {
    console.error(`::error title=cache-prune::${error.message}`);
    process.exit(1);
  });
}
