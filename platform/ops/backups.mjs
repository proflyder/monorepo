import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const HERE = path.dirname(fileURLToPath(import.meta.url));
export const ROOT = path.resolve(HERE, "../..");

export const SSH_HOSTS = ["pve", "k3s", "haos"];

export const REQUIRED_FIELDS = [
  "id",
  "title",
  "schedule",
  "where",
  "restore_doc",
];

export const DAILY_LIMIT_HOURS = 30;

export const THREADS_LIMIT_HOURS = 72;

export function newestArchives(stdout) {
  const newest = {};
  for (const { vmid, ctime } of JSON.parse(stdout)) {
    newest[vmid] = Math.max(newest[vmid] ?? 0, Number(ctime));
  }
  return newest;
}

function lastSuccess(stdout, prefix, item, timestamp) {
  const metric = (name) => {
    const match = new RegExp(`^${prefix}_${name} (\\S+)$`, "m").exec(stdout);
    if (!match) {
      throw new Error(`metric ${prefix}_${name} is missing`);
    }
    return Number(match[1]);
  };
  if (metric("last_run_success") !== 1) {
    throw new Error("the last run failed");
  }
  return { [item]: metric(timestamp) };
}

export function offsiteSuccess(stdout) {
  return lastSuccess(stdout, "home_offsite_backup", "offsite", "last_success_timestamp_seconds");
}

export function threadCopies(stdout) {
  return lastSuccess(stdout, "home_t3_backup", "copy", "last_copy_timestamp_seconds");
}

export function fileTimes(stdout) {
  return Object.fromEntries(
    stdout
      .trim()
      .split("\n")
      .map((line) => line.trim().split(/\s+/))
      .map(([file, seconds]) => [path.posix.basename(file), Number(seconds)]),
  );
}

export function cronJobSuccess(stdout) {
  return { snapshot: Date.parse(stdout.trim()) / 1000 };
}

export function freshness(status, stdout, now = Date.now()) {
  let successes;
  try {
    successes = status.successes(stdout);
  } catch (error) {
    return { ok: false, detail: error.message };
  }
  const items = status.expected.map((name) => {
    const seconds = successes[name];
    if (!(seconds > 0)) {
      return { ok: false, text: `${name}: no successful backup` };
    }
    const hours = (now / 1000 - seconds) / 3600;
    const when = new Date(seconds * 1000).toISOString().slice(0, 16);
    const text = `${name}: ${when}Z (${Math.round(hours)}h ago)`;
    return hours <= status.maxAgeHours
      ? { ok: true, text }
      : { ok: false, text: `${text}, limit ${status.maxAgeHours}h` };
  });
  const stale = items.filter((item) => !item.ok);
  return {
    ok: stale.length === 0,
    detail: (stale.length ? stale : items).map((item) => item.text).join("; "),
  };
}

