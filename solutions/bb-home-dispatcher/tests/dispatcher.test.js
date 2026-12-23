import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import plugin from "../server.js";
import { parseClients } from "../lib/clients.js";
import {
  cleanMarkdown,
  createDispatcher,
  DEFAULT_DISPATCHER_REMINDER,
} from "../lib/dispatcher.js";
import { sign } from "../lib/hmac.js";

const ANSWERS = JSON.parse(
  readFileSync(new URL("../contract/answers.json", import.meta.url), "utf8"),
);
const SECRET = "test-secret";
const PLUGIN_ID = "home-dispatcher";

function fakeKv() {
  const map = new Map();
  return {
    map,
    async get(key) {
      return map.has(key) ? structuredClone(map.get(key)) : undefined;
    },
    async set(key, value) {
      map.set(key, structuredClone(value));
    },
    async delete(key) {
      map.delete(key);
    },
    async list(prefix = "") {
      return [...map.keys()].filter((key) => key.startsWith(prefix)).sort();
    },
  };
}

function makeWorld() {
  const projects = [
    {
      id: "proj_alpha",
      name: "Alpha",
      sources: [
        {
          hostId: "host_mac",
          path: "/work/alpha",
          isDefault: true,
          type: "local_path",
        },
      ],
    },
    {
      id: "proj_beta",
      name: "Beta",
      sources: [
        {
          hostId: "host_mac",
          path: "/work/beta",
          isDefault: true,
          type: "local_path",
        },
      ],
    },
    {
      id: "proj_gamma",
      name: "Gamma",
      sources: [
        {
          hostId: "host_off",
          path: "/work/gamma",
          isDefault: true,
          type: "local_path",
        },
      ],
    },
  ];
  const profiles = [
    { id: "proj_alpha", name: "Alpha", profile: "work" },
    { id: "proj_beta", name: "Beta", profile: "personal" },
    { id: "proj_gamma", name: "Gamma", profile: "work" },
  ];
  const policies = new Map([
    ["work", { providers: null, machines: null }],
    ["personal", { providers: null, machines: null }],
  ]);
  const hosts = [
    { id: "host_mac", name: "Mac", status: "connected" },
    { id: "host_off", name: "Offline", status: "disconnected" },
  ];
  const catalog = [
    { id: "codex", displayName: "Codex", enabled: true, available: true },
    {
      id: "opencode",
      displayName: "OpenCode",
      enabled: true,
      available: true,
    },
    {
      id: "claude-code",
      displayName: "Claude Code",
      enabled: true,
      available: true,
    },
  ];
  const models = {
    codex: {
      levels: ["low", "medium", "high"],
      rows: [
        {
          id: "gpt-5.2-codex",
          displayName: "GPT-5.2 Codex",
          defaultReasoningEffort: "medium",
          supportedReasoningEfforts: ["low", "medium", "high"],
        },
      ],
    },
    opencode: {
      levels: ["low", "medium"],
      rows: [
        {
          id: "opencode-go/deepseek-v4.1-flash",
          displayName: "DeepSeek Flash",
          defaultReasoningEffort: "low",
          supportedReasoningEfforts: ["low", "medium"],
        },
      ],
    },
    "claude-code": {
      levels: ["low", "high"],
      rows: [
        {
          id: "claude-sonnet",
          displayName: "Claude Sonnet",
          defaultReasoningEffort: "high",
          supportedReasoningEfforts: ["low", "high"],
        },
      ],
    },
  };

  const threads = new Map();
  const events = new Map();
  const pending = new Map();
  const contextUsage = new Map();
  const calls = [];
  let threadCounter = 0;
  let requestCounter = 0;
  let parseCalls = 0;

  function record(path, args) {
    calls.push({ path, args });
  }

  function pushEvent(threadId, type, data = {}) {
    const list = events.get(threadId) ?? [];
    const seq = list.length === 0 ? 1 : list[list.length - 1].seq + 1;
    const row = {
      id: `ev_${threadId}_${seq}`,
      threadId,
      seq,
      createdAt: Date.now(),
      scope: { kind: "thread" },
      type,
      data,
    };
    list.push(row);
    events.set(threadId, list);
    return row;
  }

  function setThreadStatus(threadId, status) {
    const thread = threads.get(threadId);
    if (thread) {
      thread.status = status;
      thread.updatedAt = Date.now();
    }
  }

  const sdk = {
    projects: {
      async list() {
        record("projects.list", {});
        return structuredClone(projects);
      },
    },
    hosts: {
      async list() {
        record("hosts.list", {});
        return structuredClone(hosts);
      },
    },
    providers: {
      async catalog() {
        record("providers.catalog", {});
        return structuredClone(catalog);
      },
      async list({ hostId } = {}) {
        record("providers.list", { hostId });
        const rows = hostId === "host_off" ? [] : catalog;
        return structuredClone(
          rows.map((row) => ({
            id: row.id,
            displayName: row.displayName,
            available: true,
            enabled: true,
          })),
        );
      },
      async models({ hostId, providerId }) {
        record("providers.models", { hostId, providerId });
        const entry = models[providerId];
        if (entry === undefined || hostId === "host_off") {
          return { models: [], providers: [], modelLoadError: null };
        }
        return {
          modelLoadError: null,
          permissionCeiling: "auto",
          providers: [
            {
              id: providerId,
              displayName: providerId,
              reasoningLevels: entry.levels.map((id) => ({ id, label: id })),
            },
          ],
          models: entry.rows.map((row) => ({
            ...row,
            supportedReasoningEfforts: row.supportedReasoningEfforts.map(
              (reasoningEffort) => ({
                reasoningEffort,
                description: reasoningEffort,
              }),
            ),
          })),
          selectedOnlyModels: [],
        };
      },
    },
    plugins: {
      async callRpc({ pluginId, method, input, outputSchema }) {
        record("plugins.callRpc", { pluginId, method, input });
        if (typeof outputSchema?.parse !== "function") {
          throw new TypeError("outputSchema.parse is not a function");
        }
        let result;
        if (pluginId === "profiles" && method === "listProjects") {
          result = { projects: structuredClone(profiles) };
        } else if (pluginId === "profiles" && method === "profilePolicy") {
          const policy = policies.get(input?.profile);
          if (policy === undefined) {
            const error = new Error(`No profile named "${input?.profile}"`);
            error.code = "not_found";
            throw error;
          }
          result = structuredClone(policy);
        } else {
          throw new Error(`unexpected rpc ${pluginId}/${method}`);
        }
        parseCalls += 1;
        return outputSchema.parse(result);
      },
    },
    threads: {
      async spawn(args) {
        record("threads.spawn", args);
        threadCounter += 1;
        const project = projects.find((row) => row.id === args.projectId);
        const source = project.sources[0];
        const thread = {
          id: `thr_${threadCounter}`,
          title: args.title ?? null,
          titleFallback: null,
          projectId: args.projectId,
          providerId: args.providerId,
          status: "starting",
          visibility: args.visibility ?? "visible",
          originPluginId: PLUGIN_ID,
          environmentHostId: source.hostId,
          createdAt: Date.now(),
          updatedAt: Date.now(),
        };
        threads.set(thread.id, thread);
        events.set(thread.id, []);
        return structuredClone(thread);
      },
      async get({ threadId }) {
        record("threads.get", { threadId });
        const thread = threads.get(threadId);
        if (thread === undefined) throw new Error("not found");
        return structuredClone(thread);
      },
      async list(args = {}) {
        record("threads.list", args);
        let rows = [...threads.values()];
        if (Array.isArray(args.threadIds)) {
          rows = rows.filter((row) => args.threadIds.includes(row.id));
        }
        if (args.originPluginId !== undefined) {
          rows = rows.filter(
            (row) => row.originPluginId === args.originPluginId,
          );
        }
        rows.sort((a, b) => b.updatedAt - a.updatedAt);
        const offset = args.offset ?? 0;
        const limit = args.limit ?? 100;
        return structuredClone(rows.slice(offset, offset + limit));
      },
      async send(args) {
        record("threads.send", args);
        if (!threads.has(args.threadId)) throw new Error("not found");
        if (args.compactFirst === true && args.mode === "steer") {
          throw new Error("compactFirst cannot be combined with mode steer");
        }
        requestCounter += 1;
        pushEvent(args.threadId, "client/turn/requested", {
          requestId: `req_${requestCounter}`,
          target: { kind: "new-turn" },
        });
        setThreadStatus(args.threadId, "active");
        return { ok: true, delivery: "sent" };
      },
      async context({ threadId }) {
        record("threads.context", { threadId });
        return { usage: structuredClone(contextUsage.get(threadId) ?? null) };
      },
      async compact({ threadId }) {
        record("threads.compact", { threadId });
        const thread = threads.get(threadId);
        if (thread === undefined) throw new Error("not found");
        if (thread.status !== "idle" && thread.status !== "error") {
          const error = new Error(
            "Context can only be compacted while the thread is idle or errored",
          );
          error.code = "invalid_request";
          throw error;
        }
        setThreadStatus(threadId, "active");
        return { ok: true };
      },
      async output({ threadId }) {
        record("threads.output", { threadId });
        const list = events.get(threadId) ?? [];
        let text = null;
        for (const row of list) {
          if (
            row.type === "item/completed" &&
            row.data?.item?.type === "agentMessage"
          ) {
            text = row.data.item.text;
          }
        }
        return { output: text };
      },
      async eventsList(args) {
        record("threads.events.list", args);
        let rows = (events.get(args.threadId) ?? []).slice();
        if (args.afterSeq !== undefined) {
          rows = rows.filter((row) => row.seq > Number(args.afterSeq));
        }
        if (args.beforeSeq !== undefined) {
          rows = rows.filter((row) => row.seq < Number(args.beforeSeq));
        }
        if (Array.isArray(args.types)) {
          rows = rows.filter((row) => args.types.includes(row.type));
        }
        if (args.order === "desc") rows.reverse();
        if (args.limit !== undefined) rows = rows.slice(0, Number(args.limit));
        return structuredClone(rows);
      },
      events: {
        async list(args) {
          return sdk.threads.eventsList(args);
        },
      },
      interactions: {
        async list({ threadId }) {
          record("threads.interactions.list", { threadId });
          return structuredClone(pending.get(threadId) ?? []);
        },
      },
    },
  };

  return {
    sdk,
    projects,
    profiles,
    models,
    calls,
    threads,
    events,
    pending,
    contextUsage,
    models,
    policies,
    pushEvent,
    setThreadStatus,
    parseCount() {
      return parseCalls;
    },
    countCalls(path) {
      return calls.filter((call) => call.path === path).length;
    },
    callsTo(path) {
      return calls.filter((call) => call.path === path);
    },
  };
}

