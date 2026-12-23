import { createHash } from "node:crypto";

import { allows, requireProfile } from "./clients.js";
import { DispatchError } from "./errors.js";
import {
  nullableStringList,
  profilePolicyOutputSchema,
  profileProjectsOutputSchema,
} from "./schema.js";

const ACTIVE_STATUSES = new Set(["active", "starting", "pending"]);
const RUNNING_STATUSES = new Set(["active", "starting", "pending", "stopping"]);
const WAITING_STATUS = "waiting";

function isWaiting(thread) {
  return thread.hasPendingInteraction === true && !ACTIVE_STATUSES.has(thread.status);
}

function isBusy(thread) {
  return ACTIVE_STATUSES.has(thread.status) || isWaiting(thread);
}

function busyRank(thread) {
  return isBusy(thread) ? 0 : 1;
}

function displayStatus(thread) {
  return isWaiting(thread) ? WAITING_STATUS : thread.status;
}

const VOICE_ANSWER_RULE =
  "Если ждёшь ответа владельца, 🔊-строка заканчивается вопросом со знаком «?»; " +
  "если ответ не нужен — без вопросительного знака в конце.";

const SPAWN_INSTRUCTION =
  "В конце каждого ответа добавляй отдельной строкой: " +
  "🔊 <1–2 фразы для озвучивания по-русски>. " +
  VOICE_ANSWER_RULE;

const TAIL_CHARS = 2000;
const DEFAULT_COMPACT_AFTER_TURNS = 30;
const DEFAULT_COMPACT_AT_CONTEXT_PERCENT = 70;
export const DEFAULT_DISPATCHER_REMINDER =
  "Напоминание: ты голосовой агент; отвечай коротко по-русски " +
  "и заканчивай строкой 🔊 с 1–2 фразами для озвучивания. " +
  VOICE_ANSWER_RULE;
const MODEL_CACHE_MS = 60 * 1000;
const COMPACTION_PENDING_TIMEOUT_MS = 15 * 60 * 1000;
const COMPACTION_COOLDOWN_MS = 10 * 60 * 1000;
const THREAD_PAGE = 200;
const DAY_MS = 24 * 60 * 60 * 1000;
const IDEMPOTENCY_KEEP_MS = 7 * DAY_MS;
const HASH_PREFIX = "sha256:";