export const TARGETS = [
  {
    id: "pve-vzdump",
    title: "Proxmox nightly vzdump of guests 100/101/102/103",
    schedule: "daily 04:00 (PVE job `nightly`)",
    where: "PVE (ssh alias pve)",
    status: {
      ssh: "pve",
      shell:
        "pvesh get /nodes/$(hostname -s)/storage/backup/content " +
        "--content backup --output-format json",
      successes: newestArchives,
      expected: ["100", "101", "102", "103"],
      maxAgeHours: DAILY_LIMIT_HOURS,
    },
    run: {
      ssh: "pve",
      shell: "vzdump 101 --storage backup --mode snapshot --compress zstd",
    },
    run_note:
      "The documented command for one guest; replace 101 with the VMID you need " +
      "(100 HAOS, 101 K3s, 102 VPN, 103 bb). The nightly job does all of them.",
    verify: null,
    verify_note:
      "Verify by restoring into a new VMID without network (`--unique`, net0 off), " +
      "never over the live VM. Not run automatically.",
    restore_doc: "docs/OPERATIONS.md#backup",
  },
  {
    id: "ha-supervisor",
    title: "Home Assistant full backup (Supervisor)",
    schedule: "daily 03:30, 3 copies (automatic encrypted backup)",
    where: "HAOS VM 100 — HA UI / Supervisor",
    status: null,
    manual_note:
      "Check in HA UI → Settings → System → Backups (there is no documented " +
      "CLI command; only the offsite script reads the backup list).",
    run: null,
    verify: null,
    restore_doc: "docs/OPERATIONS.md#backup",
  },
  {
    id: "offsite-restic",
    title: "Offsite restic → Google Drive (rclone:gdrive:home-offsite-v2)",
    schedule: "daily 04:45 (offsite-backup.timer); prune/check — Sunday",
    where: "K3s node (ssh alias k3s)",
    status: {
      ssh: "k3s",
      shell: "cat /var/lib/node-exporter-textfile/offsite_backup.prom",
      successes: offsiteSuccess,
      expected: ["offsite"],
      maxAgeHours: DAILY_LIMIT_HOURS,
    },
    run: { ssh: "k3s", shell: "systemctl start offsite-backup.service" },
    run_note:
      "Logs: journalctl -u offsite-backup.service -n 100 --no-pager.",
    verify: {
      ssh: "k3s",
      shell:
        "set -a; . /etc/offsite-backup/env; set +a; " +
        "restic check --read-data-subset=5%",
    },
    verify_note:
      "`restic check --read-data-subset=5%` is the documented Sunday " +
      "check; it reads data from Drive and loads the uplink. " +
      "`restic snapshots` is a lighter alternative.",
    restore_doc: "docs/OPERATIONS.md#offsite-backup-google-drive-and-restic",
  },
  {
    id: "t3-threads",
    title: "Copies of T3 threads from the Mac, mirrored to Google Drive",
    schedule: "daily while the Mac node runs; 7 daily and 4 weekly copies",
    where: "K3s node (ssh alias k3s)",
    status: {
      ssh: "k3s",
      shell: "cat /var/lib/node-exporter-textfile/t3_backup.prom",
      successes: threadCopies,
      expected: ["copy"],
      maxAgeHours: THREADS_LIMIT_HOURS,
    },
    run: null,
    manual_note: "Only the Mac can make a copy: run `~/AgentHub/hub backup now` there.",
    verify: null,
    verify_note:
      "The server cannot decrypt a copy. `~/AgentHub/hub backup check-key` on the Mac " +
      "asks for the private key and opens the last one.",
    restore_doc: "docs/OPERATIONS.md#copies-of-t3-threads",
  },
  {
    id: "bb-db",
    title: "BB server SQLite + full `bb server export` (CT 103)",
    schedule: "daily 03:30 (bb-db-backup.timer on CT 103)",
    where: "BB server CT 103 (ssh alias pve → pct exec 103)",
    status: {
      ssh: "pve",
      shell:
        "pct exec 103 -- stat -c '%n %Y' " +
        "/var/backups/bb/bb.db /var/backups/bb/bb-server-export.tgz",
      successes: fileTimes,
      expected: ["bb.db", "bb-server-export.tgz"],
      maxAgeHours: DAILY_LIMIT_HOURS,
    },
    run: {
      ssh: "pve",
      shell: "pct exec 103 -- systemctl start bb-db-backup.service",
    },
    verify: {
      ssh: "pve",
      shell: 'pct exec 103 -- sqlite3 /var/backups/bb/bb.db "PRAGMA integrity_check;"',
    },
    restore_doc: "docs/REBUILD.md#4a-bb-server-ct-103",
  },
  {
    id: "scheduler-db",
    title: "Scheduler SQLite + executor ledgers (quiesced backup.sh)",
    schedule: "manual/on demand; offsite-restic copies it daily",
    where: "workstation, kubectl + admin kubeconfig",
    status: null,
    manual_note:
      "There is no documented freshness command: `backup.sh` is manual, " +
      "the daily copy goes to offsite-restic. List the directory with " +
      "`ls -lt local-data/local/backups/scheduler` (outside Git).",
    run: { kube: true, shell: "projects/home/kubernetes/scheduler/backup.sh" },
    run_note:
      "Same as `mise run admin:scheduler-backup`. The script stops the writers and restores the replicas itself.",
    verify: {
      shell:
        'B=$(ls -dt local-data/local/backups/scheduler/* | head -1); ' +
        '(cd "$B" && shasum -a 256 -c SHA256SUMS) && ' +
        'sqlite3 -readonly "$B/scheduler-data/scheduler.db" ' +
        "'pragma integrity_check'",
    },
    verify_note:
      "Checks the checksums and SQLite integrity of the latest " +
      "backup.sh directory (procedure in docs/REBUILD.md).",
    restore_doc: "docs/REBUILD.md#scheduler-from-sqlite",
  },
  {
    id: "openbao-raft",
    title: "OpenBao raft snapshot (CronJob, last 7 files)",
    schedule: "daily 03:17 UTC (openbao-raft-snapshot CronJob)",
    where: "K3s namespace openbao, PVC openbao-backups",
    status: {
      kube: true,
      shell:
        "kubectl -n openbao get cronjob openbao-raft-snapshot " +
        "-o jsonpath='{.status.lastSuccessfulTime}'",
      successes: cronJobSuccess,
      expected: ["snapshot"],
      maxAgeHours: DAILY_LIMIT_HOURS,
    },
    run_note:
      "Delete the `snapshot-manual` job " +
      "first if it exists: the docs example uses a fixed name.",
    run: {
      kube: true,
      shell:
        "kubectl -n openbao create job --from=cronjob/openbao-raft-snapshot " +
        "snapshot-manual",
    },
    verify: null,
    verify_note:
      "Restore drill: `projects/home/kubernetes/openbao/restore_drill.py` " +
      "(docs/REBUILD.md §6); it loads the lab, run it by hand.",
    restore_doc: "docs/KUBERNETES-OPERATIONS.md#backup-and-restore",
  },
];

