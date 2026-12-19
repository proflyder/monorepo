import assert from "node:assert/strict";
import test from "node:test";

import { CEILING, FLOOR, androidVersionCode } from "./android_version_code.mjs";

test("the versionCode is the build time in whole seconds", () => {
  assert.equal(androidVersionCode(1_766_000_000_999), 1_766_000_000);
});

test("a build made later always gets a higher versionCode, whatever the channel", () => {
  const develop = androidVersionCode(Date.UTC(2026, 11, 19, 10, 0, 0));
  const preview = androidVersionCode(Date.UTC(2026, 11, 19, 10, 0, 1));
  const release = androidVersionCode(Date.UTC(2026, 11, 19, 11, 0, 0));
  assert.ok(develop < preview && preview < release);
});

test("the versionCode stays above every code already shipped", () => {
  assert.throws(() => androidVersionCode(FLOOR * 1000), /shipped floor/);
  assert.throws(() => androidVersionCode(0), /shipped floor/);
});

test("the versionCode never passes the Android maximum", () => {
  assert.equal(androidVersionCode(CEILING * 1000), CEILING);
  assert.throws(() => androidVersionCode((CEILING + 1) * 1000), /Android limit/);
});

test("a non-numeric build time is rejected", () => {
  assert.throws(() => androidVersionCode("soon"), /milliseconds/);
});
