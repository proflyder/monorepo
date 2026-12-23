export type Env = Record<string, string>;
export type ProfileEnv = Record<string, Env>;
export type Profiles = Record<string, ProfileEnv>;
export type HostEnv = Record<string, Record<string, ProfileEnv>>;
export type Allowlists = Record<string, string[] | null>;
export type EnvEntry = { name: string; value: string; source: string };
export type Policy = { providers: string[] | null; machines: string[] | null };
export type Machine = { id: string; name: string };
type Refused = { ok: false; error: string };
type HostEnvPlan = Refused | { ok: true; hostEnv: HostEnv };
type HostEnvTarget = {
  hostEnv: HostEnv;
  profile: string;
  hostId: string;
  providerId: string;
  name: string;
};
type Decision = { action: "proceed" } | { action: "reject"; message: string };

export const PROFILE_NAME = /^[a-z0-9][a-z0-9_-]{0,31}$/;
export const ENV_NAME = /^[A-Z_][A-Z0-9_]*$/;
export const KNOWN_PROVIDERS = [
  "claude-code",
  "codex",
  "pi",
  "acp-cursor",
  "opencode",
];
export const PROFILES_DIRNAME = ".bb-profiles";
export const MAX_CONTRIBUTED_ENV = 32;
const HOST_ID = /^[^\s,]+$/;

function trimSlash(value: string): string {
  return value.length > 1 && value.endsWith("/") ? value.slice(0, -1) : value;
}

export function profileEnv(name: string, home = "~") {
  const root = `${trimSlash(home)}/${PROFILES_DIRNAME}/${name}`;
  return {
    "claude-code": { CLAUDE_CONFIG_DIR: `${root}/claude` },
    codex: { CODEX_HOME: `${root}/codex` },
    "*": { GH_CONFIG_DIR: `${root}/gh` },
  };
}

export function expandHome(value: string, home: string | undefined): string {
  if (home === undefined || home === "") return value;
  const root = trimSlash(home);
  if (value === "~") return /^[A-Za-z]:$/.test(root) ? `${root}/` : root;
  if (value.startsWith("~/")) return `${root}${value.slice(1)}`;
  return value;
}

export function effectiveProviderEnv(
  profile: ProfileEnv | undefined,
  providerId: string,
  home: string | undefined,
  hostProfile?: ProfileEnv,
): EnvEntry[] {
  const layers: [string, Env | undefined][] = [
    ["*", profile?.["*"]],
    [providerId, profile?.[providerId]],
    ["host *", hostProfile?.["*"]],
    [`host ${providerId}`, hostProfile?.[providerId]],
  ];
  const merged = new Map<string, EnvEntry>();
  for (const [source, vars] of layers) {
    for (const [name, value] of Object.entries(vars ?? {})) {
      merged.set(name, { name, value, source });
    }
  }
  return [...merged.values()]
    .filter(({ name, value }) => ENV_NAME.test(name) && typeof value === "string")
    .map((entry) => ({ ...entry, value: expandHome(entry.value, home) }));
}

export function resolveProviderEnv(
  profile: ProfileEnv | undefined,
  providerId: string,
  home: string | undefined,
  hostProfile?: ProfileEnv,
): Env {
  return Object.fromEntries(
    effectiveProviderEnv(profile, providerId, home, hostProfile).map(
      ({ name, value }) => [name, value],
    ),
  );
}

export function planHostEnvSet({
  hostEnv,
  profiles,
  profile,
  hostId,
  providerId,
  name,
  value,
}: HostEnvTarget & { profiles: Profiles; value: string }): HostEnvPlan {
  if (!Object.hasOwn(profiles, profile)) {
    return { ok: false, error: `No profile "${profile}"` };
  }
  if (!HOST_ID.test(hostId) || hostId === "all" || hostId === "*") {
    return { ok: false, error: `Invalid host id "${hostId}"` };
  }
  if (!ENV_NAME.test(name)) return { ok: false, error: "Invalid env var name" };
  const hosts = hostEnv[profile] ?? {};
  const providers = hosts[hostId] ?? {};
  const vars = { ...providers[providerId], [name]: value };
  return {
    ok: true,
    hostEnv: {
      ...hostEnv,
      [profile]: { ...hosts, [hostId]: { ...providers, [providerId]: vars } },
    },
  };
}