async function makePlugin({ settings = {}, world = makeWorld() } = {}) {
  const routes = [];
  const needsConfiguration = [];
  const schedules = [];
  const kv = fakeKv();
  let descriptors = {};
  const effective = {
    hmacSecret: SECRET,
    workerLimit: 2,
    permissionMode: "auto",
    ...settings,
  };
  const bb = {
    pluginId: PLUGIN_ID,
    log: { debug() {}, info() {}, warn() {}, error() {} },
    settings: {
      define(declared) {
        descriptors = declared;
        return {
          async get() {
            return { ...effective };
          },
        };
      },
    },
    storage: { kv },
    status: {
      needsConfiguration(message) {
        needsConfiguration.push(message);
      },
    },
    http: {
      route(method, path, handler, options) {
        routes.push({ method, path, handler, options });
      },
    },
    background: {
      schedule(name, cron, fn) {
        schedules.push({ name, cron, fn });
      },
    },
    sdk: world.sdk,
  };
  await plugin(bb);
  assert.equal(routes.length, 1);
  return {
    routes,
    route: routes[0],
    kv,
    world,
    needsConfiguration,
    schedules,
    descriptors,
    settings: effective,
  };
}

function makeContext(body, headers = {}) {
  const map = new Map(
    Object.entries(headers).map(([key, value]) => [
      key.toLowerCase(),
      String(value),
    ]),
  );
  return {
    req: {
      async text() {
        return body;
      },
      header(name) {
        return map.get(name.toLowerCase());
      },
    },
    json(value, status = 200) {
      return { status, body: value };
    },
  };
}

async function callRoute(
  route,
  payload,
  { secret = SECRET, timestamp, nowMs = Date.now(), headers = {}, raw } = {},
) {
  const body = raw ?? JSON.stringify(payload);
  const ts =
    timestamp === undefined ? String(Math.floor(nowMs / 1000)) : timestamp;
  const signature = secret === null ? undefined : sign(secret, ts, body);
  return route.handler(
    makeContext(body, {
      "content-type": "application/json",
      "x-bb-dispatch-timestamp": ts,
      ...(signature === undefined
        ? {}
        : { "x-bb-dispatch-signature": signature }),
      ...headers,
    }),
  );
}

function targetParams(overrides = {}) {
  return {
    profile: "work",
    projectId: "proj_alpha",
    providerId: "codex",
    model: "gpt-5.2-codex",
    reasoningLevel: "medium",
    ...overrides,
  };
}

function spawnParams(overrides = {}) {
  return {
    ...targetParams(),
    title: "Fix flaky test",
    prompt: "Find and fix the flaky test.",
    idempotencyKey: "spawn-1",
    ...overrides,
  };
}

test("route is POST /rpc with token auth", async () => {
  const { route } = await makePlugin();
  assert.equal(route.method, "POST");
  assert.equal(route.path, "/rpc");
  assert.equal(route.options.auth, "token");
});

test("HMAC: valid signature reaches the dispatcher", async () => {
  const { route } = await makePlugin();
  const response = await callRoute(route, { method: "targets", params: {} });
  assert.equal(response.status, 200);
  assert.equal(response.body.ok, true);
  assert.equal(response.body.result.projects.length, 3);
});

test("HMAC: wrong signature and stale timestamp are rejected", async () => {
  const { route } = await makePlugin();
  const payload = { method: "targets", params: {} };
  const body = JSON.stringify(payload);
  const ts = String(Math.floor(Date.now() / 1000));

  const wrong = await route.handler(
    makeContext(body, {
      "content-type": "application/json",
      "x-bb-dispatch-timestamp": ts,
      "x-bb-dispatch-signature": "0".repeat(64),
    }),
  );
  assert.equal(wrong.status, 401);
  assert.equal(wrong.body.code, "invalid_signature");

  const stale = await callRoute(route, payload, {
    nowMs: Date.now(),
    timestamp: String(Math.floor(Date.now() / 1000) - 120),
  });
  assert.equal(stale.status, 401);
  assert.equal(stale.body.code, "stale_timestamp");

  const missing = await route.handler(
    makeContext(body, { "content-type": "application/json" }),
  );
  assert.equal(missing.status, 401);
  assert.equal(missing.body.code, "invalid_timestamp");
});

test("HMAC: unconfigured secret refuses the request", async () => {
  const { route, needsConfiguration } = await makePlugin({
    settings: { hmacSecret: "" },
  });
  assert.equal(needsConfiguration.length, 1);
  const response = await callRoute(route, { method: "targets", params: {} });
  assert.equal(response.status, 503);
  assert.equal(response.body.code, "not_configured");
});

test("JSON content type is required", async () => {
  const { route } = await makePlugin();
  const body = JSON.stringify({ method: "targets", params: {} });
  const ts = String(Math.floor(Date.now() / 1000));
  const response = await route.handler(
    makeContext(body, {
      "x-bb-dispatch-timestamp": ts,
      "x-bb-dispatch-signature": sign(SECRET, ts, body),
    }),
  );
  assert.equal(response.status, 415);
  assert.equal(response.body.code, "unsupported_media_type");
});

test("body limit is enforced before parsing", async () => {
  const { route } = await makePlugin();
  const response = await callRoute(route, null, {
    raw: JSON.stringify({ method: "targets", params: {}, pad: "x".repeat(20000) }),
    headers: { "content-length": "20000" },
  });
  assert.equal(response.status, 413);
  assert.equal(response.body.code, "body_too_large");
});

test("schema: unknown method, bad JSON and extra fields are refused", async () => {
  const { route } = await makePlugin();
  const unknown = await callRoute(route, { method: "delete_everything", params: {} });
  assert.equal(unknown.status, 400);
  assert.equal(unknown.body.code, "unknown_method");

  const badJson = await callRoute(route, null, { raw: "{" });
  assert.equal(badJson.status, 400);
  assert.equal(badJson.body.code, "invalid_json");

  const extra = await callRoute(route, {
    method: "send",
    params: {
      threadId: "thr_1",
      text: "hi",
      idempotencyKey: "k1",
      terminal: "rm -rf /",
    },
  });
  assert.equal(extra.status, 400);
  assert.equal(extra.body.code, "invalid_request");
});

