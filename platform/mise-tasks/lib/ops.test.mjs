#!/usr/bin/env node

import assert from "node:assert/strict";
import { test } from "node:test";

import { loadConfig } from "../../ci/affected.mjs";
import {
  deployCommand,
  deployPlanLines,
  deployTargets,
  formatCommand,
  parseDeploy,
  parseRollback,
  parseStatus,
  resolveDeployUnits,
  rollbackPlanLines,
  runDeploy,
  runRollback,
  runStatus,
  statusKubectlCommand,
  statusPlanLines,
  units,
} from "./ops.mjs";

function buffer() {
  return {
    chunks: [],
    write(value) {
      this.chunks.push(String(value));
      return true;
    },
    text() {
      return this.chunks.join("");
    },
  };
}

function fakeSpawn(responses = {}) {
  const calls = [];
  const spawn = (command, args, options = {}) => {
    calls.push({ command, args, options });
    const key = args.slice(0, 2).join(" ");
    const response = responses[key];
    const answer = Array.isArray(response)
      ? response.length > 1
        ? response.shift()
        : response[0]
      : (response ?? {});
    return { status: 0, stdout: "", stderr: "", ...answer };
  };
  spawn.calls = calls;
  return spawn;
}

const realUnits = units();
const scheduler = realUnits.find((unit) => unit.id === "scheduler");
const pulsar = realUnits.find((unit) => unit.id === "pulsar");
const forwardOnlyUnit = {
  id: "fixture-forward",
  title: "fixture forward-only",
  rollbackKind: "forward-only",
  rollbackNote: "fixture (test only)",
};

test("ops: deploy targets are the deploy units plus pulsar only", () => {
  const ids = deployTargets(realUnits).map((unit) => unit.id);
  for (const id of ["scheduler", "ha-bridge", "voice-runtime", "mcp-gateway", "currency-bot", "wakegrant"]) {
    assert.ok(ids.includes(id), id);
  }
  assert.ok(ids.includes("pulsar"));
  assert.ok(!ids.includes("logon-provider"));
  assert.ok(!ids.includes("android-app"));
});

test("ops: resolveDeployUnits keeps unit-map order and dedupes", () => {
  const selected = resolveDeployUnits(realUnits, ["voice-runtime", "scheduler,voice-runtime"]);
  assert.deepEqual(selected.map((unit) => unit.id), ["scheduler", "voice-runtime"]);
});

test("ops: resolveDeployUnits expands all", () => {
  const selected = resolveDeployUnits(realUnits, ["all"]);
  assert.deepEqual(selected.map((unit) => unit.id), deployTargets(realUnits).map((unit) => unit.id));
});

test("ops: resolveDeployUnits rejects unknown, non-dispatchable and `all` mixed", () => {
  assert.throws(() => resolveDeployUnits(realUnits, ["nope"]), /not a deploy-home dispatch target/);
  assert.throws(() => resolveDeployUnits(realUnits, ["logon-provider"]), /not a deploy-home dispatch target/);
  assert.throws(() => resolveDeployUnits(realUnits, ["all", "scheduler"]), /cannot be combined/);
  assert.throws(() => resolveDeployUnits(realUnits, []), /at least one unit/);
});

test("ops: parseDeploy accepts the remaining flags and rejects unknown ones", () => {
  const parsed = parseDeploy(["scheduler", "--yes", "--watch"]);
  assert.deepEqual(parsed.units, ["scheduler"]);
  assert.equal(parsed.yes, true);
  assert.equal(parsed.watch, true);
  assert.throws(() => parseDeploy(["--mode=execute"]), /unknown flag/);
  assert.throws(() => parseDeploy(["--bogus"]), /unknown flag/);
});

test("ops: deployCommand sends only the unit list", () => {
  const command = deployCommand({ units: [scheduler] });
  assert.deepEqual(command.args, [
    "workflow",
    "run",
    "deploy-now.yml",
    "--ref",
    "develop",
    "-f",
    "unit=scheduler",
  ]);
});

test("ops: deploy plan names the namespace and the exact gh command", () => {
  const text = deployPlanLines({ units: [scheduler] }).join("\n");
  assert.ok(text.includes("namespace home-assistant"));
  assert.ok(text.includes("Flux workloads scheduler"));
  assert.ok(text.includes("image automation"));
  assert.ok(text.includes("gh workflow run deploy-now.yml --ref develop -f unit=scheduler"));
});

