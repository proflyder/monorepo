import fs from "node:fs";
import path from "node:path";

export const CI_SCRIPT_SCOPES = ["platform/ci/", "platform/mise-tasks/"];
export const PR_CI_ROOTS = [".github/workflows/ci.yml"];
export const QUALITY_WORKFLOW = ".github/workflows/_quality.yml";

const LOCAL_USES = /uses:\s*["']?\.\/(\.github\/(?:workflows|actions)\/[A-Za-z0-9_.\/-]+)/g;
const PLATFORM_PATH = /platform\/[A-Za-z0-9_.\/-]*[A-Za-z0-9_-](?![A-Za-z0-9_.\/*-])/g;
const MISE_RUN = /mise\s+run\s+([A-Za-z0-9][A-Za-z0-9:_-]*)/g;
const RELATIVE_IMPORT = /["'](\.\.?\/[A-Za-z0-9_.\/-]+)["']/g;
const TASK_EXTENSIONS = ["", ".sh", ".mjs", ".js", ".py", ".bash"];

function isFile(root, relative) {
  try {
    return fs.statSync(path.join(root, relative)).isFile();
  } catch {
    return false;
  }
}

function readText(root, relative) {
  try {
    return fs.readFileSync(path.join(root, relative), "utf8");
  } catch {
    return null;
  }
}

function resolveUses(root, target) {
  const clean = target.replace(/\/+$/, "");
  if (clean.startsWith(".github/workflows/")) {
    return isFile(root, clean) ? [clean] : [];
  }
  return ["action.yml", "action.yaml"]
    .map((name) => `${clean}/${name}`)
    .filter((candidate) => isFile(root, candidate));
}

function resolveMiseTask(root, task) {
  const base = `platform/mise-tasks/${task.replaceAll(":", "/")}`;
  return TASK_EXTENSIONS.map((extension) => `${base}${extension}`).filter((candidate) =>
    isFile(root, candidate),
  );
}

export function fileReferences(root, file, text) {
  const found = new Set();
  for (const match of text.matchAll(LOCAL_USES)) {
    for (const target of resolveUses(root, match[1])) {
      found.add(target);
    }
  }
  for (const match of text.matchAll(PLATFORM_PATH)) {
    if (isFile(root, match[0])) {
      found.add(match[0]);
    }
  }
  for (const match of text.matchAll(MISE_RUN)) {
    for (const target of resolveMiseTask(root, match[1])) {
      found.add(target);
    }
  }
  if (!file.startsWith(".github/")) {
    for (const match of text.matchAll(RELATIVE_IMPORT)) {
      const target = path.posix.normalize(path.posix.join(path.posix.dirname(file), match[1]));
      if (!target.startsWith("..") && isFile(root, target)) {
        found.add(target);
      }
    }
  }
  return found;
}

export function reachableFiles(root, roots, { exclude = [] } = {}) {
  const skip = new Set(exclude);
  const seen = new Set();
  const stack = roots.filter((file) => !skip.has(file));
  while (stack.length) {
    const file = stack.pop();
    if (seen.has(file)) {
      continue;
    }
    const text = readText(root, file);
    if (text === null) {
      continue;
    }
    seen.add(file);
    for (const next of fileReferences(root, file, text)) {
      if (!seen.has(next) && !skip.has(next)) {
        stack.push(next);
      }
    }
  }
  return seen;
}

export function workflowFiles(root) {
  const dir = path.join(root, ".github/workflows");
  return fs
    .readdirSync(dir)
    .filter((name) => /\.ya?ml$/.test(name))
    .sort()
    .map((name) => `.github/workflows/${name}`);
}

export function ciScriptGraph(root) {
  return {
    prCi: reachableFiles(root, PR_CI_ROOTS, { exclude: [QUALITY_WORKFLOW] }),
    quality: reachableFiles(root, [QUALITY_WORKFLOW]),
    workflows: reachableFiles(root, workflowFiles(root)),
  };
}

export function inCiScriptScope(file) {
  return CI_SCRIPT_SCOPES.some((scope) => file.startsWith(scope));
}

export function classifyCiScript(file, graph) {
  if (graph.prCi.has(file)) {
    return "pr-ci";
  }
  if (graph.quality.has(file)) {
    return "quality";
  }
  if (graph.workflows.has(file)) {
    return "workflow";
  }
  return "operator";
}
