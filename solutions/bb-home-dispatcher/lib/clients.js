import { DispatchError } from "./errors.js";

export const CLIENT_HEADER = "x-bb-dispatch-client";
export const CLIENT_PATTERN = /^[a-z0-9][a-z0-9-]{0,63}$/u;
const PROFILE_PATTERN = /^[a-z0-9][a-z0-9_-]{0,31}$/u;
const MIN_SECRET_LENGTH = 32;

export function parseClients(raw) {
  const clients = new Map();
  if (raw === undefined || raw === null || String(raw).trim() === "") {
    return { clients, issues: [] };
  }
  let value;
  try {
    value = JSON.parse(String(raw));
  } catch {
    return { clients, issues: ["clients must be a JSON object"] };
  }
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return { clients, issues: ["clients must be a JSON object"] };
  }
  const issues = [];
  for (const [id, entry] of Object.entries(value)) {
    if (!CLIENT_PATTERN.test(id)) {
      issues.push(`client id ${JSON.stringify(id)} must match [a-z0-9-]`);
      continue;
    }
    const secret = entry?.secret;
    const profiles = entry?.profiles;
    if (typeof secret !== "string" || secret.length < MIN_SECRET_LENGTH) {
      issues.push(`client ${id}: secret must have at least ${MIN_SECRET_LENGTH} characters`);
      continue;
    }
    if (
      !Array.isArray(profiles) ||
      profiles.length === 0 ||
      !profiles.every((profile) => typeof profile === "string" && PROFILE_PATTERN.test(profile))
    ) {
      issues.push(`client ${id}: profiles must be a non-empty list of profile names`);
      continue;
    }
    const extra = Object.keys(entry).filter((key) => key !== "secret" && key !== "profiles");
    if (extra.length > 0) {
      issues.push(`client ${id}: unknown fields ${extra.join(", ")}`);
      continue;
    }
    clients.set(id, { id, secret, profiles: new Set(profiles) });
  }
  return { clients, issues };
}

export function scopeOf(client) {
  return client === null || client === undefined
    ? null
    : { client: client.id, profiles: client.profiles };
}

export function allows(scope, profile) {
  return scope === null || (typeof profile === "string" && scope.profiles.has(profile));
}

export function requireProfile(scope, profile) {
  if (!allows(scope, profile)) {
    throw new DispatchError(
      "profile_not_allowed",
      `Профиль «${profile ?? "неизвестен"}» недоступен этому клиенту.`,
    );
  }
}
