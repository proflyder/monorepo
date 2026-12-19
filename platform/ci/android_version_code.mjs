#!/usr/bin/env node

import process from "node:process";
import { fileURLToPath } from "node:url";

export const FLOOR = 1_700_000_000;
export const CEILING = 2_100_000_000;

export function androidVersionCode(epochMillis) {
  const millis = Number(epochMillis);
  if (!Number.isFinite(millis)) {
    throw new Error(`build time must be a number of milliseconds, got '${epochMillis}'`);
  }
  const code = Math.floor(millis / 1000);
  if (code <= FLOOR) {
    throw new Error(`versionCode ${code} is not above the shipped floor ${FLOOR}; check the runner clock`);
  }
  if (code > CEILING) {
    throw new Error(`versionCode ${code} exceeds the Android limit ${CEILING}`);
  }
  return code;
}

export function main(now = Date.now()) {
  process.stdout.write(`${androidVersionCode(now)}\n`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main();
}