export function planHostEnvUnset({
  hostEnv,
  profile,
  hostId,
  providerId,
  name,
}: HostEnvTarget): HostEnvPlan {
  const vars = hostEnv[profile]?.[hostId]?.[providerId];
  if (vars === undefined || !Object.hasOwn(vars, name)) {
    return { ok: false, error: `${profile}@${hostId}/${providerId}: ${name} is not set` };
  }
  const next = structuredClone(hostEnv);
  const hosts = next[profile]!;
  const providers = hosts[hostId]!;
  const { [name]: _removed, ...rest } = vars;
  providers[providerId] = rest;
  if (Object.keys(rest).length === 0) delete providers[providerId];
  if (Object.keys(providers).length === 0) delete hosts[hostId];
  if (Object.keys(hosts).length === 0) delete next[profile];
  return { ok: true, hostEnv: next };
}

export function planProfileRemoval({
  name,
  profiles,
  defaultProfile,
  assignments,
  active,
  hostEnv,
  lastThreads,
}: {
  name: string;
  profiles: Profiles;
  defaultProfile: string;
  assignments: Record<string, string>;
  active: string;
  hostEnv: HostEnv;
  lastThreads: Record<string, string>;
}):
  | Refused
  | {
      ok: true;
      profiles: Profiles;
      hostEnv: HostEnv;
      lastThreads: Record<string, string>;
      active: string;
    } {
  if (!Object.hasOwn(profiles, name)) {
    return { ok: false, error: `No profile "${name}"` };
  }
  if (name === defaultProfile) {
    return { ok: false, error: `"${name}" is the default profile; change defaultProfile first` };
  }
  if (!Object.hasOwn(profiles, defaultProfile)) {
    return {
      ok: false,
      error: `The default profile "${defaultProfile}" does not exist; fix defaultProfile first`,
    };
  }
  const projects = Object.keys(assignments).filter((id) => assignments[id] === name);
  if (projects.length > 0) {
    return {
      ok: false,
      error:
        `Profile "${name}" is assigned to: ${projects.join(", ")}. ` +
        "Reassign with `bb profiles use <project-id> <profile>` first",
    };
  }
  const { [name]: _profile, ...remaining } = profiles;
  const { [name]: _hosts, ...remainingHostEnv } = hostEnv;
  const { [name]: _thread, ...remainingThreads } = lastThreads;
  return {
    ok: true,
    profiles: remaining,
    hostEnv: remainingHostEnv,
    lastThreads: remainingThreads,
    active: active === name ? defaultProfile : active,
  };
}

function normalizeHome(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const home = value.trim();
  if (home.startsWith("/")) return trimSlash(home);
  if (!/^[A-Za-z]:[\\/]/.test(home)) return null;
  const path = home.replace(/[\\/]+/g, "/");
  return path.length === 3 ? path : trimSlash(path);
}

export function parseHostHomes(raw: unknown): Record<string, string> {
  if (typeof raw !== "string" || raw.trim() === "") return {};
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return {};
  }
  if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
    return {};
  }
  const result: Record<string, string> = {};
  for (const [hostId, home] of Object.entries(parsed)) {
    const normalized = normalizeHome(home);
    if (HOST_ID.test(hostId) && normalized !== null) result[hostId] = normalized;
  }
  return result;
}

export function profilePolicy(
  allowed: Allowlists,
  machines: Allowlists,
  profile: string,
): Policy {
  return {
    providers: allowed[profile] ?? null,
    machines: machines[profile] ?? null,
  };
}

type Noun = "machine" | "provider";

export function parseIdList(
  input: string,
  noun: Noun,
): Refused | { ok: true; value: string[] | null } {
  const trimmed = input.trim();
  if (trimmed === "all") return { ok: true, value: null };
  const ids = [...new Set(trimmed.split(",").map((id) => id.trim()).filter(Boolean))];
  if (ids.length === 0) {
    return { ok: false, error: `Give at least one ${noun} id, or \`all\` to remove the limit` };
  }
  if (ids.includes("all")) {
    return { ok: false, error: `Use either \`all\` or a list of ${noun} ids, not both` };
  }
  for (const id of ids) {
    if (!HOST_ID.test(id)) return { ok: false, error: `Invalid ${noun} id "${id}"` };
  }
  return { ok: true, value: ids };
}

