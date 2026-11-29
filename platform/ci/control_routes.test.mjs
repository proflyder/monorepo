import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const ROUTES = new URL("../../projects/home/kubernetes/ingress/routes/routes.yaml", import.meta.url);
const GATEWAY_SRC = new URL("../../solutions/mcp-gateway/crates/mcp-gateway/src/", import.meta.url);
const APP_SURFACE_MODULES = ["assistants.rs", "system/mod.rs", "chat/mod.rs", "hermes/mod.rs"];
const CONTROL_HOST = "Host(`control.${HOME_DOMAIN}`)";
const GATEWAY_SERVICE = "mcp-gateway";

function productionSource(file) {
  const source = readFileSync(new URL(file, GATEWAY_SRC), "utf8");
  const tests = source.indexOf("#[cfg(test)]");
  return tests >= 0 ? source.slice(0, tests) : source;
}

function appSurfacePaths() {
  return APP_SURFACE_MODULES.flatMap((file) =>
    [...productionSource(file).matchAll(/\.route\(\s*"(\/v1\/[^"]+)"/g)].map((match) => match[1]),
  );
}

function controlGatewayRules() {
  const text = readFileSync(ROUTES, "utf8");
  return text
    .split(/\n(?=\s*- match: )/)
    .filter((block) => block.includes(CONTROL_HOST) && new RegExp(`name: ${GATEWAY_SERVICE}\\b`).test(block))
    .map((block) => block.match(/- match: (.+)/)[1]);
}

function matches(rule, path) {
  const exact = [...rule.matchAll(/\bPath\(`([^`]+)`\)/g)].some((match) => match[1] === path);
  const prefix = [...rule.matchAll(/PathPrefix\(`([^`]+)`\)/g)].some((match) => path.startsWith(match[1]));
  return exact || prefix;
}

test("every app-facing gateway route is reachable through the control host", () => {
  const paths = appSurfacePaths();
  const rules = controlGatewayRules();
  assert.ok(paths.includes("/v1/instances"), "assistant directory route is registered");
  assert.ok(rules.length > 0, "control host routes to the gateway exist");
  const unrouted = paths.filter((path) => !rules.some((rule) => matches(rule, path)));
  assert.deepEqual(unrouted, [], "gateway routes not forwarded by the control IngressRoute");
});