test("targets reports profile projects, machines and provider models", async () => {
  const { route } = await makePlugin();
  const response = await callRoute(route, { method: "targets", params: {} });
  assert.equal(response.status, 200);
  const alpha = response.body.result.projects.find(
    (row) => row.projectId === "proj_alpha",
  );
  assert.equal(alpha.profile, "work");
  assert.equal(alpha.machine.name, "Mac");
  assert.equal(alpha.machine.online, true);
  const codex = alpha.providers.find((row) => row.providerId === "codex");
  assert.deepEqual(codex.models[0].reasoningLevels, ["low", "medium", "high"]);
  const gamma = response.body.result.projects.find(
    (row) => row.projectId === "proj_gamma",
  );
  assert.equal(gamma.machine.online, false);
  assert.deepEqual(gamma.providers, []);
});

test("validate_spawn accepts a known target", async () => {
  const { route } = await makePlugin();
  const response = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams(),
  });
  assert.equal(response.status, 200);
  assert.equal(response.body.ok, true);
  assert.equal(response.body.result.machine.hostId, "host_mac");
  assert.equal(response.body.result.activeThreads, 0);
});

test("validate_spawn refuses a foreign profile and a disallowed provider", async () => {
  const world = makeWorld();
  world.policies.set("work", { providers: ["codex"], machines: null });
  const { route } = await makePlugin({ world });
  const foreign = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams({ projectId: "proj_beta" }),
  });
  assert.equal(foreign.body.ok, false);
  assert.equal(foreign.body.code, "profile_mismatch");

  const provider = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams({
      providerId: "opencode",
      model: "opencode-go/deepseek-v4.1-flash",
      reasoningLevel: "low",
    }),
  });
  assert.equal(provider.body.ok, false);
  assert.equal(provider.body.code, "provider_not_allowed");
});

test("validate_spawn enforces the profile machine allowlist", async () => {
  const world = makeWorld();
  world.policies.set("work", {
    providers: null,
    machines: ["host_other"],
  });
  const { route } = await makePlugin({ world });

  const refused = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams(),
  });
  assert.equal(refused.body.ok, false);
  assert.equal(refused.body.code, "machine_not_allowed");
  assert.match(refused.body.speech, /не разрешена профилю/u);

  world.policies.set("work", { providers: null, machines: ["host_mac"] });
  const allowed = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams(),
  });
  assert.equal(allowed.body.ok, true);
  assert.equal(allowed.body.result.machine.hostId, "host_mac");

  world.policies.set("work", { providers: null, machines: null });
  const unrestricted = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams({ projectId: "proj_gamma" }),
  });
  assert.equal(unrestricted.body.code, "machine_offline");
});

test("a profile missing from the profiles plugin is refused", async () => {
  const world = makeWorld();
  world.policies.delete("work");
  const { route } = await makePlugin({ world });

  const response = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams(),
  });
  assert.equal(response.body.ok, false);
  assert.equal(response.body.code, "profile_not_found");
  assert.match(response.body.speech, /Профиль «work» не найден/u);
});

test("targets reports the profile policy and uses it for providers", async () => {
  const world = makeWorld();
  world.policies.set("work", {
    providers: ["codex"],
    machines: ["host_mac"],
  });
  const { route, world: used } = await makePlugin({ world });

  const response = await callRoute(route, { method: "targets", params: {} });
  assert.equal(response.status, 200);
  const alpha = response.body.result.projects.find(
    (row) => row.projectId === "proj_alpha",
  );
  assert.deepEqual(alpha.policy, {
    providers: ["codex"],
    machines: ["host_mac"],
  });
  assert.deepEqual(
    alpha.providers.map((row) => row.providerId),
    ["codex"],
  );
  const beta = response.body.result.projects.find(
    (row) => row.projectId === "proj_beta",
  );
  assert.deepEqual(beta.policy, { providers: null, machines: null });
  assert.equal(response.body.result.profileProvidersConfigured, undefined);
  assert.equal(used.parseCount(), 3);
});

test("validate_spawn refuses unknown model, unsupported reasoning and offline machine", async () => {
  const { route } = await makePlugin();
  const model = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams({ model: "nope" }),
  });
  assert.equal(model.body.code, "model_not_found");

  const reasoning = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams({ reasoningLevel: "xhigh" }),
  });
  assert.equal(reasoning.body.code, "reasoning_not_supported");

  const offline = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams({ projectId: "proj_gamma" }),
  });
  assert.equal(offline.body.code, "machine_offline");
});

test("spawn creates a visible attributed thread and is idempotent", async () => {
  const { route, world } = await makePlugin();
  const first = await callRoute(route, { method: "spawn", params: spawnParams() });
  assert.equal(first.status, 200);
  assert.equal(first.body.ok, true);
  assert.equal(first.body.result.threadId, "thr_1");
  assert.equal(world.countCalls("threads.spawn"), 1);

  const call = world.callsTo("threads.spawn")[0].args;
  assert.equal(call.title, "Fix flaky test");
  assert.equal(call.visibility, "visible");
  assert.equal(call.permissionMode, "auto");
  assert.match(call.prompt, /🔊 <1–2 фразы для озвучивания по-русски>/u);
  assert.match(
    call.prompt,
    /Если ждёшь ответа владельца, 🔊-строка заканчивается вопросом со знаком «\?»/u,
  );
  assert.deepEqual(call.environment, { type: "project-default" });
  assert.equal(call.pluginMetadata.idempotencyKey, "spawn-1");
  assert.equal(call.pluginMetadata.profile, "work");

  const repeat = await callRoute(route, {
    method: "spawn",
    params: spawnParams(),
  });
  assert.equal(repeat.body.result.threadId, "thr_1");
  assert.equal(repeat.body.result.idempotent, true);
  assert.equal(world.countCalls("threads.spawn"), 1);

  const conflict = await callRoute(route, {
    method: "spawn",
    params: spawnParams({ title: "Another title" }),
  });
  assert.equal(conflict.body.ok, false);
  assert.equal(conflict.body.code, "idempotency_conflict");
});

test("permissionMode is explicit, defaults to auto and refuses full", async () => {
  const { route, world, descriptors } = await makePlugin();
  await callRoute(route, { method: "spawn", params: spawnParams() });
  assert.equal(
    world.callsTo("threads.spawn")[0].args.permissionMode,
    "auto",
  );

  const validate =
    descriptors.permissionMode.experimental_schema["~standard"].validate;
  assert.deepEqual(validate("auto"), { value: "auto" });
  assert.deepEqual(validate("accept-edits"), { value: "accept-edits" });
  assert.equal(validate("full").issues.length, 1);
  assert.deepEqual(descriptors.permissionMode.options, [
    "auto",
    "accept-edits",
  ]);

  const custom = await makePlugin({
    settings: { permissionMode: "accept-edits" },
  });
  await callRoute(custom.route, {
    method: "spawn",
    params: spawnParams(),
  });
  assert.equal(
    custom.world.callsTo("threads.spawn")[0].args.permissionMode,
    "accept-edits",
  );

  const full = await makePlugin({ settings: { permissionMode: "full" } });
  const refused = await callRoute(full.route, {
    method: "spawn",
    params: spawnParams(),
  });
  assert.equal(refused.body.ok, false);
  assert.equal(refused.body.code, "bad_settings");
  assert.equal(full.world.countCalls("threads.spawn"), 0);
});

test("concurrent spawn with one key creates exactly one thread", async () => {
  const { route, world } = await makePlugin();
  const spawn = world.sdk.threads.spawn;
  world.sdk.threads.spawn = async (args) => {
    await new Promise((resolve) => setTimeout(resolve, 20));
    return spawn(args);
  };
  const [first, second] = await Promise.all([
    callRoute(route, { method: "spawn", params: spawnParams() }),
    callRoute(route, { method: "spawn", params: spawnParams() }),
  ]);
  assert.equal(first.body.ok, true);
  assert.equal(second.body.ok, true);
  assert.equal(first.body.result.threadId, second.body.result.threadId);
  assert.equal(world.countCalls("threads.spawn"), 1);
});

test("spawn enforces the concurrent thread limit", async () => {
  const { route } = await makePlugin();
  await callRoute(route, {
    method: "spawn",
    params: spawnParams({ idempotencyKey: "spawn-1", title: "One" }),
  });
  await callRoute(route, {
    method: "spawn",
    params: spawnParams({ idempotencyKey: "spawn-2", title: "Two" }),
  });
  const third = await callRoute(route, {
    method: "spawn",
    params: spawnParams({ idempotencyKey: "spawn-3", title: "Three" }),
  });
  assert.equal(third.body.ok, false);
  assert.equal(third.body.code, "thread_limit");
});