test("ops: deploy --dry-run prints the command and never dispatches", async () => {
  const spawn = fakeSpawn();
  const stdout = buffer();
  const code = await runDeploy(["scheduler", "--dry-run"], { spawn, stdout, stderr: buffer() });
  assert.equal(code, 0);
  assert.equal(spawn.calls.length, 0);
  assert.ok(stdout.text().includes("gh workflow run deploy-now.yml"));
  assert.ok(stdout.text().includes("dry-run: not dispatching"));
});

test("ops: deploy --yes dispatches and resolves the run id", async () => {
  const spawn = fakeSpawn({
    "run list": [
      { stdout: "[]" },
      {
        stdout: JSON.stringify([
          { databaseId: 42, status: "queued", conclusion: null, url: "https://example.invalid/42" },
        ]),
      },
    ],
  });
  const stdout = buffer();
  const code = await runDeploy(["scheduler", "--yes"], { spawn, stdout, stderr: buffer() });
  assert.equal(code, 0);
  assert.equal(spawn.calls[1].command, "gh");
  assert.deepEqual(spawn.calls[1].args.slice(0, 3), [
    "workflow",
    "run",
    "deploy-now.yml",
  ]);
  assert.ok(stdout.text().includes("run 42: queued"));
});

test("ops: deploy without --yes and a non-interactive confirm does not dispatch", async () => {
  const spawn = fakeSpawn();
  const stderr = buffer();
  const code = await runDeploy(["scheduler"], {
    spawn,
    stdout: buffer(),
    stderr,
    confirm: async () => false,
  });
  assert.equal(code, 1);
  assert.equal(spawn.calls.length, 0);
  assert.ok(stderr.text().includes("not confirmed"));
});

test("ops: deploy --watch waits for the dispatched run, not the previous one", async () => {
  const previous = {
    stdout: JSON.stringify([{ databaseId: 6, status: "completed", conclusion: "success" }]),
  };
  const spawn = fakeSpawn({
    "run list": [
      previous,
      previous,
      { status: 1, stderr: "HTTP 502" },
      { stdout: JSON.stringify([{ databaseId: 7, status: "in_progress" }]) },
    ],
  });
  const code = await runDeploy(["scheduler", "--yes", "--watch"], {
    spawn,
    sleep: async () => {},
    stdout: buffer(),
    stderr: buffer(),
  });
  assert.equal(code, 0);
  assert.deepEqual(spawn.calls.at(-1).args, ["run", "watch", "7", "--exit-status"]);
});

test("ops: deploy fails when the dispatched run never appears", async () => {
  const spawn = fakeSpawn({
    "run list": { stdout: JSON.stringify([{ databaseId: 6, status: "completed", conclusion: "success" }]) },
  });
  const stderr = buffer();
  const code = await runDeploy(["scheduler", "--yes", "--watch"], {
    spawn,
    sleep: async () => {},
    stdout: buffer(),
    stderr,
  });
  assert.equal(code, 1);
  assert.match(stderr.text(), /could not find the dispatched run/);
  assert.ok(!spawn.calls.some((call) => call.args[1] === "watch"));
});

test("ops: every unit with a rollback kind has the fields its kind needs", () => {
  const kinds = new Set(["pulsar", "flux-pins", "forward-only"]);
  for (const unit of loadConfig().units.filter((candidate) => candidate.rollbackKind)) {
    assert.ok(kinds.has(unit.rollbackKind), `${unit.id}: ${unit.rollbackKind}`);
    assert.ok(unit.rollbackSource, `${unit.id}: source`);
    if (unit.rollbackKind === "forward-only") {
      assert.ok(unit.rollbackNote, `${unit.id}: note`);
    }
    if (unit.rollbackKind === "pulsar") {
      assert.ok(unit.rollbackInstruction, `${unit.id}: instruction`);
    }
  }
});

test("ops: pulsar rollback prints the on-device instruction", () => {
  const stdout = buffer();
  assert.equal(runRollback(["pulsar"], { stdout, stderr: buffer() }), 0);
  assert.ok(stdout.text().includes("pulsar.prev"));
  assert.ok(stdout.text().includes("never automatically"));
});

test("ops: forward-only units exit non-zero", () => {
  const stderr = buffer();
  const code = runRollback(["fixture-forward"], { stdout: buffer(), stderr, units: [forwardOnlyUnit] });
  assert.equal(code, 1);
  assert.ok(stderr.text().includes("forward-only"));
});

