import assert from "node:assert/strict";
import test from "node:test";
import {
  chooseMachine,
  describePolicy,
  dispatchDecision,
  effectiveProviderEnv,
  expandHome,
  folderPickerAvailable,
  folderPickerError,
  parseHostHomes,
  parseIdList,
  planHostEnvSet,
  planHostEnvUnset,
  planAllowlistUpdate,
  planProfileRemoval,
  profileEnv,
  profilePolicy,
  resolveProviderEnv,
  validateIds,
} from "../lib/policy.ts";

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

test("parseIdList: all, dedupe, empty and mixed forms", () => {
  assert.deepEqual(parseIdList("all", "machine"), { ok: true, value: null });
  assert.deepEqual(parseIdList("host_a, host_b,host_a,", "machine"), {
    ok: true,
    value: ["host_a", "host_b"],
  });
  for (const input of ["", " , ", "all,host_a", "host a"]) {
    assert.equal(parseIdList(input, "machine").ok, false, input);
  }
});

test("validateIds names the unknown and the known ids", () => {
  assert.equal(validateIds(["host_a"], ["host_a", "host_b"], "machine"), null);
  assert.match(validateIds(["host_c"], ["host_a"], "machine"), /Unknown machine: host_c/);
  assert.match(validateIds(["host_c", "host_d"], [], "machine"), /bb knows no machines/);
  assert.match(validateIds(["codx"], ["codex"], "provider"), /known providers: codex/);
});

test("planAllowlistUpdate checks the profile and the ids", async () => {
  const plan = (change) =>
    planAllowlistUpdate({
      profile: "work",
      list: "host_a,host_b",
      noun: "machine",
      profileNames: ["work"],
      current: { work: null, personal: ["host_b"] },
      listKnown: async () => ["host_a", "host_b"],
      ...change,
    });
  assert.deepEqual(await plan({ profile: "missing" }), {
    ok: false,
    error: 'No profile "missing"',
  });
  assert.deepEqual(await plan({}), {
    ok: true,
    lists: { work: ["host_a", "host_b"], personal: ["host_b"] },
    value: ["host_a", "host_b"],
    warning: null,
  });
  assert.match((await plan({ list: "host_c" })).error, /Unknown machine: host_c/);
  assert.equal((await plan({ list: "all" })).lists.work, null);
  const unverified = await plan({
    listKnown: async () => {
      throw new Error("hosts unavailable");
    },
  });
  assert.equal(unverified.ok, true);
  assert.match(unverified.warning, /not verified/);
});

test("chooseMachine takes the only machine and never guesses between several", () => {
  const mac = { id: "host_a", name: "Mac" };
  const server = { id: "host_b", name: "Server" };
  assert.deepEqual(chooseMachine("work", [mac], undefined), { ok: true, hostId: "host_a" });
  assert.match(chooseMachine("work", [mac, server], undefined).error, /Mac, Server/);
  assert.deepEqual(chooseMachine("work", [mac, server], "host_b"), { ok: true, hostId: "host_b" });
  assert.match(chooseMachine("work", [mac], "host_b").error, /not available/);
  assert.match(chooseMachine("work", [], undefined).error, /No machine/);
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