test("send writes only to threads the plugin created", async () => {
  const { route, world } = await makePlugin();
  world.threads.set("thr_foreign", {
    id: "thr_foreign",
    title: "Foreign",
    projectId: "proj_alpha",
    status: "idle",
    originPluginId: null,
    environmentHostId: "host_mac",
    createdAt: Date.now(),
    updatedAt: Date.now(),
  });
  const foreign = await callRoute(route, {
    method: "send",
    params: { threadId: "thr_foreign", text: "hi", idempotencyKey: "s0" },
  });
  assert.equal(foreign.body.ok, false);
  assert.equal(foreign.body.code, "thread_not_allowed");

  const dispatcher = await callRoute(route, {
    method: "send",
    params: { threadId: "thr_dispatcher", text: "hi", idempotencyKey: "s1" },
  });
  assert.equal(dispatcher.body.code, "thread_not_found");

  world.threads.set("thr_dispatcher", {
    id: "thr_dispatcher",
    title: "Dispatcher",
    projectId: "proj_alpha",
    status: "idle",
    originPluginId: PLUGIN_ID,
    environmentHostId: "host_mac",
    createdAt: Date.now(),
    updatedAt: Date.now(),
  });
  const ok = await callRoute(route, {
    method: "send",
    params: { threadId: "thr_dispatcher", text: "hi", idempotencyKey: "s2" },
  });
  assert.equal(ok.body.ok, true);
  assert.equal(ok.body.result.threadId, "thr_dispatcher");
  assert.equal(typeof ok.body.result.afterSeq, "number");
  assert.equal(typeof ok.body.result.requestSeq, "number");
  assert.equal(world.countCalls("threads.send"), 1);

  const repeat = await callRoute(route, {
    method: "send",
    params: { threadId: "thr_dispatcher", text: "hi", idempotencyKey: "s2" },
  });
  assert.equal(repeat.body.result.idempotent, true);
  assert.equal(world.countCalls("threads.send"), 1);
});

test("turn_result correlates the request after afterSeq, not the previous answer", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, {
    method: "spawn",
    params: spawnParams(),
  });
  const threadId = spawned.body.result.threadId;

  const first = await callRoute(route, {
    method: "send",
    params: { threadId, text: "first", idempotencyKey: "send-1" },
  });
  const afterFirst = first.body.result.afterSeq;
  const requestOne = first.body.result.requestSeq;
  world.pushEvent(threadId, "item/completed", {
    item: { type: "agentMessage", text: "Первый ответ.\n🔊 Первый." },
  });
  const completeOne = world.pushEvent(threadId, "turn/completed", {
    status: "completed",
  });
  world.setThreadStatus(threadId, "idle");

  const firstResult = await callRoute(route, {
    method: "turn_result",
    params: { threadId, afterSeq: afterFirst },
  });
  assert.equal(firstResult.body.ok, true);
  assert.equal(firstResult.body.result.status, "idle");
  assert.equal(firstResult.body.result.spoken, "Первый.");
  assert.equal(firstResult.body.result.requestSeq, requestOne);
  assert.equal(firstResult.body.result.completedSeq, completeOne.seq);

  const second = await callRoute(route, {
    method: "send",
    params: { threadId, text: "second", idempotencyKey: "send-2" },
  });
  const afterSecond = completeOne.seq;
  const requestTwo = second.body.result.requestSeq;
  world.pushEvent(threadId, "item/completed", {
    item: { type: "agentMessage", text: "Второй ответ.\n🔊 Второй." },
  });
  const completeTwo = world.pushEvent(threadId, "turn/completed", {
    status: "completed",
  });
  world.setThreadStatus(threadId, "idle");

  const secondResult = await callRoute(route, {
    method: "turn_result",
    params: { threadId, afterSeq: afterSecond },
  });
  assert.equal(secondResult.body.result.spoken, "Второй.");
  assert.equal(secondResult.body.result.requestSeq, requestTwo);
  assert.equal(secondResult.body.result.completedSeq, completeTwo.seq);
});

test("turn_result reports running, waiting_input and failed", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, {
    method: "spawn",
    params: spawnParams(),
  });
  const threadId = spawned.body.result.threadId;
  const sent = await callRoute(route, {
    method: "send",
    params: { threadId, text: "work", idempotencyKey: "send-1" },
  });
  const afterSeq = sent.body.result.afterSeq;

  const running = await callRoute(route, {
    method: "turn_result",
    params: { threadId, afterSeq },
  });
  assert.equal(running.body.result.status, "running");

  world.pending.set(threadId, [{ id: "int_1", status: "pending" }]);
  const waiting = await callRoute(route, {
    method: "turn_result",
    params: { threadId, afterSeq },
  });
  assert.equal(waiting.body.result.status, "waiting_input");

  world.pending.delete(threadId);
  world.pushEvent(threadId, "turn/completed", {
    status: "failed",
    error: { message: "provider exploded" },
  });
  world.setThreadStatus(threadId, "error");
  const failed = await callRoute(route, {
    method: "turn_result",
    params: { threadId, afterSeq },
  });
  assert.equal(failed.body.result.status, "failed");
  assert.match(failed.body.result.speech, /provider exploded/u);
});

test("turn_result falls back to plain text when no 🔊 line exists", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, {
    method: "spawn",
    params: spawnParams(),
  });
  const threadId = spawned.body.result.threadId;
  const sent = await callRoute(route, {
    method: "send",
    params: { threadId, text: "work", idempotencyKey: "send-1" },
  });
  world.pushEvent(threadId, "item/completed", {
    item: {
      type: "agentMessage",
      text: "## Итог\n\n**Готово**: тесты зелёные.",
    },
  });
  world.pushEvent(threadId, "turn/completed", { status: "completed" });
  world.setThreadStatus(threadId, "idle");

  const result = await callRoute(route, {
    method: "turn_result",
    params: { threadId, afterSeq: sent.body.result.afterSeq },
  });
  assert.equal(result.body.result.spoken, null);
  assert.equal(result.body.result.text, "Итог Готово: тесты зелёные.");
  assert.equal(result.body.result.speech, "Готово.");
});

test("send returns requestSeq null when the turn has not started yet", async () => {
  const world = makeWorld();
  const kv = fakeKv();
  const settings = {
    hmacSecret: SECRET,
    workerLimit: 2,
  };
  const dispatcher = createDispatcher({
    getSdk: () => world.sdk,
    kv,
    pluginId: PLUGIN_ID,
    getSettings: async () => settings,
    sendWaitMs: 0,
  });
  world.threads.set("thr_dispatcher", {
    id: "thr_dispatcher",
    title: "Dispatcher",
    projectId: "proj_alpha",
    status: "idle",
    originPluginId: PLUGIN_ID,
    createdAt: Date.now(),
    updatedAt: Date.now(),
  });
  world.sdk.threads.send = async (args) => {
    world.calls.push({ path: "threads.send", args });
    return { ok: true, delivery: "queued" };
  };
  const result = await dispatcher.call("send", {
    threadId: "thr_dispatcher",
    text: "queued",
    idempotencyKey: "q1",
  });
  assert.equal(result.requestSeq, null);
  assert.equal(result.requestId, null);
  assert.equal(result.delivery, "queued");
});

test("status includes running threads with profiles and machine", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, {
    method: "spawn",
    params: spawnParams(),
  });
  const threadId = spawned.body.result.threadId;
  world.pushEvent(threadId, "turn/started", {});
  const response = await callRoute(route, {
    method: "status",
    params: { limit: 5 },
  });
  assert.equal(response.status, 200);
  const row = response.body.result.threads.find(
    (item) => item.threadId === threadId,
  );
  assert.equal(row.profile, "work");
  assert.equal(row.machine.name, "Mac");
  assert.equal(row.projectName, "Alpha");
  assert.equal(row.status, "starting");
  assert.equal(typeof row.runtimeSeconds, "number");
});

test("status filters by profile before the limit and keeps busy and recent threads", async () => {
  const { route, world } = await makePlugin();
  const at = Date.now();
  const add = (id, projectId, status, updatedAt, extra = {}) =>
    world.threads.set(id, {
      id,
      title: id,
      projectId,
      status,
      originPluginId: null,
      environmentHostId: "host_mac",
      createdAt: updatedAt,
      updatedAt,
      ...extra,
    });
  for (let index = 0; index < 5; index += 1) {
    add(`thr_work_${index}`, "proj_alpha", "idle", at - index);
  }
  add("thr_running", "proj_beta", "active", at - 9 * 3_600_000);
  add("thr_waiting", "proj_beta", "idle", at - 8 * 3_600_000, {
    hasPendingInteraction: true,
  });
  add("thr_recent", "proj_beta", "idle", at - 60_000);
  add("thr_old", "proj_beta", "idle", at - 30 * 3_600_000);
  add("thr_archived", "proj_beta", "idle", at, { archivedAt: at });
  const response = await callRoute(route, {
    method: "status",
    params: { limit: 3, profile: "personal", recentHours: 24 },
  });
  assert.equal(response.status, 200);
  const rows = response.body.result.threads;
  assert.deepEqual(
    rows.map((row) => row.threadId),
    ["thr_waiting", "thr_running", "thr_recent"],
  );
  assert.equal(rows.find((row) => row.threadId === "thr_waiting").status, "waiting");
  assert.ok(rows.every((row) => row.profile === "personal"));
  assert.equal(rows.find((row) => row.projectName === "Beta").projectName, "Beta");
});

