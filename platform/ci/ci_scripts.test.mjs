import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import * as affected from "./affected.mjs";
import {
  ciScriptGraph,
  classifyCiScript,
  fileReferences,
  inCiScriptScope,
  reachableFiles,
  workflowFiles,
} from "./ci_scripts.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "../..");
const graph = ciScriptGraph(REPO);

function plan(changed) {
  const config = affected.loadConfig();
  const result = affected.route(config, changed, { root: REPO, base: "b" });
  const entries = affected.matrixEntries(result, config);
  return {
    result,
    jobs: ["android", "bazel", "unit", "js", "native"].reduce(
      (total, key) => total + (entries[key]?.length ?? 0),
      0,
    ),
    deploy: affected.deployEntries(result, config).length,
  };
}

function fixture(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "ci-scripts-"));
  for (const [file, text] of Object.entries(files)) {
    fs.mkdirSync(path.join(root, path.dirname(file)), { recursive: true });
    fs.writeFileSync(path.join(root, file), text);
  }
  return root;
}

test("fileReferences follows local uses, platform paths, mise tasks and relative imports", () => {
  const root = fixture({
    ".github/workflows/ci.yml": "jobs:\n  a:\n    uses: ./.github/workflows/_x.yml\n",
    ".github/workflows/_x.yml":
      "steps:\n  - uses: ./.github/actions/cache\n  - run: mise run lint:shell\n  - run: node platform/ci/run.mjs platform/ci/*.test.mjs\n",
    ".github/actions/cache/action.yml": "runs:\n  using: composite\n",
    "platform/mise-tasks/lint/shell.sh": "exec \"$ROOT/platform/ci/lint.mjs\"\n",
    "platform/ci/run.mjs": 'import x from "./lib.mjs";\n',
    "platform/ci/lib.mjs": "",
    "platform/ci/lint.mjs": "",
    "platform/ci/tool.mjs": "",
    "platform/ci/tool.test.mjs": "",
  });
  assert.deepEqual(
    [...fileReferences(root, ".github/workflows/_x.yml", fs.readFileSync(path.join(root, ".github/workflows/_x.yml"), "utf8"))].sort(),
    [".github/actions/cache/action.yml", "platform/ci/run.mjs", "platform/mise-tasks/lint/shell.sh"],
  );
  const reached = reachableFiles(root, [".github/workflows/ci.yml"]);
  for (const file of ["platform/ci/run.mjs", "platform/ci/lib.mjs", "platform/ci/lint.mjs", "platform/mise-tasks/lint/shell.sh"]) {
    assert.ok(reached.has(file), file);
  }
  assert.ok(!reached.has("platform/ci/tool.mjs"));
  assert.ok(!reached.has("platform/ci/tool.test.mjs"));
  fs.rmSync(root, { recursive: true, force: true });
});

test("real repo: operator tools are not PR CI scripts, CI entry points are", () => {
  assert.equal(classifyCiScript("platform/ci/safe-merge.mjs", graph), "operator");
  assert.equal(classifyCiScript("platform/ci/safe-merge.test.mjs", graph), "operator");
  assert.equal(classifyCiScript("platform/mise-tasks/pr/merge.sh", graph), "operator");
  for (const file of [
    "platform/ci/affected.mjs",
    "platform/ci/units.mjs",
    "platform/ci/ci_gate.mjs",
    "platform/ci/ci_scripts.mjs",
    "platform/mise-tasks/ci/unit.sh",
  ]) {
    assert.equal(classifyCiScript(file, graph), "pr-ci", file);
  }
  assert.equal(classifyCiScript("platform/mise-tasks/lint/comments.sh", graph), "quality");
  assert.equal(classifyCiScript("platform/ci/rebuild.mjs", graph), "workflow");
});

test("real repo: no script a workflow references is classified operator-only", () => {
  const referenced = new Set();
  for (const workflow of workflowFiles(REPO)) {
    const text = fs.readFileSync(path.join(REPO, workflow), "utf8");
    for (const file of fileReferences(REPO, workflow, text)) {
      referenced.add(file);
    }
  }
  const scoped = [...referenced].filter(inCiScriptScope);
  assert.ok(scoped.includes("platform/ci/affected.mjs"));
  for (const file of scoped) {
    assert.notEqual(classifyCiScript(file, graph), "operator", file);
  }
});

test("real repo: this PR's file set plans no unit jobs and no deploys", () => {
  const { result, jobs, deploy } = plan([
    "docs/GIT.md",
    "platform/ci/safe-merge.mjs",
    "platform/ci/safe-merge.test.mjs",
    "platform/mise-tasks/pr/merge.sh",
  ]);
  assert.equal(jobs, 0);
  assert.equal(deploy, 0);
  assert.equal(result.deployControl, false);
  assert.equal(result.routes.quality.units.length, 1);
});

test("real repo: operator mise tasks and Markdown plan only the quality job", () => {
  assert.equal(plan(["platform/mise-tasks/admin/service-token-init.sh"]).jobs, 0);
  const docs = plan(["docs/GIT.md", "README.md"]);
  assert.equal(docs.jobs, 0);
  assert.equal(docs.result.docsOnly, true);
});

test("real repo: a PR CI script change still runs every unit", () => {
  const all = plan(["platform/ci/affected.mjs"]);
  const mise = plan(["platform/mise-tasks/ci/unit.sh"]);
  assert.ok(all.jobs > 20);
  assert.equal(mise.jobs, all.jobs);
  assert.ok(all.result.warnings.some((line) => /PR CI executes changed platform\/ci\/affected\.mjs/.test(line)));
});