export function createDispatcher({
  getSdk,
  kv,
  pluginId,
  getSettings,
  log = { info() {}, warn() {}, error() {}, debug() {} },
  now = () => Date.now(),
  delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  sendWaitMs = 3000,
}) {
  const sdk = () => {
    const value = getSdk();
    if (value === undefined || value === null) {
      throw new DispatchError(
        "server_unavailable",
        "Сервер bb ещё не готов.",
      );
    }
    return value;
  };

  const locks = new Map();
  async function withLock(key, run) {
    const previous = locks.get(key) ?? Promise.resolve();
    let release;
    const current = new Promise((resolve) => {
      release = resolve;
    });
    locks.set(key, previous.then(() => current));
    const tail = locks.get(key);
    await previous.catch(() => {});
    try {
      return await run();
    } finally {
      release();
      if (locks.get(key) === tail) locks.delete(key);
    }
  }

  async function readSettings() {
    const raw = (await getSettings()) ?? {};
    return {
      hmacSecret: raw.hmacSecret,
      workerLimit: clampLimit(raw.workerLimit),
      permissionMode: normalizePermissionMode(raw.permissionMode),
      ...compactionSettingsFrom(raw),
    };
  }

  async function readCompactionSettings() {
    return compactionSettingsFrom((await getSettings()) ?? {});
  }

  function compactStateKey(threadId) {
    return `compact:${threadId}`;
  }

  async function readCompactState(threadId) {
    const stored = await kv.get(compactStateKey(threadId));
    const state = isPlainObject(stored) ? stored : {};
    return {
      turns:
        Number.isSafeInteger(state.turns) && state.turns >= 0 ? state.turns : 0,
      pendingReminder: state.pendingReminder === true,
      lastCompactionAt:
        typeof state.lastCompactionAt === "number"
          ? state.lastCompactionAt
          : null,
      lastCompactionReason:
        typeof state.lastCompactionReason === "string"
          ? state.lastCompactionReason
          : null,
      lastCompactionStatus:
        typeof state.lastCompactionStatus === "string"
          ? state.lastCompactionStatus
          : null,
      pending:
        isPlainObject(state.pending) &&
        Number.isSafeInteger(state.pending.afterSeq) &&
        typeof state.pending.requestedAt === "number"
          ? {
              afterSeq: state.pending.afterSeq,
              requestedAt: state.pending.requestedAt,
              reason:
                typeof state.pending.reason === "string"
                  ? state.pending.reason
                  : "unknown",
              reminded: state.pending.reminded === true,
            }
          : null,
    };
  }

  async function writeCompactState(threadId, state) {
    await kv.set(compactStateKey(threadId), state);
  }

  async function refreshCompactionState(threadId, state, settings) {
    if (state.pending === null) return state;
    const pending = state.pending;
    if (now() - pending.requestedAt > COMPACTION_PENDING_TIMEOUT_MS) {
      state.pending = null;
      state.lastCompactionStatus = "failed";
      state.lastCompactionReason = pending.reason;
      await writeCompactState(threadId, state);
      return state;
    }
    try {
      const rows = await sdk().threads.events.list({
        threadId,
        afterSeq: String(pending.afterSeq),
        order: "asc",
        limit: "5",
        types: ["thread/compacted"],
      });
      if (Array.isArray(rows) && rows.length > 0) {
        state.pending = null;
        state.turns = 0;
        state.pendingReminder =
          settings.dispatcherReminder !== "" && !pending.reminded;
        state.lastCompactionAt = rows[0].createdAt ?? now();
        state.lastCompactionStatus = "completed";
        state.lastCompactionReason = pending.reason;
        await writeCompactState(threadId, state);
      }
    } catch (cause) {
      log.warn(
        `compaction state unavailable for ${threadId}: ${messageOf(cause)}`,
      );
    }
    return state;
  }

  async function contextPercent(threadId) {
    if (typeof sdk().threads.context !== "function") return null;
    try {
      const response = await sdk().threads.context({ threadId });
      const usage = response?.usage;
      if (
        !isPlainObject(usage) ||
        !Number.isFinite(usage.usedTokens) ||
        !Number.isFinite(usage.modelContextWindow) ||
        usage.modelContextWindow <= 0
      ) {
        return null;
      }
      return (usage.usedTokens / usage.modelContextWindow) * 100;
    } catch {
      return null;
    }
  }

  async function idleForCompaction(thread) {
    if (thread.status !== "idle" && thread.status !== "error") return false;
    return !(await hasPendingInteraction(thread.id));
  }

  function inCooldown(state) {
    return (
      state.lastCompactionAt !== null &&
      now() - state.lastCompactionAt < COMPACTION_COOLDOWN_MS
    );
  }

  function reminderOnce(state, settings, compactFirst) {
    if (settings.dispatcherReminder === "") {
      return { text: "", used: state.pendingReminder };
    }
    const afterPending = state.pending !== null && !state.pending.reminded;
    if (!compactFirst && !afterPending && !state.pendingReminder) {
      return { text: "", used: false };
    }
    return { text: settings.dispatcherReminder, used: true };
  }

  function appendReminder(text, reminder) {
    return reminder === "" ? text : `${text}\n\n${reminder}`;
  }

  async function call(method, params, scope = null) {
    switch (method) {
      case "targets":
        return targets(scope);
      case "status":
        return status(params, scope);
      case "validate_spawn":
        return validateSpawn(params, scope);
      case "spawn":
        return spawn(params, scope);
      case "send":
        await requireThreadScope(params.threadId, scope);
        return send(params);
      case "turn_result":
        await requireThreadScope(params.threadId, scope);
        return turnResult(params);
      case "stop":
        await requireThreadScope(params.threadId, scope);
        return stop(params);
      case "compact":
        await requireThreadScope(params.threadId, scope);
        return compactThread(params);
      default:
        throw new DispatchError("unknown_method", "Неизвестная операция.", {
          httpStatus: 400,
        });
    }
  }

  async function readProfileProjects() {
    try {
      const response = await sdk().plugins.callRpc({
        pluginId: "profiles",
        method: "listProjects",
        input: null,
        outputSchema: profileProjectsOutputSchema,
      });
      if (!isPlainObject(response) || !Array.isArray(response.projects)) {
        throw new Error("profiles RPC returned an unexpected shape");
      }
      return response.projects
        .filter(
          (row) =>
            isPlainObject(row) &&
            typeof row.id === "string" &&
            typeof row.name === "string" &&
            typeof row.profile === "string",
        )
        .map((row) => ({
          projectId: row.id,
          name: row.name,
          profile: row.profile,
        }));
    } catch (cause) {
      log.warn(`profiles RPC unavailable: ${messageOf(cause)}`);
      throw new DispatchError(
        "profiles_unavailable",
        "Плагин профилей недоступен, профиль проекта неизвестен.",
      );
    }
  }

  async function readProfilePolicy(profile) {
    try {
      const response = await sdk().plugins.callRpc({
        pluginId: "profiles",
        method: "profilePolicy",
        input: { profile },
        outputSchema: profilePolicyOutputSchema,
      });
      if (
        !isPlainObject(response) ||
        !nullableStringList(response.providers) ||
        !nullableStringList(response.machines)
      ) {
        throw new Error("profiles RPC returned an unexpected policy");
      }
      return {
        providers: response.providers ?? null,
        machines: response.machines ?? null,
      };
    } catch (cause) {
      log.warn(`profiles policy unavailable: ${messageOf(cause)}`);
      if (isNotFound(cause)) {
        throw new DispatchError(
          "profile_not_found",
          `Профиль «${profile}» не найден в плагине профилей.`,
        );
      }
      throw new DispatchError(
        "profiles_unavailable",
        "Плагин профилей недоступен, политика профиля неизвестна.",
      );
    }
  }

  async function readProjects() {
    const rows = await sdk().projects.list({ includePersonal: true });
    return Array.isArray(rows) ? rows : [];
  }

  async function readHosts() {
    const rows = await sdk().hosts.list();
    return Array.isArray(rows) ? rows : [];
  }

  function sourceOf(project) {
    const sources = Array.isArray(project.sources) ? project.sources : [];
    if (sources.length === 0) return null;
    return sources.find((source) => source.isDefault === true) ?? sources[0];
  }

  function sameMachine(machine, wanted) {
    return (
      machine.hostId === wanted ||
      String(machine.name).toLowerCase() === wanted.toLowerCase()
    );
  }

  function machineOf(project, hosts) {
    const source = sourceOf(project);
    if (source === null) return null;
    const host = hosts.get(source.hostId);
    return {
      hostId: source.hostId,
      name: host?.name ?? source.hostId,
      status: host?.status ?? "disconnected",
      path: source.path,
      online: host?.status === "connected",
    };
  }

  async function resolveTarget(params) {
    const [profiles, projects, hosts] = await Promise.all([
      readProfileProjects(),
      readProjects(),
      readHosts(),
    ]);
    const profileRow = profiles.find((row) => row.projectId === params.projectId);
    if (profileRow === undefined) {
      throw new DispatchError(
        "project_not_found",
        "Проект не найден в профилях bb.",
      );
    }
    if (profileRow.profile !== params.profile) {
      throw new DispatchError(
        "profile_mismatch",
        `Проект относится к профилю «${profileRow.profile}», а не «${params.profile}».`,
      );
    }
    const project = projects.find((row) => row.id === params.projectId);
    if (project === undefined) {
      throw new DispatchError("project_not_found", "Проект не найден.");
    }
    const hostMap = new Map(hosts.map((host) => [host.id, host]));
    const machine = machineOf(project, hostMap);
    if (machine === null) {
      throw new DispatchError(
        "machine_missing",
        "У проекта нет машины с исходниками.",
      );
    }
    if (params.machine !== undefined && !sameMachine(machine, params.machine)) {
      throw new DispatchError(
        "machine_mismatch",
        `Проект работает на машине «${machine.name}», а требуется «${params.machine}».`,
      );
    }
    if (!machine.online) {
      throw new DispatchError(
        "machine_offline",
        `Машина «${machine.name}» не в сети.`,
      );
    }
    return { profiles, profileRow, project, machine, hosts: hostMap };
  }

  async function allowedProviders(hostId, allowed) {
    const [catalog, available] = await Promise.all([
      sdk().providers.catalog(),
      sdk().providers.list({ hostId }),
    ]);
    const availableIds = new Set(
      (Array.isArray(available) ? available : [])
        .filter((row) => row?.available !== false)
        .map((row) => row.id),
    );
    return (Array.isArray(catalog) ? catalog : [])
      .filter(
        (row) =>
          row?.enabled === true &&
          availableIds.has(row.id) &&
          (allowed === null || allowed.includes(row.id)),
      )
      .map((row) => ({ id: row.id, displayName: row.displayName ?? row.id }));
  }

  async function loadModels({ projectId, hostId, providerId }) {
    try {
      const response = await sdk().providers.models({
        hostId,
        projectId,
        providerId,
      });
      const providerInfo = (response?.providers ?? []).find(
        (row) => row?.id === providerId,
      );
      const providerLevels = (providerInfo?.reasoningLevels ?? []).map(
        (level) => level.id,
      );
      const models = (response?.models ?? []).map((model) => {
        const levels = (model.supportedReasoningEfforts ?? [])
          .map((effort) => effort.reasoningEffort)
          .filter((value) => typeof value === "string");
        return {
          model: model.id ?? model.model,
          displayName: model.displayName ?? model.id ?? model.model,
          defaultReasoningLevel: model.defaultReasoningEffort ?? null,
          reasoningLevels: levels.length > 0 ? levels : providerLevels,
        };
      });
      return {
        models,
        modelLoadError: response?.modelLoadError
          ? (response.modelLoadError.code ?? "failed")
          : null,
      };
    } catch (cause) {
      log.warn(`provider models failed for ${providerId}: ${messageOf(cause)}`);
      return { models: [], modelLoadError: "failed" };
    }
  }

  const modelCache = new Map();

  async function modelsOf(query, { fresh = false } = {}) {
    const key = [query.projectId, query.hostId, query.providerId].join("\u0000");
    const cached = modelCache.get(key);
    if (!fresh && cached !== undefined && now() - cached.at < MODEL_CACHE_MS) {
      return { ...cached.loaded, cached: true };
    }
    const loaded = await loadModels(query);
    if (loaded.modelLoadError === null && loaded.models.length > 0) {
      modelCache.set(key, { at: now(), loaded });
    } else {
      modelCache.delete(key);
    }
    return { ...loaded, cached: false };
  }

  async function providerModelsFor({ projectId, hostId, providers: allowed }) {
    const providers = await allowedProviders(hostId, allowed);
    return Promise.all(
      providers.map(async (provider) => {
        const { models, modelLoadError } = await modelsOf({
          projectId,
          hostId,
          providerId: provider.id,
        });
        return {
          providerId: provider.id,
          displayName: provider.displayName,
          models,
          ...(modelLoadError === null ? {} : { modelLoadError }),
        };
      }),
    );
  }

  async function requireThreadScope(threadId, scope) {
    if (scope === null) return;
    const [thread, record, profiles] = await Promise.all([
      getThread(threadId),
      kv.get(`thread:${threadId}`),
      readProfileProjects(),
    ]);
    if (record === undefined && thread.originPluginId !== pluginId) {
      throw new DispatchError(
        "thread_not_allowed",
        "Тред создан не этим плагином.",
      );
    }
    const metadata = thread.pluginMetadata ?? {};
    const current = profiles.find((row) => row.projectId === thread.projectId);
    for (const profile of [
      record?.profile ?? metadata.profile,
      metadata.profile ?? record?.profile,
      current?.profile,
    ]) {
      requireProfile(scope, profile);
    }
  }

  async function stop(params) {
    const settings = await readSettings();
    const thread = await getThread(params.threadId);
    const owned =
      (await kv.get(`thread:${params.threadId}`)) !== undefined ||
      thread.originPluginId === pluginId;
    if (!owned) {
      throw new DispatchError(
        "thread_not_allowed",
        "Останавливать можно только треды диспетчера.",
      );
    }
    const threadsApi = sdk().threads;
    if (typeof threadsApi.stop !== "function") {
      throw new DispatchError(
        "stop_unsupported",
        "Сервер bb не умеет останавливать треды из плагина.",
      );
    }
    try {
      await threadsApi.stop({ threadId: params.threadId });
    } catch (cause) {
      log.error(`stop failed for ${params.threadId}: ${messageOf(cause)}`);
      throw new DispatchError("stop_failed", "Не удалось остановить тред.");
    }
    log.info(`stop ${params.threadId}`);
    const children = params.children ? await stopChildren(params.threadId) : [];
    return {
      threadId: params.threadId,
      stopped: true,
      children,
      ref: `thread:${params.threadId}`,
      speech: "Остановил тред.",
    };
  }

  async function listThreads(query) {
    const found = new Map();
    for (let offset = 0; ; offset += THREAD_PAGE) {
      const rows = await sdk().threads.list({
        ...query,
        includeHidden: true,
        limit: THREAD_PAGE,
        offset,
      });
      const page = Array.isArray(rows) ? rows : [];
      const before = found.size;
      for (const row of page) found.set(row.id, row);
      if (page.length < THREAD_PAGE || found.size === before) break;
    }
    return [...found.values()];
  }

  async function stopChildren(threadId) {
    const children = (await listThreads({ archived: false })).filter(
      (row) =>
        !row.deletedAt &&
        (row.parentThreadId === threadId || row.lifecycleOwnerThreadId === threadId),
    );
    const stopped = [];
    for (const child of children) {
      if (!RUNNING_STATUSES.has(child.status)) continue;
      try {
        await sdk().threads.stop({ threadId: child.id });
        stopped.push(child.id);
      } catch (cause) {
        log.warn(`stop failed for child ${child.id}: ${messageOf(cause)}`);
      }
    }
    return stopped;
  }

  async function compactThread(params) {
    const settings = await readCompactionSettings();
    return withLock(`thread:${params.threadId}`, () =>
      compactLocked(params, settings),
    );
  }

  async function compactLocked(params, settings) {
    const thread = await getThread(params.threadId);
    const result = (compacted, reason, percent = null) => ({
      threadId: params.threadId,
      compacted,
      reason,
      contextPercent: percent === null ? null : Math.round(percent),
      speech: compacted ? "Сжимаю контекст." : "Сжатие не нужно.",
    });
    if (thread.deletedAt || thread.archivedAt) return result(false, "gone");
    const state = await refreshCompactionState(
      params.threadId,
      await readCompactState(params.threadId),
      settings,
    );
    if (state.pending !== null) return result(false, "pending");
    if (!(await idleForCompaction(thread))) return result(false, "busy");
    if (inCooldown(state)) return result(false, "cooldown");
    const percent = await contextPercent(params.threadId);
    if (percent === null) return result(false, "no_usage");
    if (percent < params.atContextPercent) return result(false, "below_threshold", percent);
    let afterSeq;
    try {
      afterSeq = await lastEventSeq(params.threadId);
      await sdk().threads.compact({ threadId: params.threadId });
    } catch (cause) {
      log.warn(`compact refused for ${params.threadId}: ${messageOf(cause)}`);
      return result(false, "refused", percent);
    }
    const requestedAt = now();
    await afterDelivery(`compaction state of ${params.threadId}`, () =>
      writeCompactState(params.threadId, {
        ...state,
        pending: { afterSeq, requestedAt, reason: "context", reminded: false },
        lastCompactionAt: requestedAt,
        lastCompactionReason: "context",
        lastCompactionStatus: "requested",
      }),
    );
    log.info(`compact ${params.threadId} at ${Math.round(percent)}%`);
    return result(true, "requested", percent);
  }

  async function targets(scope = null) {
    const [profiles, projects, hosts] = await Promise.all([
      readProfileProjects(),
      readProjects(),
      readHosts(),
    ]);
    const hostMap = new Map(hosts.map((host) => [host.id, host]));
    const projectMap = new Map(projects.map((project) => [project.id, project]));
    const policies = new Map();
    const policyOf = (profile) => {
      if (!policies.has(profile)) policies.set(profile, readProfilePolicy(profile));
      return policies.get(profile);
    };
    const visible = profiles.filter(
      (row) => allows(scope, row.profile) && projectMap.has(row.projectId),
    );
    const rows = await Promise.all(
      visible.map(async (profileProject) => {
        const project = projectMap.get(profileProject.projectId);
        const machine = machineOf(project, hostMap);
        const policy = await policyOf(profileProject.profile);
        const providers =
          machine === null
            ? []
            : await providerModelsFor({
                projectId: project.id,
                hostId: machine.hostId,
                providers: policy.providers,
              });
        return {
          projectId: project.id,
          name: profileProject.name,
          profile: profileProject.profile,
          policy,
          machine:
            machine === null
              ? null
              : {
                  hostId: machine.hostId,
                  name: machine.name,
                  status: machine.status,
                  online: machine.online,
                },
          providers,
        };
      }),
    );
    rows.sort((a, b) => a.name.localeCompare(b.name, "ru"));
    return {
      projects: rows,
      speech: `Доступно проектов: ${rows.length}.`,
    };
  }

  async function status(params, scope = null) {
    if (params.profile !== null) requireProfile(scope, params.profile);
    const [threads, projects, hosts] = await Promise.all([
      listThreads({ archived: false }),
      readProjects().catch(() => []),
      readHosts().catch(() => []),
    ]);
    let profileMap = new Map();
    try {
      profileMap = new Map(
        (await readProfileProjects()).map((row) => [
          row.projectId,
          row.profile,
        ]),
      );
    } catch (cause) {
      if (scope !== null || params.profile !== null) throw cause;
    }
    const hostMap = new Map(hosts.map((host) => [host.id, host]));
    const projectMap = new Map(projects.map((project) => [project.id, project]));
    const recentSince =
      params.recentHours === null ? null : now() - params.recentHours * 3_600_000;
    const inProfile = (thread) =>
      allows(scope, profileMap.get(thread.projectId)) &&
      (params.profile === null || profileMap.get(thread.projectId) === params.profile);
    const isRecent = (thread) =>
      recentSince === null || isBusy(thread) || (thread.updatedAt ?? 0) >= recentSince;
    const rows = threads
      .filter((thread) => !thread.archivedAt && !thread.deletedAt)
      .filter(inProfile)
      .filter(isRecent)
      .sort((a, b) => busyRank(a) - busyRank(b) || (b.updatedAt ?? 0) - (a.updatedAt ?? 0))
      .slice(0, params.limit);

    const compactionSettings = await readCompactionSettings();
    const describe = async (thread) => {
      const project = projectMap.get(thread.projectId);
      const hostId =
        thread.environmentHostId ?? (project ? sourceOf(project)?.hostId : null);
      const host = hostId === undefined || hostId === null ? null : hostMap.get(hostId);
      let runningSeconds = null;
      if (ACTIVE_STATUSES.has(thread.status)) {
        const started = await lastTurnStartedAt(thread.id);
        runningSeconds = Math.max(
          0,
          Math.floor((now() - (started ?? thread.createdAt ?? now())) / 1000),
        );
      }
      return {
        threadId: thread.id,
        title: thread.title ?? thread.titleFallback ?? null,
        projectId: thread.projectId,
        projectName: project?.name ?? null,
        profile: profileMap.get(thread.projectId) ?? null,
        machine:
          hostId === undefined || hostId === null
            ? null
            : {
                hostId,
                name: host?.name ?? hostId,
                status: host?.status ?? "disconnected",
              },
        status: displayStatus(thread),
        runtimeSeconds: runningSeconds,
        updatedAt: thread.updatedAt ?? null,
        compact: compactSummary(await readCompactState(thread.id)),
      };
    };
    const result = await Promise.all(rows.map(describe));
    const running = result.filter((row) => ACTIVE_STATUSES.has(row.status)).length;
    return {
      threads: result,
      limit: params.limit,
      compaction: {
        afterTurns: compactionSettings.compactAfterTurns,
        atContextPercent: compactionSettings.compactAtContextPercent,
      },
      speech:
        running === 0
          ? "Работающих тредов нет."
          : `Работают тредов: ${running}.`,
    };
  }

  async function lastTurnStartedAt(threadId) {
    try {
      const rows = await sdk().threads.events.list({
        threadId,
        order: "desc",
        limit: "1",
        types: ["turn/started"],
      });
      return Array.isArray(rows) && rows.length > 0 ? rows[0].createdAt : null;
    } catch {
      return null;
    }
  }

  async function validateSpawn(params, scope = null) {
    requireProfile(scope, params.profile);
    const settings = await readSettings();
    const target = await resolveTarget(params);
    const policy = await readProfilePolicy(params.profile);
    if (
      policy.providers !== null &&
      !policy.providers.includes(params.providerId)
    ) {
      throw new DispatchError(
        "provider_not_allowed",
        `Провайдер «${params.providerId}» не разрешён профилю «${params.profile}».`,
      );
    }
    if (
      policy.machines !== null &&
      !policy.machines.includes(target.machine.hostId)
    ) {
      throw new DispatchError(
        "machine_not_allowed",
        `Машина «${target.machine.name}» не разрешена профилю «${params.profile}».`,
      );
    }
    const providers = await allowedProviders(
      target.machine.hostId,
      policy.providers,
    );
    if (!providers.some((row) => row.id === params.providerId)) {
      throw new DispatchError(
        "provider_unavailable",
        `Провайдер «${params.providerId}» недоступен на машине.`,
      );
    }
    const query = {
      projectId: params.projectId,
      hostId: target.machine.hostId,
      providerId: params.providerId,
    };
    const wantedModel = (loaded) =>
      loaded.models.find((row) => row.model === params.model);
    let loaded = await modelsOf(query);
    const known = wantedModel(loaded);
    const accepted =
      known !== undefined && reasoningSupported(known, params.reasoningLevel);
    if (loaded.cached && !accepted) loaded = await modelsOf(query, { fresh: true });
    if (loaded.modelLoadError !== null && loaded.models.length === 0) {
      throw new DispatchError(
        "provider_unavailable",
        `Провайдер «${params.providerId}» не отдаёт список моделей.`,
      );
    }
    const model = wantedModel(loaded);
    if (model === undefined) {
      throw new DispatchError(
        "model_not_found",
        `Модель «${params.model}» недоступна у провайдера «${params.providerId}».`,
      );
    }
    if (!reasoningSupported(model, params.reasoningLevel)) {
      throw new DispatchError(
        "reasoning_not_supported",
        model.reasoningLevels.length === 0
          ? `Модель «${params.model}» не принимает уровень reasoning.`
          : `Модель «${params.model}» не поддерживает уровень «${params.reasoningLevel}».`,
      );
    }
    const active = await countActiveThreads();
    if (active >= settings.workerLimit) {
      throw new DispatchError(
        "thread_limit",
        `Достигнут лимит одновременных тредов: ${settings.workerLimit}.`,
      );
    }
    return {
      projectId: params.projectId,
      profile: params.profile,
      providerId: params.providerId,
      model: params.model,
      reasoningLevel: params.reasoningLevel,
      machine: {
        hostId: target.machine.hostId,
        name: target.machine.name,
        status: target.machine.status,
      },
      activeThreads: active,
      limit: settings.workerLimit,
      speech: "Можно запускать.",
    };
  }

  async function countActiveThreads() {
    const threads = await listThreads({ originPluginId: pluginId });
    return threads.filter((row) => ACTIVE_STATUSES.has(row.status)).length;
  }

  async function findSpawned(idempotencyKey) {
    const read = sdk().threads.experimental_listPluginMetadata;
    if (typeof read !== "function") return null;
    try {
      const ids = (await listThreads({ originPluginId: pluginId })).map((row) => row.id);
      for (let start = 0; start < ids.length; start += THREAD_PAGE) {
        const { threads } = await sdk().threads.experimental_listPluginMetadata({
          pluginId,
          threadIds: ids.slice(start, start + THREAD_PAGE),
        });
        const found = threads.find(
          (row) => row.metadata?.idempotencyKey === idempotencyKey,
        );
        if (found !== undefined) return found;
      }
    } catch (cause) {
      log.warn(`thread metadata unavailable: ${messageOf(cause)}`);
    }
    return null;
  }

  async function afterDelivery(what, run) {
    try {
      await run();
    } catch (cause) {
      log.error(`could not save ${what}: ${messageOf(cause)}`);
    }
  }

  async function spawn(params, scope = null) {
    const fingerprint = fingerprintOf("spawn", params);
    sweepRecords();
    return withLock("spawn", async () => {
      const settings = await readSettings();
      const existing = await readIdempotent(
        params.idempotencyKey,
        fingerprint,
      );
      if (existing !== null) {
        return idempotentSpawnResult(existing);
      }
      const spawned = await findSpawned(params.idempotencyKey);
      if (spawned !== null) {
        const { fingerprint: known = fingerprint, projectId, profile } = spawned.metadata;
        requireSameRequest(known, fingerprint);
        return idempotentSpawnResult({ threadId: spawned.threadId, projectId, profile });
      }
      const target = await validateSpawn(params, scope);
      let thread;
      try {
        thread = await sdk().threads.spawn({
          projectId: params.projectId,
          environment: { type: "project-default" },
          providerId: params.providerId,
          model: params.model,
          reasoningLevel: params.reasoningLevel,
          permissionMode: settings.permissionMode,
          title: params.title,
          prompt: `${params.prompt}\n\n---\n${SPAWN_INSTRUCTION}`,
          visibility: "visible",
          pluginMetadata: {
            dispatcher: pluginId,
            idempotencyKey: params.idempotencyKey,
            fingerprint,
            profile: params.profile,
            projectId: params.projectId,
            ...(scope === null ? {} : { client: scope.client }),
          },
        });
      } catch (cause) {
        log.error(`spawn failed: ${messageOf(cause)}`);
        throw new DispatchError("spawn_failed", "Не удалось создать тред.");
      }
      const threadId = thread?.id ?? thread?.threadId;
      if (typeof threadId !== "string" || threadId.length === 0) {
        throw new DispatchError(
          "spawn_failed",
          "bb не вернул идентификатор треда.",
        );
      }
      await afterDelivery(`thread record of ${threadId}`, () =>
        kv.set(`thread:${threadId}`, {
          threadId,
          title: params.title,
          projectId: params.projectId,
          profile: params.profile,
          createdAt: now(),
          idempotencyKey: params.idempotencyKey,
          ...(scope === null ? {} : { client: scope.client }),
        }),
      );
      await afterDelivery(`idempotency record of ${threadId}`, () =>
        writeIdempotent(params.idempotencyKey, {
          method: "spawn",
          fingerprint,
          threadId,
          projectId: params.projectId,
          profile: params.profile,
          createdAt: now(),
        }),
      );
      log.info(
        `spawn ${threadId} project=${params.projectId} profile=${params.profile}`,
      );
      return {
        threadId,
        title: params.title,
        projectId: params.projectId,
        profile: params.profile,
        machine: {
          hostId: target.machine.hostId,
          name: target.machine.name,
          status: target.machine.status,
        },
        ref: `thread:${threadId}`,
        speech: `Запустил тред «${truncate(params.title, 80)}».`,
      };
    });
  }

  async function send(params) {
    const settings = await readSettings();
    const fingerprint = fingerprintOf("send", params);
    sweepRecords();
    return withLock(`send:${params.idempotencyKey}`, async () => {
      const existing = await readIdempotent(
        params.idempotencyKey,
        fingerprint,
      );
      if (existing !== null) {
        return {
          threadId: existing.threadId,
          afterSeq: existing.afterSeq ?? 0,
          requestSeq: existing.requestSeq ?? null,
          requestId: existing.requestId ?? null,
          delivery: existing.delivery ?? "sent",
          ref: `thread:${existing.threadId}`,
          idempotent: true,
          speech: "Сообщение уже отправлено.",
        };
      }
      const thread = await getThread(params.threadId);
      const owned =
          (await kv.get(`thread:${params.threadId}`)) !== undefined ||
        thread.originPluginId === pluginId;
      if (!owned) {
        throw new DispatchError(
          "thread_not_allowed",
          "Писать можно только в треды диспетчера.",
        );
      }
      const record = (result) =>
        afterDelivery(`idempotency record of ${params.threadId}`, () =>
          writeIdempotent(params.idempotencyKey, {
            method: "send",
            fingerprint,
            threadId: params.threadId,
            afterSeq: result.afterSeq,
            requestSeq: result.requestSeq,
            requestId: result.requestId,
            delivery: result.delivery,
            createdAt: now(),
          }),
        );
      const delivered = await withLock(`thread:${params.threadId}`, () =>
        deliver(params, thread, settings, record),
      );
      const request = await waitForTurnRequest(params.threadId, delivered.afterSeq);
      const result =
        request === null
          ? delivered
          : {
              ...delivered,
              requestSeq: request.seq,
              requestId: request.data?.requestId ?? null,
            };
      if (request !== null) await record(result);
      log.info(
        `send ${params.threadId} seq=${result.afterSeq} request=${result.requestId ?? "pending"}`,
      );
      return result;
    });
  }

  async function deliver(params, thread, settings, record) {
    const state = await refreshCompactionState(
      params.threadId,
      await readCompactState(params.threadId),
      settings,
    );
    let compactTrigger = null;
    if (
      state.pending === null &&
      !inCooldown(state) &&
      (await idleForCompaction(thread))
    ) {
      const percent = await contextPercent(params.threadId);
      if (percent === null) {
        if (state.turns >= settings.compactAfterTurns) compactTrigger = "turns";
      } else if (percent >= settings.compactAtContextPercent) {
        compactTrigger = "context";
      }
    }
    const compactFirst = compactTrigger !== null;
    const reminder = reminderOnce(state, settings, compactFirst);

    let afterSeq;
    let response;
    try {
      afterSeq = await lastEventSeq(params.threadId);
      response = await sdk().threads.send({
        threadId: params.threadId,
        mode: state.pending === null ? "auto" : "queue",
        ...(compactFirst ? { compactFirst: true } : {}),
        input: [
          {
            type: "text",
            text: appendReminder(params.text, reminder.text),
            mentions: [],
          },
        ],
      });
    } catch (cause) {
      log.error(`send failed for ${params.threadId}: ${messageOf(cause)}`);
      throw new DispatchError("send_failed", "Не удалось отправить сообщение.");
    }

    const result = {
      threadId: params.threadId,
      afterSeq,
      requestSeq: null,
      requestId: null,
      delivery: response?.delivery ?? "sent",
      compactFirst,
      compactTrigger,
      ...(reminder.used ? { reminder: true } : {}),
      ref: `thread:${params.threadId}`,
      speech: "Передал агенту.",
    };
    await record(result);

    state.turns += 1;
    if (reminder.used) {
      state.pendingReminder = false;
      if (state.pending !== null) state.pending.reminded = true;
    }
    if (compactFirst) {
      state.turns = 0;
      state.lastCompactionAt = now();
      state.lastCompactionReason = compactTrigger;
      state.lastCompactionStatus = "requested";
    }
    await afterDelivery(`compaction state of ${params.threadId}`, () =>
      writeCompactState(params.threadId, state),
    );
    return result;
  }

  async function waitForTurnRequest(threadId, afterSeq) {
    const deadline = now() + sendWaitMs;
    for (;;) {
      try {
        const request = await firstEvent(threadId, afterSeq, [
          "client/turn/requested",
        ]);
        if (request !== undefined) return request;
      } catch (cause) {
        log.warn(`turn request of ${threadId} not seen: ${messageOf(cause)}`);
      }
      if (now() >= deadline) return null;
      await delay(100);
    }
  }

  async function turnResult(params) {
    await getThread(params.threadId);
    const request = await firstEvent(params.threadId, params.afterSeq, [
      "client/turn/requested",
    ]);
    const pending = await hasPendingInteraction(params.threadId);
    const thread = await getThread(params.threadId);

    if (request === undefined) {
      if (pending) return waitingInputResult(params.threadId, "Ждёт ответа.");
      if (thread.status === "error") return failedResult(params.threadId, null);
      if (RUNNING_STATUSES.has(thread.status)) {
        return runningResult(params.threadId, "Выполняется.");
      }
      return {
        threadId: params.threadId,
        ref: `thread:${params.threadId}`,
        status: "idle",
        speech: "Ход ещё не начался.",
        spoken: null,
        text: null,
      };
    }

    const completion = await firstEvent(params.threadId, request.seq, [
      "turn/completed",
    ]);

    if (completion === undefined) {
      if (pending) return waitingInputResult(params.threadId, "Ждёт ответа.");
      if (thread.status === "error") return failedResult(params.threadId, request);
      if (RUNNING_STATUSES.has(thread.status)) {
        return runningResult(params.threadId, "Выполняется.", request);
      }
      return {
        ...runningResult(params.threadId, "Ход ещё не завершён.", request),
        status: "idle",
      };
    }

    const status = completion.data?.status;
    if (status === "failed") {
      const systemError = await lastEvent(
        params.threadId,
        request.seq,
        completion.seq,
        ["system/error"],
      );
      const message =
        completion.data?.error?.message ?? systemError?.data?.message;
      return failedResult(params.threadId, request, completion, message);
    }
    if (status === "interrupted") {
      return failedResult(
        params.threadId,
        request,
        completion,
        "Ход прерван.",
      );
    }

    const text =
      (await lastAgentMessage(
        params.threadId,
        request.seq,
        completion.seq,
      )) ?? (await safeOutput(params.threadId));
    const spoken = extractSpoken(text);
    const cleaned = cleanMarkdown(text);
    return {
      threadId: params.threadId,
      ref: `thread:${params.threadId}`,
      status: "idle",
      speech: spoken === null ? "Готово." : `Готово: ${truncate(spoken, 140)}`,
      spoken,
      text: cleaned === "" ? null : truncate(cleaned, 200),
      tail: typeof text === "string" && text !== "" ? text.slice(-TAIL_CHARS) : null,
      requestSeq: request.seq,
      completedSeq: completion.seq,
    };
  }

  async function firstEvent(threadId, afterSeq, types) {
    const rows = await sdk().threads.events.list({
      threadId,
      afterSeq: String(afterSeq),
      order: "asc",
      limit: "1",
      types,
    });
    return Array.isArray(rows) ? rows[0] : undefined;
  }

  async function lastEvent(threadId, afterSeq, beforeSeq, types) {
    const rows = await sdk().threads.events.list({
      threadId,
      afterSeq: String(afterSeq),
      beforeSeq: String(beforeSeq),
      order: "desc",
      limit: "1",
      types,
    });
    return Array.isArray(rows) ? rows[0] : undefined;
  }

  async function lastAgentMessage(threadId, afterSeq, beforeSeq) {
    const rows = await sdk().threads.events.list({
      threadId,
      afterSeq: String(afterSeq),
      beforeSeq: String(beforeSeq),
      order: "desc",
      limit: "50",
      types: ["item/completed"],
    });
    for (const row of Array.isArray(rows) ? rows : []) {
      const item = row.data?.item;
      if (item?.type === "agentMessage" && typeof item.text === "string") {
        return item.text;
      }
    }
    return null;
  }

  async function getThread(threadId) {
    try {
      return await sdk().threads.get({ threadId });
    } catch (cause) {
      throw new DispatchError("thread_not_found", "Тред не найден.", {
        cause,
      });
    }
  }

  async function lastEventSeq(threadId) {
    const rows = await sdk().threads.events.list({
      threadId,
      order: "desc",
      limit: "1",
    });
    return Array.isArray(rows) && rows.length > 0 ? rows[0].seq : 0;
  }

  async function hasPendingInteraction(threadId) {
    try {
      const rows = await sdk().threads.interactions.list({ threadId });
      return (
        Array.isArray(rows) &&
        rows.some((row) => row?.status === "pending")
      );
    } catch {
      return false;
    }
  }

  async function safeOutput(threadId) {
    try {
      const response = await sdk().threads.output({ threadId });
      return typeof response?.output === "string" ? response.output : "";
    } catch {
      return "";
    }
  }

  function runningResult(threadId, speech, request) {
    return {
      threadId,
      ref: `thread:${threadId}`,
      status: "running",
      speech,
      spoken: null,
      text: null,
      ...(request === undefined ? {} : { requestSeq: request.seq }),
    };
  }

  function waitingInputResult(threadId, speech) {
    return {
      threadId,
      ref: `thread:${threadId}`,
      status: "waiting_input",
      speech,
      spoken: null,
      text: null,
    };
  }

  function failedResult(threadId, request, completion, message) {
    const reason =
      message ?? completion?.data?.error?.message ?? "Ход завершился ошибкой.";
    return {
      threadId,
      ref: `thread:${threadId}`,
      status: "failed",
      speech: `Ошибка: ${truncate(reason, 140)}`,
      spoken: null,
      text: truncate(reason, 200),
      ...(request === undefined ? {} : { requestSeq: request.seq }),
      ...(completion === undefined ? {} : { completedSeq: completion.seq }),
    };
  }

  async function readIdempotent(key, fingerprint) {
    const stored = await kv.get(`idem:${key}`);
    if (stored === undefined || stored === null) return null;
    requireSameRequest(hashed(stored.fingerprint), fingerprint);
    return stored;
  }

  function requireSameRequest(known, fingerprint) {
    if (known === fingerprint) return;
    throw new DispatchError(
      "idempotency_conflict",
      "Ключ идемпотентности уже использован с другими параметрами.",
    );
  }

  let sweptAt = null;
  function sweepRecords() {
    if (sweptAt !== null && now() - sweptAt < DAY_MS) return;
    sweptAt = now();
    void Promise.all([sweepIdempotency(), sweepThreads()]).catch((cause) =>
      log.warn(`record cleanup failed: ${messageOf(cause)}`),
    );
  }

  async function sweepIdempotency() {
    for (const key of await kv.list("idem:")) {
      const record = await kv.get(key);
      if (now() - (record?.createdAt ?? 0) > IDEMPOTENCY_KEEP_MS) {
        await kv.delete(key);
      }
    }
  }

  async function sweepThreads() {
    const keys = [...(await kv.list("thread:")), ...(await kv.list("compact:"))];
    const idOf = (key) => key.slice(key.indexOf(":") + 1);
    const ids = [...new Set(keys.map(idOf))];
    const gone = new Set();
    for (const threadId of ids) {
      if (await isDeleted(threadId)) gone.add(threadId);
    }
    for (const key of keys) {
      if (gone.has(idOf(key))) await kv.delete(key);
    }
  }

  async function isDeleted(threadId) {
    try {
      return Boolean((await sdk().threads.get({ threadId })).deletedAt);
    } catch (cause) {
      return cause?.status === 404 || cause?.code === "thread_not_found";
    }
  }

  async function writeIdempotent(key, value) {
    await kv.set(`idem:${key}`, value);
  }

  function idempotentSpawnResult(existing) {
    return {
      threadId: existing.threadId,
      projectId: existing.projectId ?? null,
      profile: existing.profile ?? null,
      ref: `thread:${existing.threadId}`,
      idempotent: true,
      speech: "Тред уже создан.",
    };
  }

  return { call };
}

