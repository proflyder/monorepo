import assert from "node:assert/strict";
import test from "node:test";
import {
  describePolicy,
  dispatchDecision,
  effectiveProviderEnv,
  expandHome,
  folderPickerAvailable,
  folderPickerError,
  parseHostHomes,
  parseMachineList,
  planHostEnvSet,
  planHostEnvUnset,
  planMachinesUpdate,
  planProfileRemoval,
  profileEnv,
  profilePolicy,
  resolveProviderEnv,
  validateMachineIds,
} from "../lib/policy.js";

const HOME = "/home/bb";

test("profileEnv stores paths relative to the provider machine home", () => {
  assert.deepEqual(profileEnv("personal"), {
    "claude-code": { CLAUDE_CONFIG_DIR: "~/.bb-profiles/personal/claude" },
    codex: { CODEX_HOME: "~/.bb-profiles/personal/codex" },
    "*": { GH_CONFIG_DIR: "~/.bb-profiles/personal/gh" },
  });
  assert.equal(
    profileEnv("work", HOME)["claude-code"].CLAUDE_CONFIG_DIR,
    "/home/bb/.bb-profiles/work/claude",
  );
});

test("expandHome expands only a leading tilde", () => {
  assert.equal(expandHome("~/x", HOME), "/home/bb/x");
  assert.equal(expandHome("~", HOME), "/home/bb");
  assert.equal(expandHome("/Users/example/.bb-profiles/x", HOME), "/Users/example/.bb-profiles/x");
  assert.equal(expandHome("~x/y", HOME), "~x/y");
  assert.equal(expandHome("~/x", undefined), "~/x");
});

test("resolveProviderEnv merges '*' with the provider and drops invalid names", () => {
  const profile = {
    "*": { GH_CONFIG_DIR: "~/gh", lower: "invalid" },
    codex: { CODEX_HOME: "~/codex", NUMERIC: 1 },
  };
  assert.deepEqual(resolveProviderEnv(profile, "codex", HOME), {
    GH_CONFIG_DIR: "/home/bb/gh",
    CODEX_HOME: "/home/bb/codex",
  });
  assert.deepEqual(resolveProviderEnv(undefined, "claude-code", HOME), {});
});

test("parseHostHomes accepts an absolute per-host map and ignores junk", () => {
  assert.deepEqual(
    parseHostHomes('{"host_a":"/Users/example/","host_b":"relative","bad id":"/x"}'),
    { host_a: "/Users/example" },
  );
  assert.deepEqual(parseHostHomes("not json"), {});
  assert.deepEqual(parseHostHomes("[]"), {});
  assert.deepEqual(parseHostHomes(undefined), {});
});

test("parseHostHomes normalizes Windows drive homes and rejects drive-relative ones", () => {
  const homes = parseHostHomes(
    JSON.stringify({
      slash: "C:/Users/user/",
      backslash: "C:\\Users\\user\\",
      root: "D:\\",
      relative: "C:Users/user",
      relativeBackslash: "C:Users\\user",
      bare: "C:",
      rooted: "\\Users\\user",
    }),
  );
  assert.deepEqual(homes, { slash: "C:/Users/user", backslash: "C:/Users/user", root: "D:/" });
  for (const host of ["slash", "backslash"]) {
    assert.equal(expandHome("~/.codex", homes[host]), "C:/Users/user/.codex");
    assert.equal(expandHome("~", homes[host]), "C:/Users/user");
  }
  assert.equal(expandHome("~/.codex", homes.root), "D:/.codex");
  assert.equal(expandHome("~", homes.root), "D:/");
});

test("profilePolicy returns null for an unrestricted profile", () => {
  assert.deepEqual(profilePolicy({ work: ["claude-code"] }, {}, "work"), {
    providers: ["claude-code"],
    machines: null,
  });
  assert.deepEqual(profilePolicy({ work: null }, { work: ["host_a"] }, "work"), {
    providers: null,
    machines: ["host_a"],
  });
  assert.deepEqual(profilePolicy({}, {}, "personal"), {
    providers: null,
    machines: null,
  });
});

test("parseMachineList: all, dedupe, empty and mixed forms", () => {
  assert.deepEqual(parseMachineList("all"), { ok: true, value: null });
  assert.deepEqual(parseMachineList("host_a, host_b,host_a"), {
    ok: true,
    value: ["host_a", "host_b"],
  });
  assert.equal(parseMachineList("").ok, false);
  assert.equal(parseMachineList(" , ").ok, false);
  assert.equal(parseMachineList("all,host_a").ok, false);
  assert.equal(parseMachineList("host a").ok, false);
});

