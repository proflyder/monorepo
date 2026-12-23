import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SCRIPTS = {
  "platform/android/sign-release.sh": ["<in.apk> <out.apk>", "SIGNING_KEYSTORE", "SIGNING_CERT_SHA256"],
  "projects/mobile/android/distribute.sh": ["--dry-run", "--ci", "--upload-only", "--release-info"],
  "projects/home/cloudflare/heartbeat/deploy.sh": ["--secrets"],
  "projects/home/kubernetes/external-secrets/deploy.sh": ["--skip-secrets"],
  "projects/home/kubernetes/ha-config-sync/bootstrap.sh": ["--dry-run"],
  "projects/home/kubernetes/openbao/deploy.sh": ["--skip-dns"],
  "projects/home/kubernetes/openbao/verify.sh": ["--kubernetes"],
};

function run(script, ...args) {
  const env = { PATH: process.env.PATH, HOME: process.env.HOME };
  return spawnSync("bash", [path.join(ROOT, script), ...args], { encoding: "utf8", env });
}

for (const [script, mentions] of Object.entries(SCRIPTS)) {
  test(`${script} --help describes the script without any setup`, () => {
    const result = run(script, "--help");
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /^usage: /);
    assert.doesNotMatch(result.stdout, /set -euo pipefail|\$\(/);
    for (const mention of mentions) {
      assert.ok(result.stdout.includes(mention), `${mention} is missing`);
    }
  });
}

test("sign-release.sh names its arguments when they are wrong", () => {
  const result = run("platform/android/sign-release.sh", "only-one.apk");
  assert.equal(result.status, 2);
  assert.match(result.stderr, /^usage: sign-release.sh <in.apk> <out.apk>/);
});