function compactSummary(state) {
  return {
    turnsSinceCompaction: state.turns,
    lastCompactionAt: state.lastCompactionAt,
    lastCompactionReason: state.lastCompactionReason,
    lastCompactionStatus: state.lastCompactionStatus,
    pendingReminder: state.pendingReminder,
    compactionPending: state.pending !== null,
  };
}

function compactionSettingsFrom(raw) {
  return {
    compactAfterTurns: clampInteger(
      raw.compactAfterTurns,
      1,
      500,
      DEFAULT_COMPACT_AFTER_TURNS,
    ),
    compactAtContextPercent: clampInteger(
      raw.compactAtContextPercent,
      1,
      100,
      DEFAULT_COMPACT_AT_CONTEXT_PERCENT,
    ),
    dispatcherReminder:
      typeof raw.dispatcherReminder === "string"
        ? raw.dispatcherReminder.trim()
        : DEFAULT_DISPATCHER_REMINDER,
  };
}

function clampInteger(value, min, max, fallback) {
  const number = Number(value);
  if (!Number.isSafeInteger(number)) return fallback;
  return Math.min(max, Math.max(min, number));
}

function reasoningSupported(model, level) {
  if (model.reasoningLevels.length === 0) {
    return level === model.defaultReasoningLevel;
  }
  return model.reasoningLevels.includes(level);
}