test("validateMachineIds checks against the SDK host list", () => {
  assert.equal(validateMachineIds(["host_a"], ["host_a", "host_b"]), null);
  assert.match(validateMachineIds(["host_c"], ["host_a"]), /Unknown machine: host_c/);
  assert.match(validateMachineIds(["host_c", "host_d"], []), /bb knows no machines/);
  assert.equal(validateMachineIds(["host_c"], null), null);
});

test("planMachinesUpdate validates usage, profile and host ids", async () => {
  const machines = { work: null };
  const listHostIds = async () => ["host_a", "host_b"];

  assert.deepEqual(
    await planMachinesUpdate({ args: ["work"], profileNames: ["work"], machines, listHostIds }),
    { ok: false, error: "Usage: bb profiles machines <profile> <hostId,...|all>" },
  );
  assert.deepEqual(
    await planMachinesUpdate({
      args: ["missing", "host_a"],
      profileNames: ["work"],
      machines,
      listHostIds,
    }),
    { ok: false, error: 'No profile "missing"' },
  );
  const planned = await planMachinesUpdate({
    args: ["work", "host_a,host_b"],
    profileNames: ["work"],
    machines,
    listHostIds,
  });
  assert.equal(planned.ok, true);
  assert.deepEqual(planned.machines, { work: ["host_a", "host_b"] });
  assert.deepEqual(planned.value, ["host_a", "host_b"]);
  assert.equal(planned.warning, null);

  const unknown = await planMachinesUpdate({
    args: ["work", "host_c"],
    profileNames: ["work"],
    machines,
    listHostIds,
  });
  assert.equal(unknown.ok, false);
  assert.match(unknown.error, /Unknown machine: host_c/);

  const cleared = await planMachinesUpdate({
    args: ["work", "all"],
    profileNames: ["work"],
    machines: { work: ["host_a"] },
    listHostIds,
  });
  assert.equal(cleared.ok, true);
  assert.deepEqual(cleared.machines, { work: null });

  const unverified = await planMachinesUpdate({
    args: ["work", "host_z"],
    profileNames: ["work"],
    machines,
    listHostIds: async () => {
      throw new Error("hosts unavailable");
    },
  });
  assert.equal(unverified.ok, true);
  assert.match(unverified.warning, /not verified/);
});

test("dispatchDecision rejects a provider outside the profile allowlist", () => {
  assert.deepEqual(
    dispatchDecision({
      profile: "work",
      providerId: "codex",
      hostId: "host_a",
      allowedProviders: ["claude-code"],
      allowedMachines: null,
    }),
    {
      action: "reject",
      message:
        'Provider "codex" is not allowed in profile "work" (allowed: claude-code). ' +
        "Pick another provider, or move the project to another profile.",
    },
  );
  assert.deepEqual(
    dispatchDecision({
      profile: "work",
      providerId: "claude-code",
      hostId: "host_a",
      allowedProviders: ["claude-code"],
      allowedMachines: null,
    }),
    { action: "proceed" },
  );
});

test("dispatchDecision rejects a machine outside the profile list", () => {
  assert.deepEqual(
    dispatchDecision({
      profile: "work",
      providerId: "codex",
      hostId: "host_b",
      allowedProviders: null,
      allowedMachines: ["host_a"],
    }),
    {
      action: "reject",
      message:
        'Machine "host_b" is not allowed in profile "work" (allowed: host_a). ' +
        "Start the thread on an allowed machine, or update the profile with `bb profiles machines`.",
    },
  );
  assert.deepEqual(
    dispatchDecision({
      profile: "work",
      providerId: "codex",
      hostId: null,
      allowedProviders: null,
      allowedMachines: ["host_a"],
    }),
    {
      action: "reject",
      message:
        'Profile "work" only runs on selected machines (host_a), but this thread has no target machine yet. ' +
        "Start it on an allowed machine, or update the profile with `bb profiles machines`.",
    },
  );
});

test("null lists allow every provider and machine", () => {
  assert.deepEqual(
    dispatchDecision({
      profile: "personal",
      providerId: "opencode",
      hostId: null,
      allowedProviders: null,
      allowedMachines: null,
    }),
    { action: "proceed" },
  );
});