function addDispatcherThread(world, status = "idle") {
  world.threads.set("thr_dispatcher", {
    id: "thr_dispatcher",
    title: "Dispatcher",
    projectId: "proj_alpha",
    status,
    originPluginId: PLUGIN_ID,
    environmentHostId: "host_mac",
    createdAt: Date.now(),
    updatedAt: Date.now(),
  });
}

function makeCompactionDispatcher({ world, settings = {}, nowRef, delay }) {
  const kv = fakeKv();
  const dispatcher = createDispatcher({
    getSdk: () => world.sdk,
    kv,
    pluginId: PLUGIN_ID,
    getSettings: async () => ({
      hmacSecret: SECRET,
      workerLimit: 2,
      permissionMode: "auto",
      ...settings,
    }),
    now: () => nowRef.value,
    ...(delay === undefined ? {} : { delay }),
    sendWaitMs: 0,
  });
  return { dispatcher, kv };
}

async function idleSend(dispatcher, world, text, key) {
  world.setThreadStatus("thr_dispatcher", "idle");
  return dispatcher.call("send", {
    threadId: "thr_dispatcher",
    text,
    idempotencyKey: key,
  });
}

test("send compacts after compactAfterTurns idle sends, never with steer", async () => {
  const world = makeWorld();
  addDispatcherThread(world, "idle");
  const nowRef = { value: new Date(2026, 10, 3, 12, 0, 0).getTime() };
  const { dispatcher, kv } = makeCompactionDispatcher({
    world,
    settings: {
      compactAfterTurns: 2,
      dispatcherReminder: "ROLE REMINDER",
    },
    nowRef,
  });

  const first = await idleSend(dispatcher, world, "one", "t-1");
  const second = await idleSend(dispatcher, world, "two", "t-2");
  assert.equal(first.compactFirst, false);
  assert.equal(second.compactFirst, false);
  const before = await kv.get("compact:thr_dispatcher");
  assert.equal(before.turns, 2);

  const third = await idleSend(dispatcher, world, "three", "t-3");
  assert.equal(third.compactFirst, true);
  assert.equal(third.compactTrigger, "turns");
  const compactCall = world.callsTo("threads.send")[2].args;
  assert.equal(compactCall.compactFirst, true);
  assert.notEqual(compactCall.mode, "steer");
  assert.equal(compactCall.mode, "auto");
  assert.match(compactCall.input[0].text, /three\n\nROLE REMINDER$/u);

  const after = await kv.get("compact:thr_dispatcher");
  assert.equal(after.turns, 0);
  assert.equal(after.lastCompactionStatus, "requested");
  assert.equal(after.lastCompactionReason, "turns");

  for (const call of world.callsTo("threads.send")) {
    assert.notEqual(call.args.mode, "steer");
  }
});

test("a busy thread is sent without compaction and keeps the turn count", async () => {
  const world = makeWorld();
  addDispatcherThread(world, "active");
  const nowRef = { value: new Date(2026, 10, 3, 12, 0, 0).getTime() };
  const { dispatcher, kv } = makeCompactionDispatcher({
    world,
    settings: { compactAfterTurns: 1 },
    nowRef,
  });

  const busy = await dispatcher.call("send", {
    threadId: "thr_dispatcher",
    text: "busy",
    idempotencyKey: "b-1",
  });
  assert.equal(busy.compactFirst, false);
  assert.equal(world.callsTo("threads.send")[0].args.compactFirst, undefined);
  const busyState = await kv.get("compact:thr_dispatcher");
  assert.equal(busyState.turns, 1);

  const next = await idleSend(dispatcher, world, "idle again", "b-2");
  assert.equal(next.compactFirst, true);
  assert.equal(world.callsTo("threads.send")[1].args.compactFirst, true);
});

test("context usage takes priority over the turn counter", async () => {
  const world = makeWorld();
  addDispatcherThread(world, "idle");
  world.contextUsage.set("thr_dispatcher", {
    usedTokens: 75000,
    modelContextWindow: 100000,
    estimated: false,
  });
  const nowRef = { value: new Date(2026, 10, 3, 12, 0, 0).getTime() };
  const { dispatcher } = makeCompactionDispatcher({
    world,
    settings: {
      compactAfterTurns: 30,
      compactAtContextPercent: 70,
      dispatcherReminder: "",
    },
    nowRef,
  });

  const first = await idleSend(dispatcher, world, "high usage", "c-1");
  assert.equal(first.compactFirst, true);
  assert.equal(first.compactTrigger, "context");
  assert.equal(world.callsTo("threads.send")[0].args.compactFirst, true);
});

test("usage below the context threshold falls back to the turn counter", async () => {
  const world = makeWorld();
  addDispatcherThread(world, "idle");
  world.contextUsage.set("thr_dispatcher", {
    usedTokens: 20000,
    modelContextWindow: 100000,
    estimated: false,
  });
  const nowRef = { value: new Date(2026, 10, 3, 12, 0, 0).getTime() };
  const { dispatcher } = makeCompactionDispatcher({
    world,
    settings: {
      compactAfterTurns: 1,
      compactAtContextPercent: 70,
      dispatcherReminder: "",
    },
    nowRef,
  });

  const below = await idleSend(dispatcher, world, "below usage", "c-2");
  assert.equal(below.compactFirst, false);

  world.contextUsage.delete("thr_dispatcher");
  const fallback = await idleSend(dispatcher, world, "no usage", "c-3");
  assert.equal(fallback.compactFirst, true);
  assert.equal(fallback.compactTrigger, "turns");
});

test("status reports compaction state and settings", async () => {
  const { route, world } = await makePlugin({
    settings: {
      compactAfterTurns: 12,
      compactAtContextPercent: 65,
    },
  });
  addDispatcherThread(world, "idle");
  const sent = await callRoute(route, {
    method: "send",
    params: { threadId: "thr_dispatcher", text: "hi", idempotencyKey: "st-1" },
  });
  assert.equal(sent.body.ok, true);

  const response = await callRoute(route, {
    method: "status",
    params: { limit: 5 },
  });
  assert.equal(response.status, 200);
  assert.deepEqual(response.body.result.compaction, {
    afterTurns: 12,
    atContextPercent: 65,
  });
  const row = response.body.result.threads.find(
    (item) => item.threadId === "thr_dispatcher",
  );
  assert.equal(row.compact.turnsSinceCompaction, 1);
  assert.equal(row.compact.lastCompactionAt, null);
  assert.equal(row.compact.lastCompactionStatus, null);
  assert.equal(row.compact.pendingReminder, false);
  assert.equal(row.compact.compactionPending, false);
});

function pushTurn(world, threadId, initiator, spoken, text) {
  let counter = (pushTurn.counters ??= new Map());
  const next = (counter.get(threadId) ?? 0) + 1;
  counter.set(threadId, next);
  const request = world.pushEvent(threadId, "client/turn/requested", {
    requestId: `req_updates_${next}`,
    target: { kind: "new-turn" },
    initiator,
  });
  if (text !== undefined) {
    world.pushEvent(threadId, "item/completed", {
      item: { type: "agentMessage", text },
    });
  } else if (spoken !== null) {
    world.pushEvent(threadId, "item/completed", {
      item: { type: "agentMessage", text: `Ответ.\n🔊 ${spoken}` },
    });
  } else {
    world.pushEvent(threadId, "item/completed", {
      item: { type: "agentMessage", text: "Ответ без озвучки." },
    });
  }
  const completion = world.pushEvent(threadId, "turn/completed", {
    status: "completed",
  });
  return { request, completion };
}

const WORK_CLIENT_SECRET = "w".repeat(40);
const PERSONAL_CLIENT_SECRET = "p".repeat(40);
const CLIENTS = JSON.stringify({
  "agent-work": { secret: WORK_CLIENT_SECRET, profiles: ["work"] },
  "agent-personal": { secret: PERSONAL_CLIENT_SECRET, profiles: ["personal"] },
});

function asClient(route, client, secret, payload) {
  return callRoute(route, payload, {
    secret,
    headers: { "x-bb-dispatch-client": client },
  });
}