export function extractSpoken(text) {
  if (typeof text !== "string") return null;
  const lines = text.split(/\r?\n/u);
  for (let index = lines.length - 1; index >= 0; index -= 1) {
    const match = lines[index].match(/🔊\s*(.+)$/u);
    if (match) {
      const value = match[1].replace(/^[:—-]\s*/u, "").trim();
      if (value !== "") return truncate(value, 280);
    }
  }
  return null;
}

export function cleanMarkdown(text) {
  if (typeof text !== "string") return "";
  return text
    .replace(/```[\s\S]*?```/gu, " ")
    .replace(/`([^`]*)`/gu, "$1")
    .replace(/!\[[^\]]*\]\([^)]*\)/gu, " ")
    .replace(/\[([^\]]*)\]\([^)]*\)/gu, "$1")
    .replace(/^#{1,6}\s+/gmu, "")
    .replace(/^>\s?/gmu, "")
    .replace(/^\s*[-*+]\s+/gmu, "")
    .replace(/(\*\*|\*)(.*?)\1/gu, "$2")
    .replace(/(?<![\p{L}\p{N}_])(__|_)(?=\S)(.*?\S)\1(?![\p{L}\p{N}_])/gu, "$2")
    .replace(/\s+/gu, " ")
    .trim();
}

function truncate(text, max) {
  const value = String(text ?? "").trim();
  if (value.length <= max) return value;
  return `${value.slice(0, max - 1).trimEnd()}…`;
}

function clampLimit(value) {
  const number = Number(value);
  if (!Number.isFinite(number)) return 2;
  return Math.min(20, Math.max(1, Math.trunc(number)));
}

function normalizePermissionMode(value) {
  if (value === undefined || value === null || value === "") return "auto";
  if (value === "auto" || value === "accept-edits") return value;
  throw new DispatchError(
    "bad_settings",
    "permissionMode допускает только auto или accept-edits.",
  );
}

function fingerprintOf(method, params) {
  return hashed(`${method}:${JSON.stringify(params)}`);
}

function hashed(value) {
  const text = String(value);
  if (text.startsWith(HASH_PREFIX)) return text;
  return HASH_PREFIX + createHash("sha256").update(text).digest("hex");
}

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function messageOf(cause) {
  return cause instanceof Error ? cause.message : String(cause);
}

function isNotFound(cause) {
  return (
    isPlainObject(cause) &&
    (cause.code === "not_found" || cause.code === "profile_not_found")
  );
}
