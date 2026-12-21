import assert from "node:assert/strict";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { check, globToRegExp, hasCyrillic, main, parseAllowlist } from "./no_cyrillic.mjs";

const RUSSIAN = String.fromCodePoint(0x43f, 0x440, 0x438, 0x432, 0x435, 0x442);

test("globs match single segments, deep trees and exact files", () => {
  assert.ok(globToRegExp("a/*.yaml").test("a/b.yaml"));
  assert.ok(!globToRegExp("a/*.yaml").test("a/c/b.yaml"));
  assert.ok(globToRegExp("a/**/values-ru/strings.xml").test("a/x/y/values-ru/strings.xml"));
  assert.ok(globToRegExp("a/**/b.txt").test("a/b.txt"));
  assert.ok(globToRegExp("a/b.c").test("a/b.c"));
  assert.ok(!globToRegExp("a/b.c").test("a/bxc"));
});

test("binary files and Latin text are not Cyrillic", () => {
  assert.equal(hasCyrillic(Buffer.from(`x\0${RUSSIAN}`)), false);
  assert.equal(hasCyrillic(Buffer.from("plain text")), false);
  assert.equal(hasCyrillic(Buffer.from(`say ${RUSSIAN}`)), true);
});

test("an entry without a reason is a problem", () => {
  const { entries, problems } = parseAllowlist("a/b.txt\n\nc/d.txt  spoken by TTS\n");
  assert.equal(entries.length, 1);
  assert.equal(entries[0].reason, "spoken by TTS");
  assert.match(problems[0], /:1: entry needs a path glob and a reason/);
});

test("files outside the allowlist fail with their first Cyrillic line", () => {
  const files = [
    { file: "ui/strings.xml", text: `<s>${RUSSIAN}</s>` },
    { file: "tool/main.rs", text: `fn main() {}\nlet x = "${RUSSIAN}";\n` },
  ];
  const { violations, problems } = check(files, "ui/*.xml  UI shown to Russian users\n");
  assert.deepEqual(violations, [`tool/main.rs:2: let x = "${RUSSIAN}";`]);
  assert.deepEqual(problems, []);
});

test("an entry that matches nothing is stale", () => {
  const { problems } = check([], "gone/file.txt  was spoken\n");
  assert.match(problems[0], /gone\/file\.txt matches no file with Cyrillic/);
});

test("the repository has no Cyrillic outside the allowlist", () => {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
  assert.equal(main(root), 0);
});