test("folder picker availability follows the server platform", () => {
  assert.equal(folderPickerAvailable("darwin"), true);
  assert.equal(folderPickerAvailable("linux"), false);
  assert.match(folderPickerError(), /Enter the absolute path .* manually/);
});

test("describePolicy renders all and restricted values", () => {
  assert.equal(
    describePolicy({ providers: null, machines: null }),
    "providers: all providers\nmachines: all machines",
  );
  assert.equal(
    describePolicy({ providers: ["claude-code"], machines: ["host_a"] }),
    "providers: claude-code\nmachines: host_a",
  );
});

test("host env overrides global env, provider layers beat '*' within a level", () => {
  const profile = {
    "*": { A: "global-any", B: "global-any", GH_CONFIG_DIR: "~/gh" },
    codex: { B: "global-codex", C: "global-codex", D: "global-codex" },
  };
  const host = { "*": { C: "host-any", D: "host-any" }, codex: { D: "~/d" }, pi: { E: "x" } };
  assert.deepEqual(effectiveProviderEnv(profile, "codex", HOME, host), [
    { name: "A", value: "global-any", source: "*" },
    { name: "B", value: "global-codex", source: "codex" },
    { name: "GH_CONFIG_DIR", value: "/home/bb/gh", source: "*" },
    { name: "C", value: "host-any", source: "host *" },
    { name: "D", value: "/home/bb/d", source: "host codex" },
  ]);
  assert.deepEqual(
    resolveProviderEnv(profile, "codex", HOME, undefined),
    resolveProviderEnv(profile, "codex", HOME),
  );
});

const profiles = { work: {}, personal: profileEnv("personal") };
const override = {
  profile: "personal",
  hostId: "host_a",
  providerId: "codex",
  name: "CODEX_HOME",
};

test("host env set and unset round-trip without touching other entries", () => {
  const before = { personal: { host_b: { "*": { A: "1" } } } };
  const set = planHostEnvSet({ hostEnv: before, profiles, ...override, value: "D:/codex" });
  assert.equal(set.ok, true);
  assert.deepEqual(set.hostEnv, {
    personal: { host_b: { "*": { A: "1" } }, host_a: { codex: { CODEX_HOME: "D:/codex" } } },
  });
  assert.deepEqual(before, { personal: { host_b: { "*": { A: "1" } } } });
  assert.deepEqual(planHostEnvUnset({ hostEnv: set.hostEnv, ...override }), {
    ok: true,
    hostEnv: before,
  });
  const only = planHostEnvSet({ hostEnv: {}, profiles, ...override, value: "x" });
  assert.deepEqual(planHostEnvUnset({ hostEnv: only.hostEnv, ...override }).hostEnv, {});
  assert.match(planHostEnvUnset({ hostEnv: {}, ...override }).error, /is not set/);
});

test("host env set rejects unknown profiles, bad hosts and bad names", () => {
  const plan = (change) =>
    planHostEnvSet({ hostEnv: {}, profiles, ...override, value: "x", ...change });
  assert.match(plan({ profile: "missing" }).error, /No profile/);
  assert.match(plan({ profile: "constructor" }).error, /No profile/);
  assert.match(plan({ hostId: "all" }).error, /Invalid host id/);
  assert.match(plan({ hostId: "a b" }).error, /Invalid host id/);
  assert.match(plan({ name: "lower" }).error, /Invalid env var name/);
});

test("profile removal drops its state and falls back from the active profile", () => {
  const state = {
    name: "personal",
    profiles,
    defaultProfile: "work",
    assignments: { p1: "work" },
    active: "personal",
    hostEnv: { personal: { host_a: {} }, work: { host_a: {} } },
    lastThreads: { personal: "t1", work: "t2" },
  };
  assert.deepEqual(planProfileRemoval(state), {
    ok: true,
    profiles: { work: {} },
    hostEnv: { work: { host_a: {} } },
    lastThreads: { work: "t2" },
    active: "work",
  });
  assert.equal(planProfileRemoval({ ...state, active: "work" }).active, "work");
  assert.match(planProfileRemoval({ ...state, name: "missing" }).error, /No profile/);
  assert.match(planProfileRemoval({ ...state, name: "work" }).error, /is the default/);
  assert.match(
    planProfileRemoval({ ...state, defaultProfile: "gone" }).error,
    /does not exist/,
  );
  assert.match(
    planProfileRemoval({ ...state, assignments: { p1: "personal" } }).error,
    /assigned to: p1/,
  );
});