test("clients: settings are validated strictly", async () => {
  assert.equal(parseClients("").issues.length, 0);
  assert.notEqual(parseClients("[").issues.length, 0);
  assert.notEqual(parseClients('{"Bad Id":{}}').issues.length, 0);
  assert.notEqual(
    parseClients(JSON.stringify({ a: { secret: "short", profiles: ["work"] } })).issues.length,
    0,
  );
  assert.notEqual(
    parseClients(JSON.stringify({ a: { secret: WORK_CLIENT_SECRET, profiles: [] } })).issues.length,
    0,
  );
  assert.notEqual(
    parseClients(
      JSON.stringify({ a: { secret: WORK_CLIENT_SECRET, profiles: ["work"], machines: [] } }),
    ).issues.length,
    0,
  );
  const { clients, issues } = parseClients(CLIENTS);
  assert.deepEqual(issues, []);
  assert.deepEqual([...clients.get("agent-work").profiles], ["work"]);
  const { descriptors } = await makePlugin();
  assert.equal(descriptors.clients.secret, true);
});

test("clients: each client signs with its own secret", async () => {
  const { route } = await makePlugin({ settings: { clients: CLIENTS } });
  const payload = { method: "targets", params: {} };
  const ok = await asClient(route, "agent-work", WORK_CLIENT_SECRET, payload);
  assert.equal(ok.status, 200);
  const unknown = await asClient(route, "agent-other", WORK_CLIENT_SECRET, payload);
  assert.equal(unknown.status, 401);
  assert.equal(unknown.body.code, "unknown_client");
  const global = await asClient(route, "agent-work", SECRET, payload);
  assert.equal(global.status, 401);
  const crossed = await asClient(route, "agent-personal", WORK_CLIENT_SECRET, payload);
  assert.equal(crossed.status, 401);
});

test("clients: targets and status show only the client's profiles", async () => {
  const { route } = await makePlugin({ settings: { clients: CLIENTS } });
  const targets = await asClient(route, "agent-personal", PERSONAL_CLIENT_SECRET, {
    method: "targets",
    params: {},
  });
  assert.deepEqual(
    targets.body.result.projects.map((row) => row.projectId),
    ["proj_beta"],
  );
  const owner = await callRoute(route, { method: "spawn", params: spawnParams() });
  assert.equal(owner.body.ok, true);
  const personalStatus = await asClient(route, "agent-personal", PERSONAL_CLIENT_SECRET, {
    method: "status",
    params: {},
  });
  assert.deepEqual(personalStatus.body.result.threads, []);
  const workStatus = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "status",
    params: {},
  });
  assert.deepEqual(
    workStatus.body.result.threads.map((row) => row.threadId),
    [owner.body.result.threadId],
  );
  const foreignFilter = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "status",
    params: { profile: "personal" },
  });
  assert.equal(foreignFilter.body.code, "profile_not_allowed");
});

test("clients: spawn is limited to the client's profiles and the project's real profile", async () => {
  const { route, world } = await makePlugin({ settings: { clients: CLIENTS } });
  const foreign = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "spawn",
    params: spawnParams({ profile: "personal", projectId: "proj_beta", idempotencyKey: "c1" }),
  });
  assert.equal(foreign.body.code, "profile_not_allowed");
  const lying = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "spawn",
    params: spawnParams({ projectId: "proj_beta", idempotencyKey: "c2" }),
  });
  assert.equal(lying.body.code, "profile_mismatch");
  assert.equal(world.countCalls("threads.spawn"), 0);
  const ok = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "spawn",
    params: spawnParams({ idempotencyKey: "c3" }),
  });
  assert.equal(ok.body.ok, true);
  const [call] = world.callsTo("threads.spawn");
  assert.equal(call.args.pluginMetadata.client, "agent-work");
  assert.equal(call.args.pluginMetadata.profile, "work");
});

test("clients: send, turn_result and stop check the thread profile", async () => {
  const { route, world } = await makePlugin({ settings: { clients: CLIENTS } });
  const stopped = [];
  world.sdk.threads.stop = async ({ threadId }) => {
    stopped.push(threadId);
    return { ok: true };
  };
  const spawned = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "spawn",
    params: spawnParams({ idempotencyKey: "c4" }),
  });
  const threadId = spawned.body.result.threadId;
  for (const [method, params] of [
    ["send", { threadId, text: "hi", idempotencyKey: "c5" }],
    ["turn_result", { threadId, afterSeq: 0 }],
    ["stop", { threadId }],
  ]) {
    const refused = await asClient(route, "agent-personal", PERSONAL_CLIENT_SECRET, {
      method,
      params,
    });
    assert.equal(refused.body.code, "profile_not_allowed", method);
  }
  assert.equal(world.countCalls("threads.send"), 0);
  assert.deepEqual(stopped, []);

  world.threads.set("thr_owner", {
    id: "thr_owner",
    title: "Owner",
    projectId: "proj_alpha",
    status: "idle",
    originPluginId: null,
    environmentHostId: "host_mac",
    createdAt: Date.now(),
    updatedAt: Date.now(),
  });
  const notOwned = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "stop",
    params: { threadId: "thr_owner" },
  });
  assert.equal(notOwned.body.code, "thread_not_allowed");

  const stop = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "stop",
    params: { threadId },
  });
  assert.equal(stop.body.ok, true);
  assert.deepEqual(stopped, [threadId]);
  const send = await asClient(route, "agent-work", WORK_CLIENT_SECRET, {
    method: "send",
    params: { threadId, text: "hi", idempotencyKey: "c6" },
  });
  assert.equal(send.body.ok, true);
});

test("stop refuses when the bb SDK cannot stop threads", async () => {
  const { route } = await makePlugin();
  const spawned = await callRoute(route, { method: "spawn", params: spawnParams() });
  const response = await callRoute(route, {
    method: "stop",
    params: { threadId: spawned.body.result.threadId },
  });
  assert.equal(response.body.code, "stop_unsupported");
});

test("spawn with a machine runs only on that machine", async () => {
  const { route, world } = await makePlugin();
  const byName = await callRoute(route, {
    method: "validate_spawn",
    params: targetParams({ machine: "mac" }),
  });
  assert.equal(byName.body.ok, true);

  const elsewhere = await callRoute(route, {
    method: "spawn",
    params: spawnParams({ machine: "host_other" }),
  });
  assert.equal(elsewhere.body.code, "machine_mismatch");
  assert.equal(world.countCalls("threads.spawn"), 0);

  const offline = await callRoute(route, {
    method: "spawn",
    params: spawnParams({ projectId: "proj_gamma", machine: "host_off" }),
  });
  assert.equal(offline.body.code, "machine_offline");
  assert.equal(world.countCalls("threads.spawn"), 0);

  const started = await callRoute(route, {
    method: "spawn",
    params: spawnParams({ machine: "host_mac" }),
  });
  assert.equal(started.body.ok, true);
  assert.equal(world.countCalls("threads.spawn"), 1);
});

test("compact compacts an idle plugin thread above the threshold only", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, { method: "spawn", params: spawnParams() });
  const threadId = spawned.body.result.threadId;
  world.setThreadStatus(threadId, "active");
  const busy = await callRoute(route, {
    method: "compact",
    params: { threadId, atContextPercent: 70 },
  });
  assert.equal(busy.body.result.reason, "busy");

  world.setThreadStatus(threadId, "idle");
  world.contextUsage.set(threadId, { usedTokens: 50, modelContextWindow: 100 });
  const low = await callRoute(route, {
    method: "compact",
    params: { threadId, atContextPercent: 70 },
  });
  assert.equal(low.body.result.reason, "below_threshold");
  assert.equal(low.body.result.contextPercent, 50);
  assert.equal(world.countCalls("threads.compact"), 0);

  world.contextUsage.set(threadId, { usedTokens: 80, modelContextWindow: 100 });
  const high = await callRoute(route, {
    method: "compact",
    params: { threadId, atContextPercent: 70 },
  });
  assert.equal(high.body.result.compacted, true);
  assert.equal(world.countCalls("threads.compact"), 1);
});