export function slugifyHeading(heading) {
  return heading
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-");
}

export function byId(list, id) {
  return list.find((target) => target.id === id) ?? null;
}

export function resolveTargets(list, rawArgs = [], options = {}) {
  const defaultAll = options.defaultAll ?? false;
  const requested = rawArgs
    .flatMap((argument) => argument.split(","))
    .map((item) => item.trim())
    .filter(Boolean);

  if (!requested.length) {
    if (defaultAll) {
      return list;
    }
    throw new Error(
      "backup: name a target (see `mise run backup:list`)",
    );
  }
  if (requested.includes("all")) {
    if (requested.length > 1) {
      throw new Error("backup: `all` cannot be combined with other targets");
    }
    return list;
  }

  const unknown = [...new Set(requested.filter((id) => !byId(list, id)))].sort();
  if (unknown.length) {
    throw new Error(
      `backup: unknown target: ${unknown.join(", ")}.\n` +
        `Targets: ${list.map((target) => target.id).join(", ")}`,
    );
  }
  return list.filter((target) => requested.includes(target.id));
}

function isAction(value) {
  return (
    value !== null &&
    typeof value === "object" &&
    typeof value.shell === "string" &&
    value.shell.trim() !== "" &&
    (value.ssh === undefined || SSH_HOSTS.includes(value.ssh)) &&
    !(value.ssh && value.kube)
  );
}

function hasFreshnessLimit(status) {
  return (
    typeof status.successes === "function" &&
    Array.isArray(status.expected) &&
    status.expected.length > 0 &&
    status.maxAgeHours > 0
  );
}

export function validateTargets(list = TARGETS, options = {}) {
  const root = options.root ?? ROOT;
  const fileSystem = options.fs ?? fs;
  const readFile = (target) => fileSystem.readFileSync(target, "utf8");
  const fileExists = (target) => fileSystem.existsSync(target);

  const problems = [];
  const ids = list.map((target) => target.id);
  const duplicates = [...new Set(ids.filter((id) => ids.filter((value) => value === id).length > 1))];
  if (duplicates.length) {
    problems.push(`duplicate target ids: ${duplicates.join(",")}`);
  }

  for (const target of list) {
    const name = target.id || "<missing id>";
    for (const field of REQUIRED_FIELDS) {
      if (typeof target[field] !== "string" || !target[field].trim()) {
        problems.push(`${name}: missing '${field}'`);
      }
    }
    for (const field of ["status", "run", "verify"]) {
      if (!(field in target)) {
        problems.push(`${name}: missing '${field}' (use null when not applicable)`);
      }
    }
    for (const field of ["status", "run", "verify"]) {
      const action = target[field];
      if (action !== null && action !== undefined && !isAction(action)) {
        problems.push(
          `${name}: '${field}' must be null or { ssh?: pve|k3s|haos, kube?: true, shell: string }`,
        );
      } else if (action && !action.ssh && !action.kube && /\b(kubectl|helm)\b/.test(action.shell)) {
        problems.push(`${name}: '${field}' runs kubectl or helm without kube: true`);
      }
    }
    if (target.status && !hasFreshnessLimit(target.status)) {
      problems.push(`${name}: status needs successes, expected and maxAgeHours`);
    }
    if (target.run === null && !String(target.manual_note ?? "").trim()) {
      problems.push(`${name}: run is null but manual_note is empty`);
    }
    if (
      target.status === null &&
      target.run !== null &&
      !String(target.manual_note ?? "").trim()
    ) {
      problems.push(`${name}: status is null but manual_note is empty`);
    }

    if (typeof target.restore_doc === "string") {
      const match = /^(docs\/[^#]+\.md)#(.+)$/.exec(target.restore_doc);
      if (!match) {
        problems.push(
          `${name}: restore_doc must look like docs/<file>.md#<anchor>`,
        );
      } else {
        const [, file, anchor] = match;
        const absolute = path.resolve(root, file);
        if (!fileExists(absolute)) {
          problems.push(`${name}: restore_doc file is missing: ${file}`);
        } else {
          const headings = String(readFile(absolute))
            .split(/\r?\n/)
            .filter((line) => /^#{1,6}\s/.test(line))
            .map((line) => slugifyHeading(line.replace(/^#{1,6}\s+/, "")));
          if (!headings.includes(anchor)) {
            problems.push(
              `${name}: restore_doc anchor '${anchor}' is not a heading in ${file}`,
            );
          }
        }
      }
    }
  }
  return problems;
}

export default TARGETS;