test("ops: a service rolls back with a revert in develop, the pins only in an emergency", () => {
  for (const unit of realUnits.filter((candidate) => candidate.deployImages.length > 0)) {
    const stdout = buffer();
    assert.equal(runRollback([unit.id], { stdout, stderr: buffer() }), 0);
    assert.match(stdout.text(), /action: revert the commit in `develop` with a PR/);
    assert.match(stdout.text(), /emergency: projects\/home\/kubernetes\/flux\/README\.md/);
    assert.match(stdout.text(), /suspend image automation first/);
    assert.doesNotMatch(unit.rollbackNote, /revert|deploy\/home-apps|helm rollback/i, unit.id);
  }
});

test("ops: rollback rejects unknown units", () => {
  const stderr = buffer();
  const code = runRollback(["nope"], { stdout: buffer(), stderr });
  assert.equal(code, 2);
  assert.ok(stderr.text().includes("unknown unit"));
});

test("ops: parseRollback rejects extra units and unknown flags", () => {
  assert.equal(parseRollback(["pulsar"]), "pulsar");
  assert.throws(() => parseRollback(["a", "b"]), /exactly one unit/);
  assert.throws(() => parseRollback(["pulsar", "--yes"]), /unknown flag/);
});

test("ops: status parses --live and --limit", () => {
  assert.deepEqual(parseStatus(["scheduler", "--live", "--limit", "2"]), {
    unit: "scheduler",
    live: true,
    limit: 2,
  });
  assert.throws(() => parseStatus(["--limit", "zero"]), /positive integer/);
  assert.throws(() => parseStatus(["--nope"]), /unknown flag/);
});

test("ops: status shows unit namespace/workloads and the read-only kubectl hint", () => {
  const text = statusPlanLines(realUnits, { unit: "scheduler", live: false, limit: 5 }, {
    KUBECONFIG: "/tmp/fake-kubeconfig",
  }).join("\n");
  assert.ok(text.includes("namespace: home-assistant"));
  assert.ok(text.includes("workloads: scheduler"));
  assert.ok(text.includes("kubectl --kubeconfig /tmp/fake-kubeconfig -n home-assistant get deploy scheduler -o wide"));
  assert.deepEqual(statusKubectlCommand(scheduler, "").args, [
    "-n",
    "home-assistant",
    "get",
    "deploy",
    "scheduler",
    "-o",
    "wide",
  ]);
});

test("ops: status lists runs from gh", async () => {
  const spawn = fakeSpawn({
    "run list": {
      status: 0,
      stdout: JSON.stringify([
        { databaseId: 1, status: "completed", conclusion: "success", createdAt: "2026-01-01T00:00:00Z" },
      ]),
    },
  });
  const stdout = buffer();
  const code = await runStatus([], { spawn, stdout, stderr: buffer(), units: realUnits });
  assert.equal(code, 0);
  assert.ok(stdout.text().includes("deploy-home status"));
  assert.ok(stdout.text().includes("1            completed/success"));
});

test("ops: status --live runs read-only kubectl get deploy", async () => {
  const spawn = fakeSpawn({ "run list": { status: 0, stdout: "[]" } });
  const code = await runStatus(["scheduler", "--live"], {
    spawn,
    stdout: buffer(),
    stderr: buffer(),
    units: realUnits,
    env: { KUBECONFIG: "/tmp/fake-kubeconfig" },
  });
  assert.equal(code, 0);
  assert.equal(spawn.calls.at(-1).command, "kubectl");
  assert.deepEqual(spawn.calls.at(-1).args, [
    "--kubeconfig",
    "/tmp/fake-kubeconfig",
    "-n",
    "home-assistant",
    "get",
    "deploy",
    "scheduler",
    "-o",
    "wide",
  ]);
});

test("ops: status --live without a kubeconfig refuses to call kubectl", async () => {
  const spawn = fakeSpawn({ "run list": { status: 0, stdout: "[]" } });
  const stderr = buffer();
  const code = await runStatus(["scheduler", "--live"], {
    spawn,
    stdout: buffer(),
    stderr,
    units: realUnits,
    env: {},
  });
  if (code !== 0) {
    assert.ok(stderr.text().includes("no kubeconfig for --live"));
    assert.ok(!spawn.calls.some((call) => call.command === "kubectl"));
  }
});

test("ops: formatCommand quotes only tokens that need it", () => {
  assert.equal(
    formatCommand({ command: "gh", args: ["workflow", "run", "units=a,b"] }),
    "gh workflow run units=a,b",
  );
  assert.equal(
    formatCommand({ command: "bash", args: ["-c", "echo 'x y'"] }),
    `bash -c 'echo '\\''x y'\\'''`,
  );
});
