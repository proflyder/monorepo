#!/usr/bin/env node

import { spawnSync } from "node:child_process";
import { lstatSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";

export const DEFAULT_WAIT_MS = 300_000;
export const DEFAULT_POLL_MS = 5_000;

const UNITS = { "": 1, K: 1024, M: 1024 ** 2, G: 1024 ** 3 };

export function parseSize(value) {
  const match = /^([1-9]\d*)([KMG]?)$/.exec(String(value ?? ""));
  if (!match) {
    throw new Error(`cache limit '${value}' is not a size such as 4G`);
  }
  return Number(match[1]) * UNITS[match[2]];
}

function unlessVanished(read, fallback) {
  try {
    return read();
  } catch (error) {
    if (error.code === "ENOENT") {
      return fallback;
    }
    throw error;
  }
}

export function treeBytes(root) {
  let total = 0;
  const pending = [root];
  while (pending.length) {
    const directory = pending.pop();
    const entries = directory === root
      ? readdirSync(directory, { withFileTypes: true })
      : unlessVanished(() => readdirSync(directory, { withFileTypes: true }), []);
    for (const entry of entries) {
      const target = path.join(directory, entry.name);
      if (entry.isDirectory()) {
        pending.push(target);
      } else {
        total += unlessVanished(() => lstatSync(target).size, 0);
      }
    }
  }
  return total;
}

function stopBazel() {
  const result = spawnSync("bazel", ["shutdown"], { stdio: "inherit" });
  if (result.status !== 0) {
    throw new Error("bazel shutdown failed");
  }
}

export async function enforceLimit({
  limit,
  measure,
  shutdown = stopBazel,
  waitMs = DEFAULT_WAIT_MS,
  pollMs = DEFAULT_POLL_MS,
  sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  log = console.log,
}) {
  const max = parseSize(limit);
  let size = measure();
  log(`disk-cache: ${size} bytes before garbage collection, limit ${max}`);
  for (let waited = 0; size > max && waited < waitMs; waited += pollMs) {
    await sleep(pollMs);
    size = measure();
  }
  shutdown();
  size = measure();
  log(`disk-cache: ${size} bytes after garbage collection`);
  if (size > max) {
    throw new Error(`the disk cache holds ${size} bytes after garbage collection, limit ${max}`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const [limit, directory = path.join(homedir(), ".cache/bazel-disk")] = process.argv.slice(2);
    await enforceLimit({ limit, measure: () => treeBytes(directory) });
  } catch (error) {
    console.error(`::error title=disk-cache::${error.message}`);
    process.exit(1);
  }
}
