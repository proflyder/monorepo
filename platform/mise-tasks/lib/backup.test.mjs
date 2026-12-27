#!/usr/bin/env node

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  SSH_HOSTS,
  TARGETS,
  byId,
  resolveTargets,
  slugifyHeading,
  validateTargets,
} from "../../ops/backups.mjs";
import {
  actionCommand,
  listLines,
  nowPlanLines,
  parseBackupArgs,
  runList,
  runNow,
  runStatus,
  runVerify,
  verifyPlanLines,
} from "./backup.mjs";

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

function fakeSpawn(answers = []) {
  const calls = [];
  const spawn = (command, args, options = {}) => {
    calls.push({ command, args, options });
    const answer = answers.shift() ?? { status: 0, stdout: "", stderr: "" };
    return { status: 0, stdout: "", stderr: "", ...answer };
  };
  spawn.calls = calls;
  return spawn;
}

const opts = (extra = {}) => ({
  root: "/repo",
  sshConfig: "/home/u/.ssh/home-lab/config",
  ...extra,
});

test("backup: registry validates against the real docs", () => {
  assert.deepEqual(validateTargets(), []);
  const ids = TARGETS.map((target) => target.id);
  assert.equal(new Set(ids).size, ids.length);
});

test("backup: documented targets are present", () => {
  for (const id of [
    "pve-vzdump",
    "ha-supervisor",
    "offsite-restic",
    "t3-threads",
    "bb-db",
    "scheduler-db",
    "openbao-raft",
  ]) {
    assert.ok(byId(TARGETS, id), id);
  }
});