test("stop with children stops running child threads of the root only", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, { method: "spawn", params: spawnParams() });
  const root = spawned.body.result.threadId;
  const stopped = [];
  world.sdk.threads.stop = async ({ threadId }) => {
    stopped.push(threadId);
  };
  const child = (id, fields) =>
    world.threads.set(id, {
      id,
      projectId: "proj_alpha",
      status: "active",
      parentThreadId: null,
      lifecycleOwnerThreadId: null,
      createdAt: 1,
      updatedAt: 1,
      ...fields,
    });
  child("thr_child", { parentThreadId: root });
  child("thr_owned", { lifecycleOwnerThreadId: root });
  child("thr_idle_child", { parentThreadId: root, status: "idle" });
  child("thr_other", {});
  const response = await callRoute(route, {
    method: "stop",
    params: { threadId: root, children: true },
  });
  assert.equal(response.body.ok, true);
  assert.deepEqual(stopped.sort(), [root, "thr_child", "thr_owned"].sort());
  assert.deepEqual(response.body.result.children.sort(), ["thr_child", "thr_owned"]);
});

test("turn_result returns the answer tail for marker parsing", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, { method: "spawn", params: spawnParams() });
  const threadId = spawned.body.result.threadId;
  const answer = `${"x".repeat(3000)}\nTRACK-ASK: Which branch?`;
  world.pushEvent(threadId, "client/turn/requested", { requestId: "r" });
  world.pushEvent(threadId, "item/completed", {
    item: { type: "agentMessage", text: answer },
  });
  world.pushEvent(threadId, "turn/completed", { status: "completed" });
  world.setThreadStatus(threadId, "idle");
  const result = await callRoute(route, {
    method: "turn_result",
    params: { threadId, afterSeq: 0 },
  });
  assert.equal(result.body.result.tail.length, 2000);
  assert.match(result.body.result.tail, /TRACK-ASK: Which branch\?$/u);
});

test("plugin registers no background schedule", async () => {
  const { schedules } = await makePlugin();
  assert.deepEqual(schedules, []);
});

test("send refuses a thread that the plugin did not create even with a legacy dispatcherThreadId setting", async () => {
  const { route, world } = await makePlugin({
    settings: { dispatcherThreadId: "thr_legacy", compactAt: "04:30" },
  });
  world.threads.set("thr_legacy", {
    id: "thr_legacy",
    title: "Legacy",
    projectId: "proj_alpha",
    status: "idle",
    originPluginId: null,
    environmentHostId: "host_mac",
    createdAt: Date.now(),
    updatedAt: Date.now(),
  });
  const response = await callRoute(route, {
    method: "send",
    params: { threadId: "thr_legacy", text: "hi", idempotencyKey: "legacy" },
  });
  assert.equal(response.body.code, "thread_not_allowed");
  const updates = await callRoute(route, { method: "updates", params: {} });
  assert.equal(updates.body.code, "unknown_method");
});

async function contractAnswers() {
  const world = makeWorld();
  world.projects.push({ id: "proj_delta", name: "Delta", sources: [] });
  world.profiles.push({ id: "proj_delta", name: "Delta", profile: "work" });
  world.policies.set("work", { providers: ["codex"], machines: [] });
  world.models.codex.rows.push({
    id: "gpt-plain",
    displayName: "GPT Plain",
    supportedReasoningEfforts: [],
  });
  const { route, kv } = await makePlugin({ world });
  const answer = async (method, params) =>
    (await callRoute(route, { method, params })).body;
  const answers = { targets: await answer("targets", {}) };

  const spawn = spawnParams({
    profile: "personal",
    projectId: "proj_beta",
    providerId: "claude-code",
    model: "claude-sonnet",
    reasoningLevel: "low",
  });
  const { title, prompt, idempotencyKey, ...target } = spawn;
  answers.validate_spawn = await answer("validate_spawn", target);
  answers.spawn = await answer("spawn", spawn);
  answers.spawn_repeated = await answer("spawn", spawn);
  const { threadId } = answers.spawn.result;
  world.setThreadStatus(threadId, "idle");
  answers.turn_not_started = await answer("turn_result", { threadId, afterSeq: 0 });

  answers.send = await answer("send", { threadId, text: "Next step", idempotencyKey: "send-1" });
  const turn = { threadId, afterSeq: answers.send.result.afterSeq };
  answers.turn_running = await answer("turn_result", turn);
  world.pending.set(threadId, [{ status: "pending" }]);
  answers.turn_waiting_input = await answer("turn_result", turn);
  world.pending.delete(threadId);
  world.pushEvent(threadId, "item/completed", {
    item: { type: "agentMessage", text: "All tests pass." },
  });
  world.pushEvent(threadId, "turn/completed", { status: "completed" });
  world.setThreadStatus(threadId, "idle");
  answers.turn_completed = await answer("turn_result", turn);

  await kv.delete(`compact:${threadId}`);
  Object.assign(world.threads.get(threadId), {
    title: null,
    environmentHostId: null,
    projectId: "proj_removed",
    updatedAt: 1700000000000,
  });
  answers.status = await answer("status", { limit: 20 });
  answers.refused = await answer("validate_spawn", { ...target, projectId: "proj_missing" });
  return answers;
}

function modelCalls(world) {
  return world.callsTo("providers.models");
}

test("targets loads provider models in parallel", async () => {
  const world = makeWorld();
  const load = world.sdk.providers.models;
  let running = 0;
  let peak = 0;
  world.sdk.providers.models = async (query) => {
    running += 1;
    peak = Math.max(peak, running);
    await new Promise((resolve) => setImmediate(resolve));
    running -= 1;
    return load(query);
  };
  const { dispatcher } = makeCompactionDispatcher({ world, nowRef: { value: 1000 } });
  const result = await dispatcher.call("targets", {});
  assert.ok(peak >= 3, `peak ${peak}`);
  const alpha = result.projects.find((row) => row.name === "Alpha");
  assert.deepEqual(
    alpha.providers.map((row) => row.providerId),
    ["codex", "opencode", "claude-code"],
  );
});

test("provider models are cached for a minute and failures never are", async () => {
  const world = makeWorld();
  const load = world.sdk.providers.models;
  let broken = true;
  world.sdk.providers.models = async (query) => {
    const answer = await load(query);
    if (broken && query.providerId === "codex") throw new Error("down");
    return answer;
  };
  const clock = { value: 1000 };
  const { dispatcher } = makeCompactionDispatcher({ world, nowRef: clock });
  const codexOf = (result) =>
    result.projects
      .find((row) => row.name === "Alpha")
      .providers.find((row) => row.providerId === "codex");
  assert.equal(codexOf(await dispatcher.call("targets", {})).modelLoadError, "failed");
  broken = false;
  const recovered = codexOf(await dispatcher.call("targets", {}));
  assert.equal(recovered.modelLoadError, undefined);
  assert.equal(recovered.models.length, 1);

  const online = (call) => call.args.hostId === "host_mac";
  const loaded = modelCalls(world).filter(online).length;
  await dispatcher.call("targets", {});
  assert.equal(modelCalls(world).filter(online).length, loaded);
  clock.value += 60_000;
  await dispatcher.call("targets", {});
  assert.ok(modelCalls(world).filter(online).length > loaded);
});

test("validate_spawn reloads a cached model list before it refuses", async () => {
  const world = makeWorld();
  const { dispatcher } = makeCompactionDispatcher({ world, nowRef: { value: 1000 } });
  await dispatcher.call("targets", {});
  world.models.codex.rows.push({
    id: "gpt-new",
    displayName: "New",
    defaultReasoningEffort: "low",
    supportedReasoningEfforts: ["low"],
  });
  const params = {
    profile: "work",
    projectId: "proj_alpha",
    providerId: "codex",
    model: "gpt-new",
    reasoningLevel: "low",
  };
  assert.equal((await dispatcher.call("validate_spawn", params)).model, "gpt-new");
  await assert.rejects(
    dispatcher.call("validate_spawn", { ...params, model: "gpt-missing" }),
    { code: "model_not_found" },
  );
});

test("contract: the gateway fixture is what the plugin answers", async () => {
  assert.deepEqual(await contractAnswers(), ANSWERS);
});

async function dispatcherThread({ settings = {}, ...options } = {}) {
  const made = await makePlugin({
    settings: { workerLimit: 20, dispatcherReminder: "ROLE REMINDER", ...settings },
    ...options,
  });
  const spawned = await callRoute(made.route, { method: "spawn", params: spawnParams() });
  const threadId = spawned.body.result.threadId;
  made.world.setThreadStatus(threadId, "idle");
  const send = (text, idempotencyKey = text) =>
    callRoute(made.route, { method: "send", params: { threadId, text, idempotencyKey } });
  const compact = () =>
    callRoute(made.route, { method: "compact", params: { threadId, atContextPercent: 70 } });
  return { ...made, threadId, send, compact };
}

