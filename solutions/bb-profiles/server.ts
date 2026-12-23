import { execFile } from "node:child_process";
import { mkdir } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import {
  defineRpcContract,
  experimental_PluginRpcRefusal,
  type BbPluginApi,
} from "@get-bb/plugin-sdk";
import { z } from "zod";
import {
  allowedMachines,
  chooseMachine,
  describePolicy,
  dispatchDecision,
  effectiveProviderEnv,
  ENV_NAME,
  folderPickerAvailable,
  folderPickerError,
  KNOWN_PROVIDERS,
  MAX_CONTRIBUTED_ENV,
  missingProfileDecision,
  parseHostHomes,
  planAllowlistUpdate,
  planHostEnvSet,
  planHostEnvUnset,
  planProfileRemoval,
  PROFILE_NAME,
  PROFILES_DIRNAME,
  profileEnv,
  profilePolicy as resolvePolicy,
  validateIds,
  type Allowlists,
  type HostEnv,
  type Machine,
  type Profiles,
} from "./lib/policy.ts";

const CHANGED = "profiles-changed";

const projectRow = z.object({
  id: z.string(),
  name: z.string(),
  profile: z.string(),
});
export type ProjectRow = z.infer<typeof projectRow>;

export const rpcContract = defineRpcContract({
  state: {
    input: z.null(),
    output: z.object({
      profiles: z.array(z.string()),
      defaultProfile: z.string(),
      active: z.string(),
      folderPicker: z.boolean(),
    }),
  },
  setActive: {
    input: z.object({ name: z.string() }),
    output: z.object({ active: z.string() }),
  },
  rememberThread: {
    input: z.object({ projectId: z.string(), threadId: z.string() }),
    output: z.object({ ok: z.boolean() }),
  },
  lastThread: {
    input: z.object({ profile: z.string() }),
    output: z.object({ threadId: z.string().nullable() }),
  },
  projectProfile: {
    input: z.object({ projectId: z.string() }),
    output: z.object({ profile: z.string() }),
  },
  setProjectProfile: {
    input: z.object({ projectId: z.string(), profile: z.string() }),
    output: z.object({ profile: z.string() }),
  },
  listProjects: {
    input: z.null(),
    output: z.object({ projects: z.array(projectRow) }),
  },
  createProfile: {
    input: z.object({ name: z.string() }),
    output: z.object({ profiles: z.array(z.string()) }),
  },
  addProject: {
    input: z.object({
      name: z.string(),
      path: z.string(),
      profile: z.string(),
      hostId: z.string().optional(),
    }),
    output: z.object({ projectId: z.string() }),
  },
  listMachines: {
    input: z.object({ profile: z.string() }),
    output: z.object({
      machines: z.array(z.object({ id: z.string(), name: z.string() })),
    }),
  },
  pickFolder: {
    input: z.null(),
    output: z.object({ path: z.string().nullable() }),
  },
  allowedProviders: {
    input: z.object({ profile: z.string() }),
    output: z.array(z.string()).nullable(),
  },
  allowedMachines: {
    input: z.object({ profile: z.string() }),
    output: z.array(z.string()).nullable(),
  },
  profilePolicy: {
    input: z.object({ profile: z.string() }),
    output: z.object({
      providers: z.array(z.string()).nullable(),
      machines: z.array(z.string()).nullable(),
    }),
  },
});

const PICK_TIMEOUT_MS = 5 * 60_000;
function pickFolder(): Promise<string | null> {
  if (!folderPickerAvailable(process.platform)) {
    return Promise.reject(new Error(folderPickerError()));
  }
  const script =
    'POSIX path of (choose folder with prompt "Choose the project folder")';
  return new Promise((resolve, reject) => {
    execFile(
      "osascript",
      ["-e", script],
      { timeout: PICK_TIMEOUT_MS },
      (error, stdout, stderr) => {
        if (error === null) {
          const path = stdout.trim().replace(/\/$/, "");
          resolve(path === "" ? null : path);
        } else if (stderr.includes("-128")) {
          resolve(null);
        } else {
          reject(new Error(stderr.trim() || error.message));
        }
      },
    );
  });
}

function defaultProfiles(): Profiles {
  const { codex: _codex, ...personal } = profileEnv("personal");
  return { work: {}, personal };
}