test("backup: every restore_doc names an existing docs file and heading", () => {
  for (const target of TARGETS) {
    assert.match(target.restore_doc, /^docs\/[^#]+\.md#.+$/, target.id);
  }
});

test("backup: ssh actions use only documented aliases", () => {
  for (const target of TARGETS) {
    for (const field of ["status", "run", "verify"]) {
      const action = target[field];
      if (action?.ssh) {
        assert.ok(SSH_HOSTS.includes(action.ssh), `${target.id}.${field}`);
      }
    }
  }
});

test("backup: slugifyHeading follows GitHub anchors", () => {
  assert.equal(slugifyHeading("Backup / restore"), "backup--restore");
  assert.equal(
    slugifyHeading("Offsite backup (Google Drive + restic)"),
    "offsite-backup-google-drive--restic",
  );
  assert.equal(slugifyHeading("Scheduler из SQLite"), "scheduler-из-sqlite");
});

test("backup: validation rejects duplicates, missing fields and bad docs links", () => {
  const readFile = () => "# Backup\n\n## Offsite backup (Google Drive + restic)\n";
  const fs = {
    existsSync: (target) => target.endsWith("OPERATIONS.md"),
    readFileSync: readFile,
  };
  const base = {
    id: "one",
    title: "t",
    schedule: "s",
    where: "w",
    status: null,
    run: null,
    verify: null,
    manual_note: "by hand",
    restore_doc: "docs/OPERATIONS.md#backup",
  };
  assert.deepEqual(validateTargets([base], { fs }), []);

  const problems = validateTargets(
    [
      base,
      { ...base, id: "one" },
      { ...base, id: "two", title: "" },
      { ...base, id: "three", restore_doc: "docs/OPERATIONS.md#nope" },
      { ...base, id: "four", restore_doc: "docs/MISSING.md#backup" },
      { ...base, id: "five", run: null, manual_note: "" },
      { ...base, id: "six", status: { ssh: "router", shell: "true" } },
      { ...base, id: "seven", verify: { shell: "" } },
      { ...base, id: "eight", run: { shell: "kubectl get pods" } },
      { ...base, id: "nine", run: { ssh: "k3s", kube: true, shell: "true" } },
      { ...base, id: "ten", status: { shell: "true" } },
    ],
    { fs },
  );
  assert.ok(problems.some((problem) => problem.includes("duplicate target ids: one")));
  assert.ok(problems.some((problem) => problem.includes("two: missing 'title'")));
  assert.ok(problems.some((problem) => problem.includes("three: restore_doc anchor")));
  assert.ok(problems.some((problem) => problem.includes("four: restore_doc file is missing")));
  assert.ok(problems.some((problem) => problem.includes("five: run is null but manual_note is empty")));
  assert.ok(problems.some((problem) => problem.includes("six: 'status' must be null")));
  assert.ok(problems.some((problem) => problem.includes("seven: 'verify' must be null")));
  assert.ok(problems.some((problem) => problem.includes("eight: 'run' runs kubectl or helm without")));
  assert.ok(problems.some((problem) => problem.includes("nine: 'run' must be null")));
  assert.ok(problems.some((problem) => problem.includes("ten: status needs successes")));
});

test("backup: resolveTargets defaults, expands all and rejects unknown ids", () => {
  assert.deepEqual(
    resolveTargets(TARGETS, [], { defaultAll: true }).map((target) => target.id),
    TARGETS.map((target) => target.id),
  );
  assert.throws(() => resolveTargets(TARGETS, []), /name a target/);
  assert.deepEqual(
    resolveTargets(TARGETS, ["bb-db,pve-vzdump"]).map((target) => target.id),
    ["pve-vzdump", "bb-db"],
  );
  assert.deepEqual(resolveTargets(TARGETS, ["all"]), TARGETS);
  assert.throws(() => resolveTargets(TARGETS, ["nope"]), /unknown target/);
  assert.throws(() => resolveTargets(TARGETS, ["all", "bb-db"]), /cannot be combined/);
});

test("backup: parseBackupArgs rejects unknown flags", () => {
  assert.deepEqual(parseBackupArgs(["bb-db", "--yes", "--dry-run"]), {
    targets: ["bb-db"],
    yes: true,
    dryRun: true,
    help: false,
  });
  assert.throws(() => parseBackupArgs(["--nope"]), /unknown flag/);
});

test("backup: actionCommand builds ssh and local commands", () => {
  assert.deepEqual(
    actionCommand({ ssh: "k3s", shell: "systemctl list-timers" }, opts()),
    {
      command: "ssh",
      args: [
        "-F",
        "/home/u/.ssh/home-lab/config",
        "k3s",
        "systemctl list-timers",
      ],
    },
  );
  assert.deepEqual(actionCommand({ shell: "true" }, opts()), {
    command: "bash",
    args: ["-c", "true"],
    cwd: "/repo",
  });
  assert.equal(actionCommand(null), null);
});

test("backup: list prints an offline table with every target", () => {
  const stdout = buffer();
  assert.equal(runList([], { stdout }), 0);
  const text = stdout.text();
  for (const target of TARGETS) {
    assert.ok(text.includes(target.id), target.id);
  }
  assert.ok(text.includes("schedule"));
  assert.ok(text.includes("where"));
});

test("backup: status --dry-run prints commands and never spawns", () => {
  const spawn = fakeSpawn();
  const stdout = buffer();
  assert.equal(runStatus(["--dry-run"], { spawn, stdout, ...opts() }), 0);
  assert.equal(spawn.calls.length, 0);
  assert.match(stdout.text(), /\[dry-run\] offsite-restic: ssh -F/);
  assert.match(
    stdout.text(),
    /\[dry-run\] openbao-raft: \S*fnox\.sh -P kube exec -- \S*with-kube-tunnel\.sh bash -c/,
  );
  assert.match(stdout.text(), /\[manual\] ha-supervisor/);
  assert.match(stdout.text(), /dry-run: not probing/);
});

test("backup: status reports ok/fail/manual and exits non-zero on failure", () => {
  const now = Date.parse("2026-12-23T12:00:00Z");
  const hoursAgo = (hours) => now / 1000 - hours * 3600;
  const archives = (hours) =>
    JSON.stringify(
      Object.entries(hours).flatMap(([vmid, age]) => [
        { vmid: Number(vmid), ctime: hoursAgo(age) },
        { vmid: Number(vmid), ctime: hoursAgo(age + 24) },
      ]),
    );
  const probe = (id, stdoutText) => {
    const stdout = buffer();
    const spawn = fakeSpawn([{ status: 0, stdout: stdoutText }]);
    return { code: runStatus([id], { spawn, stdout, now, ...opts() }), text: stdout.text() };
  };

  const fresh = probe("pve-vzdump", archives({ 100: 8, 101: 8, 102: 8, 103: 8 }));
  assert.equal(fresh.code, 0);
  assert.match(fresh.text, /\[ok\] {3}pve-vzdump: 100: 2026-12-23T04:00Z \(8h ago\)/);

  const oneStale = probe("pve-vzdump", archives({ 100: 8, 101: 720, 102: 8 }));
  assert.equal(oneStale.code, 1);
  assert.match(oneStale.text, /\[fail\] pve-vzdump: 101: .*720h ago\), limit 30h; 103: no successful backup/);

  const prom = (success, age) =>
    `# HELP x\nhome_offsite_backup_last_success_timestamp_seconds ${hoursAgo(age)}\n` +
    `home_offsite_backup_last_run_success ${success}\n`;
  assert.equal(probe("offsite-restic", prom(1, 7)).code, 0);
  assert.equal(probe("offsite-restic", prom(1, 31)).code, 1);
  assert.match(probe("offsite-restic", prom(0, 7)).text, /the last run failed/);
  assert.match(probe("offsite-restic", "").text, /\[fail\] offsite-restic: metric .* is missing/);

  const threads = (success, age) =>
    `home_t3_backup_last_run_success ${success}\n` +
    `home_t3_backup_last_copy_timestamp_seconds ${hoursAgo(age)}\n`;
  assert.equal(probe("t3-threads", threads(1, 71)).code, 0);
  assert.equal(probe("t3-threads", threads(1, 73)).code, 1);
  assert.match(probe("t3-threads", threads(0, 1)).text, /the last run failed/);

  const files = (db, tgz) =>
    `/var/backups/bb/bb.db ${hoursAgo(db)}\n/var/backups/bb/bb-server-export.tgz ${hoursAgo(tgz)}\n`;
  assert.equal(probe("bb-db", files(9, 9)).code, 0);
  assert.match(probe("bb-db", files(9, 50)).text, /\[fail\] bb-db: bb-server-export\.tgz/);

  assert.equal(probe("openbao-raft", "2026-12-23T03:17:20Z").code, 0);
  assert.equal(probe("openbao-raft", "2026-12-01T03:17:20Z").code, 1);
  assert.match(probe("openbao-raft", "").text, /snapshot: no successful backup/);

  const failStdout = buffer();
  const failSpawn = fakeSpawn([{ status: 1, stderr: "ssh: connect failed\n" }]);
  assert.equal(runStatus(["bb-db"], { spawn: failSpawn, stdout: failStdout, ...opts() }), 1);
  assert.match(failStdout.text(), /\[fail\] bb-db: ssh: connect failed/);
  assert.match(failStdout.text(), /1 fail/);

  const manualStdout = buffer();
  const manualSpawn = fakeSpawn();
  assert.equal(
    runStatus(["ha-supervisor"], { spawn: manualSpawn, stdout: manualStdout, ...opts() }),
    0,
  );
  assert.equal(manualSpawn.calls.length, 0);
  assert.match(manualStdout.text(), /1 manual/);
});

test("backup: now --dry-run prints the documented command and doesn't spawn", async () => {
  const spawn = fakeSpawn();
  const stdout = buffer();
  assert.equal(
    await runNow(["offsite-restic", "--dry-run"], { spawn, stdout, ...opts() }),
    0,
  );
  assert.equal(spawn.calls.length, 0);
  const text = stdout.text();
  assert.match(text, /backup now offsite-restic/);
  assert.match(text, /systemctl start offsite-backup\.service/);
  assert.match(text, /restore: docs\/OPERATIONS\.md#/);
  assert.match(text, /dry-run: nothing executed/);
});

test("backup: now runs only with --yes and never runs a UI-only target", async () => {
  const spawn = fakeSpawn([{ status: 0 }]);
  const stdout = buffer();
  assert.equal(
    await runNow(["pve-vzdump", "--yes"], { spawn, stdout, ...opts() }),
    0,
  );
  assert.equal(spawn.calls.length, 1);
  assert.equal(spawn.calls[0].command, "ssh");
  assert.match(spawn.calls[0].args.at(-1), /^vzdump 101 /);

  const declinedSpawn = fakeSpawn();
  const declinedStdout = buffer();
  assert.equal(
    await runNow(["pve-vzdump"], {
      spawn: declinedSpawn,
      stdout: declinedStdout,
      confirm: async () => false,
      ...opts(),
    }),
    1,
  );
  assert.equal(declinedSpawn.calls.length, 0);

  const manualSpawn = fakeSpawn();
  const manualStdout = buffer();
  assert.equal(
    await runNow(["ha-supervisor", "--yes"], {
      spawn: manualSpawn,
      stdout: manualStdout,
      ...opts(),
    }),
    0,
  );
  assert.equal(manualSpawn.calls.length, 0);
  assert.match(manualStdout.text(), /UI-only target; nothing was executed/);
});

test("backup: now needs exactly one known target", async () => {
  const stderr = buffer();
  assert.equal(
    await runNow([], { stdout: buffer(), stderr, spawn: fakeSpawn(), ...opts() }),
    2,
  );
  assert.match(stderr.text(), /name a target/);

  const unknownStderr = buffer();
  assert.equal(
    await runNow(["nope"], {
      stdout: buffer(),
      stderr: unknownStderr,
      spawn: fakeSpawn(),
      ...opts(),
    }),
    2,
  );
  assert.match(unknownStderr.text(), /unknown target/);
});

test("backup: now plan lists manual-only and restore docs", () => {
  const lines = nowPlanLines(byId(TARGETS, "ha-supervisor"), opts());
  assert.ok(lines.some((line) => line.includes("manual:")));
  assert.ok(lines.some((line) => line.includes("restore: docs/OPERATIONS.md#")));
});

test("backup: verify --dry-run prints checks and the restore doc, never spawns", async () => {
  const spawn = fakeSpawn();
  const stdout = buffer();
  assert.equal(
    await runVerify(["--dry-run"], { spawn, stdout, ...opts() }),
    0,
  );
  assert.equal(spawn.calls.length, 0);
  const text = stdout.text();
  assert.match(text, /restic check --read-data-subset=5%/);
  assert.match(text, /no automated check/);
  assert.match(text, /restore: docs\/REBUILD\.md#/);
  assert.match(text, /dry-run: nothing executed/);
});

test("backup: verify executes only documented checks after --yes", async () => {
  const spawn = fakeSpawn([{ status: 0 }, { status: 1 }]);
  const stdout = buffer();
  assert.equal(
    await runVerify(["bb-db,offsite-restic", "--yes"], {
      spawn,
      stdout,
      ...opts(),
    }),
    1,
  );
  assert.equal(spawn.calls.length, 2);
  assert.equal(spawn.calls[0].command, "ssh");
  assert.match(spawn.calls[0].args.at(-1), /restic check/);
  assert.match(spawn.calls[1].args.at(-1), /integrity_check/);
  assert.match(stdout.text(), /1 ok, 1 fail/);
});

test("backup: verify without executable checks does nothing", async () => {
  const spawn = fakeSpawn();
  const stdout = buffer();
  assert.equal(
    await runVerify(["ha-supervisor"], { spawn, stdout, ...opts() }),
    0,
  );
  assert.equal(spawn.calls.length, 0);
  assert.match(stdout.text(), /no automated verification/);
});

test("backup: verify plan marks missing checks per target", () => {
  const lines = verifyPlanLines(
    [byId(TARGETS, "scheduler-db"), byId(TARGETS, "openbao-raft")],
    opts(),
  );
  assert.ok(lines.some((line) => line.includes("scheduler-db: bash -c")));
  assert.ok(lines.some((line) => line.includes("openbao-raft: no automated check")));
});

test("backup: cluster actions never use the caller's kubeconfig", async () => {
  for (const [id, script] of [
    ["openbao-raft", /create job --from=cronjob/],
    ["scheduler-db", /scheduler\/backup\.sh$/],
  ]) {
    const spawn = fakeSpawn();
    assert.equal(await runNow([id, "--yes"], { spawn, stdout: buffer(), ...opts() }), 0);
    const [{ command, args, options }] = spawn.calls;
    assert.equal(command, "/repo/platform/workstation/fnox.sh");
    assert.deepEqual(args.slice(0, 5), [
      "-P",
      "kube",
      "exec",
      "--",
      "/repo/platform/workstation/with-kube-tunnel.sh",
    ]);
    assert.match(args.at(-1), script);
    assert.equal(options.cwd, "/repo");
  }
});