export function validateIds(ids: string[], known: string[], noun: Noun): string | null {
  const unknown = ids.filter((id) => !known.includes(id));
  if (unknown.length === 0) return null;
  const available =
    known.length === 0 ? `bb knows no ${noun}s` : `known ${noun}s: ${known.join(", ")}`;
  return `Unknown ${noun}${unknown.length === 1 ? "" : "s"}: ${unknown.join(", ")} (${available})`;
}

export async function planAllowlistUpdate({
  profile,
  list,
  noun,
  profileNames,
  current,
  listKnown,
}: {
  profile: string;
  list: string;
  noun: Noun;
  profileNames: string[];
  current: Allowlists;
  listKnown: () => Promise<string[]>;
}): Promise<
  | Refused
  | { ok: true; lists: Allowlists; value: string[] | null; warning: string | null }
> {
  if (!profileNames.includes(profile)) {
    return { ok: false, error: `No profile "${profile}"` };
  }
  const parsed = parseIdList(list, noun);
  if (!parsed.ok) return parsed;

  let warning: string | null = null;
  if (parsed.value !== null) {
    let known: string[] | null = null;
    try {
      known = await listKnown();
    } catch {
      warning = `could not list ${noun}s; ${noun} ids were not verified`;
    }
    const error = known === null ? null : validateIds(parsed.value, known, noun);
    if (error !== null) return { ok: false, error };
  }
  return {
    ok: true,
    lists: { ...current, [profile]: parsed.value },
    value: parsed.value,
    warning,
  };
}

export function allowedMachines(machines: Machine[], allowed: string[] | null): Machine[] {
  return machines.filter(({ id }) => allowed === null || allowed.includes(id));
}

export function chooseMachine(
  profile: string,
  machines: Machine[],
  requested: string | undefined,
): Refused | { ok: true; hostId: string } {
  if (requested !== undefined) {
    return machines.some(({ id }) => id === requested)
      ? { ok: true, hostId: requested }
      : { ok: false, error: `Machine "${requested}" is not available to profile "${profile}"` };
  }
  const [only, ...others] = machines;
  if (only === undefined) {
    return { ok: false, error: `No machine is available to profile "${profile}"` };
  }
  if (others.length > 0) {
    const names = machines.map(({ name }) => name).join(", ");
    return { ok: false, error: `Choose a machine for the project: ${names}` };
  }
  return { ok: true, hostId: only.id };
}

export function missingProfileDecision(profile: string): Decision {
  return {
    action: "reject",
    message:
      `Profile "${profile}" does not exist, so its isolation and limits are unknown. ` +
      "Fix the `defaultProfile` setting or assign the project with `bb profiles use`.",
  };
}

export function dispatchDecision({
  profile,
  providerId,
  hostId,
  allowedProviders,
  allowedMachines,
}: {
  profile: string;
  providerId: string;
  hostId: string | null;
  allowedProviders: string[] | null;
  allowedMachines: string[] | null;
}): Decision {
  if (allowedProviders !== null && !allowedProviders.includes(providerId)) {
    return {
      action: "reject",
      message:
        `Provider "${providerId}" is not allowed in profile "${profile}" ` +
        `(allowed: ${allowedProviders.join(", ")}). ` +
        "Pick another provider, or move the project to another profile.",
    };
  }
  if (allowedMachines !== null) {
    if (hostId === null) {
      return {
        action: "reject",
        message:
          `Profile "${profile}" only runs on selected machines ` +
          `(${allowedMachines.join(", ")}), but this thread has no target machine yet. ` +
          "Start it on an allowed machine, or update the profile with `bb profiles machines`.",
      };
    }
    if (!allowedMachines.includes(hostId)) {
      return {
        action: "reject",
        message:
          `Machine "${hostId}" is not allowed in profile "${profile}" ` +
          `(allowed: ${allowedMachines.join(", ")}). ` +
          "Start the thread on an allowed machine, or update the profile with `bb profiles machines`.",
      };
    }
  }
  return { action: "proceed" };
}

export function folderPickerAvailable(platform: string): boolean {
  return platform === "darwin";
}

export function folderPickerError(): string {
  return (
    "The folder picker is only available when the bb server runs on macOS " +
    "with a desktop session. Enter the absolute path on the provider machine manually."
  );
}

export function describePolicy(policy: Policy): string {
  const providers = policy.providers === null ? "all providers" : policy.providers.join(", ");
  const machines = policy.machines === null ? "all machines" : policy.machines.join(", ");
  return `providers: ${providers}\nmachines: ${machines}`;
}