test("send is refused before delivery when the event cursor cannot be read", async () => {
  const { world, threadId, send } = await dispatcherThread();
  world.pushEvent(threadId, "client/turn/requested", { requestId: "old" });
  const list = world.sdk.threads.events.list;
  world.sdk.threads.events.list = async () => {
    throw new Error("events unavailable");
  };
  const refused = await send("hello");
  assert.equal(refused.body.code, "send_failed");
  assert.equal(world.countCalls("threads.send"), 0);
  world.sdk.threads.events.list = list;
  const sent = await send("hello");
  assert.equal(sent.body.result.afterSeq, 1);
});

test("a storage or event failure after delivery does not deliver twice", async () => {
  const { world, kv, send } = await dispatcherThread();
  const list = world.sdk.threads.events.list;
  const set = kv.set;
  const deliver = world.sdk.threads.send;
  world.sdk.threads.send = async (args) => {
    const answer = await deliver(args);
    kv.set = async (key, value) => {
      if (key.startsWith("compact:")) throw new Error("disk full");
      return set(key, value);
    };
    let failures = 1;
    world.sdk.threads.events.list = async (query) => {
      if (failures > 0) {
        failures -= 1;
        throw new Error("events unavailable");
      }
      return list(query);
    };
    return answer;
  };
  const first = await send("hello");
  assert.equal(first.body.ok, true);
  assert.equal(first.body.result.requestSeq, 1);
  const again = await send("hello");
  assert.equal(again.body.result.idempotent, true);
  assert.equal(again.body.result.requestSeq, 1);
  assert.equal(world.countCalls("threads.send"), 1);
});

test("spawn finds the thread by its metadata when no record was stored", async () => {
  const { route, world, kv } = await makePlugin();
  const set = kv.set;
  kv.set = async () => {
    throw new Error("disk full");
  };
  const first = await callRoute(route, { method: "spawn", params: spawnParams() });
  assert.equal(first.body.ok, true);
  kv.set = set;
  world.sdk.threads.experimental_listPluginMetadata = async ({ pluginId, threadIds }) => {
    assert.equal(pluginId, PLUGIN_ID);
    const metadata = world.callsTo("threads.spawn").map((call) => call.args.pluginMetadata);
    return { threads: threadIds.map((threadId, index) => ({ threadId, metadata: metadata[index] })) };
  };
  const again = await callRoute(route, { method: "spawn", params: spawnParams() });
  assert.equal(again.body.result.idempotent, true);
  assert.equal(again.body.result.threadId, first.body.result.threadId);
  const other = await callRoute(route, {
    method: "spawn",
    params: spawnParams({ title: "Another" }),
  });
  assert.equal(other.body.code, "idempotency_conflict");
  assert.equal(world.countCalls("threads.spawn"), 1);
});

test("parallel spawns with different keys stay within the limit", async () => {
  const { route, world } = await makePlugin({ settings: { workerLimit: 1 } });
  const answers = await Promise.all(
    ["a", "b", "c"].map((idempotencyKey) =>
      callRoute(route, { method: "spawn", params: spawnParams({ idempotencyKey }) }),
    ),
  );
  assert.equal(answers.filter((answer) => answer.body.ok).length, 1);
  assert.equal(world.countCalls("threads.spawn"), 1);
});

test("a message during a requested compaction is queued with one reminder", async () => {
  const { world, threadId, send, compact } = await dispatcherThread();
  world.contextUsage.set(threadId, { usedTokens: 90, modelContextWindow: 100 });
  assert.equal((await compact()).body.result.reason, "requested");
  assert.equal((await compact()).body.result.reason, "pending");
  await send("during");
  world.pushEvent(threadId, "thread/compacted");
  world.setThreadStatus(threadId, "idle");
  await send("after");
  const [during, after] = world.callsTo("threads.send").map((call) => call.args);
  assert.equal(during.mode, "queue");
  assert.match(during.input[0].text, /ROLE REMINDER$/u);
  assert.equal(after.mode, "auto");
  assert.equal(after.input[0].text, "after");
});

test("after a requested compaction the reminder, counter and cooldown apply", async () => {
  const { world, kv, threadId, send, compact } = await dispatcherThread();
  await send("before");
  world.setThreadStatus(threadId, "idle");
  world.contextUsage.set(threadId, { usedTokens: 90, modelContextWindow: 100 });
  await compact();
  world.pushEvent(threadId, "thread/compacted");
  world.setThreadStatus(threadId, "idle");
  assert.equal((await compact()).body.result.reason, "cooldown");
  assert.equal(world.countCalls("threads.compact"), 1);
  await send("after");
  const sent = world.callsTo("threads.send")[1].args;
  assert.equal(sent.compactFirst, undefined);
  assert.match(sent.input[0].text, /^after\n\nROLE REMINDER$/u);
  assert.equal((await kv.get(`compact:${threadId}`)).turns, 1);
});

test("status fails when a profile filter needs the missing profiles plugin", async () => {
  const { route, world } = await makePlugin();
  await callRoute(route, { method: "spawn", params: spawnParams() });
  world.sdk.plugins.callRpc = async () => {
    throw new Error("plugin is not running");
  };
  const status = (params) => callRoute(route, { method: "status", params });
  assert.equal((await status({ limit: 10, profile: "work" })).body.code, "profiles_unavailable");
  assert.equal((await status({ limit: 10 })).body.result.threads.length, 1);
});

test("status and stop read every page of threads", async () => {
  const { route, world } = await makePlugin();
  const spawned = await callRoute(route, { method: "spawn", params: spawnParams() });
  const root = spawned.body.result.threadId;
  const add = (id, fields) =>
    world.threads.set(id, {
      id,
      projectId: "proj_alpha",
      status: "idle",
      createdAt: 1,
      updatedAt: 10,
      ...fields,
    });
  for (let index = 0; index < 250; index += 1) add(`thr_idle_${index}`, {});
  add("thr_child", { status: "active", parentThreadId: root, updatedAt: 1 });
  const status = await callRoute(route, { method: "status", params: { limit: 2 } });
  assert.deepEqual(status.body.result.threads.map((row) => row.threadId).sort(), [root, "thr_child"].sort());
  world.sdk.threads.stop = async () => {};
  const stopped = await callRoute(route, {
    method: "stop",
    params: { threadId: root, children: true },
  });
  assert.deepEqual(stopped.body.result.children, ["thr_child"]);
});

test("records hold no message text and old ones are removed", async () => {
  const { route, world, kv } = await makePlugin();
  const old = Date.now() - 8 * 24 * 60 * 60 * 1000;
  await kv.set("idem:old", { fingerprint: "send:{}", createdAt: old });
  await kv.set("idem:recent", { fingerprint: "send:{}", createdAt: Date.now() });
  await kv.set("thread:thr_gone", { threadId: "thr_gone" });
  await kv.set("compact:thr_gone", { turns: 1 });
  await kv.set("thread:thr_unknown", { threadId: "thr_unknown" });
  const get = world.sdk.threads.get;
  world.sdk.threads.get = async (args) => {
    if (args.threadId === "thr_gone") {
      throw Object.assign(new Error("Thread not found"), { status: 404 });
    }
    return get(args);
  };
  await callRoute(route, { method: "spawn", params: spawnParams() });
  await new Promise((resolve) => setTimeout(resolve, 20));
  const keys = [...kv.map.keys()];
  assert.equal(keys.includes("idem:old"), false);
  assert.equal(keys.includes("thread:thr_gone"), false);
  assert.equal(keys.includes("compact:thr_gone"), false);
  assert.equal(keys.includes("idem:recent"), true);
  assert.equal(keys.includes("thread:thr_unknown"), true);
  assert.equal(JSON.stringify([...kv.map]).includes(spawnParams().prompt), false);
});

test("a record written with the full parameters still answers a retry", async () => {
  const { world, kv, threadId, send } = await dispatcherThread();
  const params = { threadId, text: "hello", idempotencyKey: "legacy" };
  await kv.set("idem:legacy", {
    fingerprint: `send:${JSON.stringify(params)}`,
    threadId,
    afterSeq: 4,
    createdAt: Date.now(),
  });
  assert.equal((await send("hello", "legacy")).body.result.afterSeq, 4);
  assert.equal((await send("changed", "legacy")).body.code, "idempotency_conflict");
  assert.equal(world.countCalls("threads.send"), 0);
});

test("cleanMarkdown keeps underscores inside identifiers", () => {
  assert.equal(
    cleanMarkdown("_Done_: __max_turn_count__ in `read_file_now` and snake_case_name, *ok*, **bold**"),
    "Done: max_turn_count in read_file_now and snake_case_name, ok, bold",
  );
});

test("the reminder setting and the library share one default", async () => {
  const { descriptors } = await makePlugin();
  assert.equal(descriptors.dispatcherReminder.default, DEFAULT_DISPATCHER_REMINDER);
});