export default async function plugin(bb: BbPluginApi) {
  const settings = bb.settings.define({
    defaultProfile: {
      type: "string",
      label: "Default profile",
      default: "work",
      experimental_schema: {
        "~standard": {
          version: 1,
          vendor: "profiles",
          validate: (value) =>
            typeof value === "string" && PROFILE_NAME.test(value)
              ? { value }
              : { issues: [{ message: "Expected a profile name: a-z, 0-9, '-' and '_'" }] },
        },
      },
    },
    hostHomes: {
      type: "string",
      label: "Provider machine homes (JSON: {\"<hostId>\":\"/home/user\"})",
      description:
        "Home directory of each machine that runs providers. New profiles store " +
        "~/.bb-profiles paths; this map expands them for remote hosts. Empty uses " +
        "the bb server's own home.",
      default: "",
    },
  });

  async function readProfiles(): Promise<Profiles> {
    return (await bb.storage.kv.get<Profiles>("profiles")) ?? defaultProfiles();
  }
  async function readAllowed(): Promise<Allowlists> {
    return (
      (await bb.storage.kv.get<Allowlists>("allowed")) ?? {
        work: ["claude-code"],
      }
    );
  }
  async function readMachines(): Promise<Allowlists> {
    return (await bb.storage.kv.get<Allowlists>("machines")) ?? {};
  }
  async function readHostEnv(): Promise<HostEnv> {
    return (await bb.storage.kv.get<HostEnv>("hostEnv")) ?? {};
  }
  async function checkHost(hostId: string): Promise<string> {
    let known: string[];
    try {
      known = (await bb.sdk.hosts.list()).map((host) => host.id);
    } catch {
      return "\ncould not list machines; the host id was not verified";
    }
    const error = validateIds([hostId], known, "machine");
    if (error !== null) refuse("not_found", error);
    return "";
  }
  async function readAssignments(): Promise<Record<string, string>> {
    return (await bb.storage.kv.get<Record<string, string>>("assignments")) ?? {};
  }
  async function profileHome(hostId: string): Promise<string> {
    const { hostHomes } = await settings.get();
    return parseHostHomes(hostHomes)[hostId] ?? homedir();
  }
  async function policyFor(profile: string) {
    if (!(profile in (await readProfiles()))) {
      refuse("not_found", `No profile named "${profile}"`);
    }
    return resolvePolicy(await readAllowed(), await readMachines(), profile);
  }
  async function defaultProfile(): Promise<string> {
    const { defaultProfile: name } = await settings.get();
    return name;
  }
  async function profileFor(projectId: string | null): Promise<string> {
    const profiles = await readProfiles();
    const fallback = await defaultProfile();
    if (projectId === null) return fallback;
    const assigned = (await readAssignments())[projectId];
    return assigned !== undefined && assigned in profiles ? assigned : fallback;
  }
  function refuse(code: "not_found" | "invalid", message: string): never {
    throw new experimental_PluginRpcRefusal({ code, message });
  }

  async function activeProfile(): Promise<string> {
    const stored = await bb.storage.kv.get<string>("active");
    const profiles = await readProfiles();
    return stored !== undefined && stored in profiles
      ? stored
      : await defaultProfile();
  }

  async function applyHiddenProjects(): Promise<void> {
    const active = await activeProfile();
    const projects = await bb.sdk.projects.list({ includePersonal: true });
    const hidden: string[] = [];
    for (const project of projects) {
      if ((await profileFor(project.id)) !== active) hidden.push(`project:${project.id}`);
    }
    const managed = new Set(
      (await bb.storage.kv.get<string[]>("hiddenManaged")) ?? [],
    );
    const { preferences } = await bb.sdk.plugins.callRpc({
      pluginId: "thread-list",
      method: "listPreferences",
      outputSchema: z.object({ preferences: z.record(z.string(), z.unknown()) }),
    });
    const current = Array.isArray(preferences.hiddenGroups)
      ? preferences.hiddenGroups.filter((key): key is string => typeof key === "string")
      : [];
    const kept = current.filter((key) => !managed.has(key));
    await bb.sdk.plugins.callRpc({
      pluginId: "thread-list",
      method: "setPreference",
      input: { key: "hiddenGroups", value: [...kept, ...hidden] },
      outputSchema: z.unknown(),
    });
    await bb.storage.kv.set("hiddenManaged", hidden);
  }
  async function safeApplyHidden(): Promise<void> {
    try {
      await applyHiddenProjects();
    } catch (cause) {
      console.warn("profiles: could not hide other profiles' projects", cause);
    }
  }

  async function assign(projectId: string, profile: string): Promise<string> {
    if (!(profile in (await readProfiles()))) {
      refuse("not_found", `No profile named "${profile}"`);
    }
    const assignments = await readAssignments();
    assignments[projectId] = profile;
    await bb.storage.kv.set("assignments", assignments);
    await safeApplyHidden();
    bb.realtime.publish(CHANGED, { projectId, profile });
    return profile;
  }
  async function createProfile(name: string): Promise<string[]> {
    if (!PROFILE_NAME.test(name)) {
      refuse("invalid", "Profile names use a-z, 0-9, '-' and '_' (max 32)");
    }
    const profiles = await readProfiles();
    if (name in profiles) refuse("invalid", `Profile "${name}" already exists`);
    profiles[name] = profileEnv(name);
    await bb.storage.kv.set("profiles", profiles);
    bb.realtime.publish(CHANGED, { profile: name });
    return Object.keys(profiles);
  }
  async function removeProfile(name: string): Promise<string> {
    const active = await activeProfile();
    const plan = planProfileRemoval({
      name,
      profiles: await readProfiles(),
      defaultProfile: await defaultProfile(),
      assignments: await readAssignments(),
      active,
      hostEnv: await readHostEnv(),
      lastThreads:
        (await bb.storage.kv.get<Record<string, string>>("lastThreads")) ?? {},
    });
    if (!plan.ok) refuse("invalid", plan.error);
    if (plan.active !== active) await bb.storage.kv.set("active", plan.active);
    await bb.storage.kv.set("profiles", plan.profiles);
    await bb.storage.kv.set("hostEnv", plan.hostEnv);
    await bb.storage.kv.set("lastThreads", plan.lastThreads);
    await safeApplyHidden();
    bb.realtime.publish(CHANGED, { profile: name, active: plan.active });
    return plan.active;
  }
  async function machinesFor(profile: string): Promise<Machine[]> {
    const { machines } = await policyFor(profile);
    const hosts = await bb.sdk.hosts.list();
    return allowedMachines(
      hosts.map(({ id, name }) => ({ id, name })),
      machines,
    );
  }
  async function addProject(
    name: string,
    path: string,
    profile: string,
    requestedHost: string | undefined,
  ): Promise<string> {
    if (name.trim() === "" || path.trim() === "") {
      refuse("invalid", "Name and folder are required");
    }
    const choice = chooseMachine(profile, await machinesFor(profile), requestedHost);
    if (!choice.ok) refuse("invalid", choice.error);
    const project = await bb.sdk.projects.create({
      name: name.trim(),
      source: { type: "local_path", hostId: choice.hostId, path: path.trim() },
    });
    await assign(project.id, profile);
    return project.id;
  }
  async function projectRows(): Promise<ProjectRow[]> {
    const projects = await bb.sdk.projects.list({ includePersonal: true });
    const rows: ProjectRow[] = [];
    for (const project of projects) {
      rows.push({
        id: project.id,
        name: project.name,
        profile: await profileFor(project.id),
      });
    }
    return rows;
  }

  const profilesRoot = join(homedir(), PROFILES_DIRNAME);
  const providerIds = new Set([
    ...KNOWN_PROVIDERS,
    ...Object.values(await readProfiles()).flatMap((env) => Object.keys(env)),
    ...Object.values(await readHostEnv())
      .flatMap((hosts) => Object.values(hosts))
      .flatMap((env) => Object.keys(env)),
  ]);
  providerIds.delete("*");
  for (const providerId of providerIds) {
    bb.providers.experimental_contributeEnv(providerId, async (context) => {
      const name = await profileFor(context.projectId);
      const profile = (await readProfiles())[name] ?? {};
      const home = await profileHome(context.hostId);
      const hostProfile = (await readHostEnv())[name]?.[context.hostId];
      const entries = effectiveProviderEnv(
        profile,
        providerId,
        home,
        hostProfile,
      ).slice(0, MAX_CONTRIBUTED_ENV);
      for (const { value } of entries) {
        if (value.startsWith(profilesRoot)) {
          await mkdir(value, { recursive: true });
        }
      }
      return entries.map(({ name: key, value }) => ({
        name: key,
        value,
        reason: `Profile "${name}" isolates ${providerId}`,
      }));
    });
  }

  bb.experimental_hooks.on("message.dispatch", async (ctx) => {
    const name = await profileFor(ctx.project.id);
    if (!Object.hasOwn(await readProfiles(), name)) return missingProfileDecision(name);
    const policy = resolvePolicy(await readAllowed(), await readMachines(), name);
    return dispatchDecision({
      profile: name,
      providerId: ctx.thread.providerId,
      hostId: ctx.host?.id ?? null,
      allowedProviders: policy.providers,
      allowedMachines: policy.machines,
    });
  });

  bb.rpc.register(rpcContract, {
    state: async () => ({
      profiles: Object.keys(await readProfiles()),
      defaultProfile: await defaultProfile(),
      active: await activeProfile(),
      folderPicker: folderPickerAvailable(process.platform),
    }),
    setActive: async ({ name }) => {
      if (!(name in (await readProfiles()))) {
        refuse("not_found", `No profile named "${name}"`);
      }
      await bb.storage.kv.set("active", name);
      try {
        await applyHiddenProjects();
      } finally {
        bb.realtime.publish(CHANGED, { active: name });
      }
      return { active: name };
    },
    rememberThread: async ({ projectId, threadId }) => {
      const last =
        (await bb.storage.kv.get<Record<string, string>>("lastThreads")) ?? {};
      const profile = await profileFor(projectId);
      if (last[profile] !== threadId) {
        last[profile] = threadId;
        await bb.storage.kv.set("lastThreads", last);
      }
      return { ok: true };
    },
    lastThread: async ({ profile }) => ({
      threadId:
        ((await bb.storage.kv.get<Record<string, string>>("lastThreads")) ?? {})[
          profile
        ] ?? null,
    }),
    projectProfile: async ({ projectId }) => ({
      profile: await profileFor(projectId),
    }),
    setProjectProfile: async ({ projectId, profile }) => ({
      profile: await assign(projectId, profile),
    }),
    listProjects: async () => ({ projects: await projectRows() }),
    createProfile: async ({ name }) => ({ profiles: await createProfile(name) }),
    addProject: async ({ name, path, profile, hostId }) => ({
      projectId: await addProject(name, path, profile, hostId),
    }),
    listMachines: async ({ profile }) => ({ machines: await machinesFor(profile) }),
    pickFolder: async () => {
      try {
        return { path: await pickFolder() };
      } catch (cause) {
        const message = cause instanceof Error ? cause.message : String(cause);
        refuse("invalid", message.startsWith("The folder picker") ? message : `Folder dialog failed: ${message}`);
      }
    },
    allowedProviders: async ({ profile }) => (await policyFor(profile)).providers,
    allowedMachines: async ({ profile }) => (await policyFor(profile)).machines,
    profilePolicy: async ({ profile }) => policyFor(profile),
  });

  void safeApplyHidden();

  const reloadNote = (providerId: string) =>
    providerId === "*" || providerIds.has(providerId)
      ? ""
      : "\nNew provider id: run `bb plugin reload profiles` to apply it.";

  const usage = [
    "Usage:",
    "  bb profiles list",
    "  bb profiles create <name>",
    "  bb profiles use <project-id> <profile>",
    "  bb profiles env <profile> <provider|*> <NAME> <value>",
    "  bb profiles unset <profile> <provider|*> <NAME>",
    "  bb profiles host-env <profile> <hostId> <provider|*> <NAME> <value>",
    "  bb profiles host-unset <profile> <hostId> <provider|*> <NAME>",
    "  bb profiles effective <profile> <hostId> [provider]",
    "  bb profiles remove <profile>",
    "  bb profiles show [project-id]",
    "  bb profiles providers <profile> <id,id,...|all>",
    "  bb profiles machines <profile> <hostId,...|all>",
  ].join("\n");
  bb.cli.register({
    name: "profiles",
    summary: "Isolated work/personal profiles for provider config and logins",
    commands: [
      { name: "list", summary: "Projects and their profiles", usage: "bb profiles list" },
      { name: "create", summary: "Create a profile", usage: "bb profiles create <name>" },
      {
        name: "use",
        summary: "Assign a project to a profile",
        usage: "bb profiles use <project-id> <profile>",
      },
      {
        name: "env",
        summary: "Set an env var of a profile for one provider (or *)",
        usage: "bb profiles env <profile> <provider|*> <NAME> <value>",
      },
      {
        name: "unset",
        summary: "Remove an env var of a profile, so the provider uses its default",
        usage: "bb profiles unset <profile> <provider|*> <NAME>",
      },
      {
        name: "host-env",
        summary: "Override an env var of a profile on one machine",
        usage: "bb profiles host-env <profile> <hostId> <provider|*> <NAME> <value>",
      },
      {
        name: "host-unset",
        summary: "Remove a machine override, so the profile's global env applies",
        usage: "bb profiles host-unset <profile> <hostId> <provider|*> <NAME>",
      },
      {
        name: "effective",
        summary: "Show the env providers get on one machine and where each value comes from",
        usage: "bb profiles effective <profile> <hostId> [provider]",
      },
      {
        name: "remove",
        summary: "Remove an unused, non-default profile; files on disk stay",
        usage: "bb profiles remove <profile>",
      },
      {
        name: "providers",
        summary: "Restrict which providers a profile may run",
        usage: "bb profiles providers <profile> <id,id,...|all>",
      },
      {
        name: "machines",
        summary: "Restrict which machines a profile may run on",
        usage: "bb profiles machines <profile> <hostId,...|all>",
      },
      {
        name: "show",
        summary: "Show a profile's policy and env, or the profile of a project",
        usage: "bb profiles show [project-id]",
      },
    ],
    async run(argv, ctx) {
      const [command, ...args] = argv;
      try {
        switch (command) {
          case "list": {
            const rows = await projectRows();
            return {
              exitCode: 0,
              stdout: rows
                .map((r) => `${r.id}  ${r.profile.padEnd(10)} ${r.name}`)
                .join("\n"),
            };
          }
          case "create": {
            if (args.length !== 1) break;
            const profiles = await createProfile(args[0]!);
            return { exitCode: 0, stdout: `Profiles: ${profiles.join(", ")}` };
          }
          case "use": {
            if (args.length !== 2) break;
            await assign(args[0]!, args[1]!);
            return { exitCode: 0, stdout: `${args[0]} -> ${args[1]}` };
          }
          case "env": {
            if (args.length !== 4) break;
            const [name, providerId, key, value] = args as [
              string,
              string,
              string,
              string,
            ];
            if (!ENV_NAME.test(key)) {
              return { exitCode: 1, stderr: "Invalid env var name" };
            }
            const profiles = await readProfiles();
            const profile = profiles[name];
            if (profile === undefined) {
              return { exitCode: 1, stderr: `No profile "${name}"` };
            }
            profile[providerId] = { ...profile[providerId], [key]: value };
            await bb.storage.kv.set("profiles", profiles);
            return {
              exitCode: 0,
              stdout: `${name}/${providerId}: ${key} set${reloadNote(providerId)}`,
            };
          }
          case "unset": {
            if (args.length !== 3) break;
            const [name, providerId, key] = args as [string, string, string];
            const profiles = await readProfiles();
            const vars = profiles[name]?.[providerId];
            if (vars === undefined || !(key in vars)) {
              return { exitCode: 1, stderr: `${name}/${providerId}: ${key} is not set` };
            }
            const { [key]: _removed, ...rest } = vars;
            profiles[name]![providerId] = rest;
            await bb.storage.kv.set("profiles", profiles);
            return { exitCode: 0, stdout: `${name}/${providerId}: ${key} removed` };
          }
          case "host-env": {
            if (args.length !== 5) break;
            const [profile, hostId, providerId, name, value] = args as [
              string,
              string,
              string,
              string,
              string,
            ];
            const warning = await checkHost(hostId);
            const plan = planHostEnvSet({
              hostEnv: await readHostEnv(),
              profiles: await readProfiles(),
              profile,
              hostId,
              providerId,
              name,
              value,
            });
            if (!plan.ok) return { exitCode: 1, stderr: plan.error };
            await bb.storage.kv.set("hostEnv", plan.hostEnv);
            return {
              exitCode: 0,
              stdout: `${profile}@${hostId}/${providerId}: ${name} set${reloadNote(providerId)}${warning}`,
            };
          }
          case "host-unset": {
            if (args.length !== 4) break;
            const [profile, hostId, providerId, name] = args as [
              string,
              string,
              string,
              string,
            ];
            const plan = planHostEnvUnset({
              hostEnv: await readHostEnv(),
              profile,
              hostId,
              providerId,
              name,
            });
            if (!plan.ok) return { exitCode: 1, stderr: plan.error };
            await bb.storage.kv.set("hostEnv", plan.hostEnv);
            return {
              exitCode: 0,
              stdout: `${profile}@${hostId}/${providerId}: ${name} removed`,
            };
          }
          case "effective": {
            if (args.length !== 2 && args.length !== 3) break;
            const [profile, hostId, providerId] = args as [string, string, string?];
            const profiles = await readProfiles();
            if (!Object.hasOwn(profiles, profile)) {
              return { exitCode: 1, stderr: `No profile "${profile}"` };
            }
            if (providerId === "*") {
              return { exitCode: 1, stderr: "Give a provider id, or omit it to list all" };
            }
            const warning = await checkHost(hostId);
            const home = await profileHome(hostId);
            const hostProfile = (await readHostEnv())[profile]?.[hostId];
            const sections = (providerId === undefined ? [...providerIds] : [providerId]).map(
              (id) => {
                const entries = effectiveProviderEnv(profiles[profile], id, home, hostProfile);
                const lines = entries.map(
                  (entry, index) =>
                    `  ${entry.name}=${entry.value}  [${entry.source}]` +
                    (index < MAX_CONTRIBUTED_ENV ? "" : " (not applied: over the limit)"),
                );
                return (
                  [`${id}:`, ...(lines.length === 0 ? ["  (no overrides)"] : lines)].join("\n") +
                  reloadNote(id)
                );
              },
            );
            return {
              exitCode: 0,
              stdout: `${profile}@${hostId} (home ${home})\n${sections.join("\n")}${warning}`,
            };
          }
          case "remove": {
            if (args.length !== 1) break;
            const active = await removeProfile(args[0]!);
            return {
              exitCode: 0,
              stdout:
                `${args[0]} removed; active profile: ${active}\n` +
                "Its files on disk and its provider/machine policy were kept.",
            };
          }
          case "providers":
          case "machines": {
            if (args.length !== 2) break;
            const [profile, list] = args as [string, string];
            const isProviders = command === "providers";
            const plan = await planAllowlistUpdate({
              profile,
              list,
              noun: isProviders ? "provider" : "machine",
              profileNames: Object.keys(await readProfiles()),
              current: isProviders ? await readAllowed() : await readMachines(),
              listKnown: async () => {
                const known = isProviders
                  ? await bb.sdk.providers.catalog()
                  : await bb.sdk.hosts.list();
                return known.map(({ id }) => id);
              },
            });
            if (!plan.ok) return { exitCode: 1, stderr: plan.error };
            await bb.storage.kv.set(isProviders ? "allowed" : "machines", plan.lists);
            bb.realtime.publish(CHANGED, { profile, [command]: plan.value });
            return {
              exitCode: 0,
              stdout:
                `${profile}: ${plan.value?.join(", ") ?? `all ${command}`}` +
                (plan.warning === null ? "" : `\n${plan.warning}`),
            };
          }
          case "show": {
            const projectId = args[0] ?? ctx.projectId ?? null;
            const profiles = await readProfiles();
            const name = await profileFor(projectId);
            const policy = await policyFor(name);
            const hosts = (await readHostEnv())[name];
            return {
              exitCode: 0,
              stdout:
                `${projectId ?? "(default)"} -> ${name}\n` +
                `${describePolicy(policy)}\n` +
                `env:\n${JSON.stringify(profiles[name] ?? {}, null, 2)}` +
                (hosts === undefined ? "" : `\nhost env:\n${JSON.stringify(hosts, null, 2)}`),
            };
          }
        }
      } catch (cause) {
        return {
          exitCode: 1,
          stderr: cause instanceof Error ? cause.message : String(cause),
        };
      }
      return { exitCode: 1, stderr: usage };
    },
  });
}
