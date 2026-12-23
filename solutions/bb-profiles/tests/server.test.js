import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";

const STUBS = {
  "@get-bb/plugin-sdk": `
    export const defineRpcContract = (contract) => contract;
    export class experimental_PluginRpcRefusal extends Error {
      constructor({ code, message }) {
        super(message);
        this.code = code;
      }
    }`,
  zod: `
    const schema = new Proxy(() => schema, { get: () => schema });
    export const z = schema;`,
};

registerHooks({
  resolve: (specifier, context, next) =>
    Object.hasOwn(STUBS, specifier)
      ? { url: `stub:${specifier}`, shortCircuit: true }
      : next(specifier, context),
  load: (url, context, next) =>
    url.startsWith("stub:")
      ? { format: "module", source: STUBS[url.slice("stub:".length)], shortCircuit: true }
      : next(url, context),
});

const { default: plugin } = await import("../server.ts");

const PROFILES = { work: {}, personal: {} };

async function start({ defaultProfile = "work", kv = {}, hosts = [], hidingFails = false } = {}) {
  const stored = new Map(Object.entries(structuredClone({ profiles: PROFILES, ...kv })));
  const seen = { published: [], created: [] };
  let cli;
  let dispatch;
  let rpc;
  await plugin({
    settings: { define: () => ({ get: async () => ({ defaultProfile, hostHomes: "" }) }) },
    storage: {
      kv: {
        get: async (key) => structuredClone(stored.get(key)),
        set: async (key, value) => void stored.set(key, structuredClone(value)),
      },
    },
    sdk: {
      hosts: { list: async () => hosts },
      providers: { catalog: async () => [{ id: "claude-code" }, { id: "codex" }] },
      projects: {
        list: async () => [{ id: "p1", name: "One" }],
        create: async (request) => {
          seen.created.push(request);
          return { id: "p2" };
        },
      },
      plugins: {
        callRpc: async () => {
          if (hidingFails) throw new Error("thread-list is unavailable");
          return { preferences: {} };
        },
      },
    },
    providers: { experimental_contributeEnv: () => {} },
    experimental_hooks: { on: (_name, handler) => (dispatch = handler) },
    rpc: { register: (_contract, handlers) => (rpc = handlers) },
    cli: { register: (command) => (cli = command) },
    realtime: { publish: (_channel, event) => seen.published.push(event) },
  });
  return {
    ...seen,
    rpc,
    stored,
    run: (...argv) => cli.run(argv, {}),
    dispatch: () =>
      dispatch({ project: { id: "p1" }, thread: { providerId: "codex" }, host: { id: "h1" } }),
  };
}

test("providers stores a clean list and announces it", async () => {
  const bb = await start();
  const result = await bb.run("providers", "personal", "claude-code, codex,");
  assert.equal(result.exitCode, 0, result.stderr);
  assert.deepEqual(bb.stored.get("allowed").personal, ["claude-code", "codex"]);
  assert.deepEqual(bb.published, [
    { profile: "personal", providers: ["claude-code", "codex"] },
  ]);
});

test("providers refuses an unknown id and keeps the stored list", async () => {
  const bb = await start({ kv: { allowed: { personal: ["codex"] } } });
  const result = await bb.run("providers", "personal", "claude-cod");
  assert.equal(result.exitCode, 1);
  assert.match(result.stderr, /claude-cod/);
  assert.deepEqual(bb.stored.get("allowed"), { personal: ["codex"] });
  assert.deepEqual(bb.published, []);
});

test("a message is rejected when its profile does not exist", async () => {
  const missing = await (await start({ defaultProfile: "wrok" })).dispatch();
  const known = await (await start({ defaultProfile: "personal" })).dispatch();
  assert.equal(missing.action, "reject");
  assert.match(JSON.stringify(missing), /wrok/);
  assert.notEqual(known?.action, "reject");
});

test("a project is created on a machine the profile may use", async () => {
  const hosts = [
    { id: "h1", name: "Server" },
    { id: "h2", name: "Laptop" },
    { id: "h3", name: "Desktop" },
  ];
  const bb = await start({ hosts, kv: { machines: { personal: ["h2"], work: ["h2", "h3"] } } });
  const project = { name: "New", path: "/srv/new" };
  await bb.rpc.addProject({ ...project, profile: "personal" });
  assert.equal(bb.created[0].source.hostId, "h2");
  await bb.rpc.addProject({ ...project, profile: "work", hostId: "h3" });
  assert.equal(bb.created[1].source.hostId, "h3");
  await assert.rejects(bb.rpc.addProject({ ...project, profile: "work" }));
  await assert.rejects(bb.rpc.addProject({ ...project, profile: "personal", hostId: "h1" }));
  assert.equal(bb.created.length, 2);
});

test("switching announces the new profile even when hiding projects fails", async () => {
  const bb = await start({ hidingFails: true });
  await assert.rejects(bb.rpc.setActive({ name: "personal" }), /thread-list/);
  assert.equal(bb.stored.get("active"), "personal");
  assert.deepEqual(bb.published, [{ active: "personal" }]);
});
