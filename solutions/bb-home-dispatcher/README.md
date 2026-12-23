# bb-home-dispatcher

A thin, deterministic executor for the home voice path:

```text
voice / assistant -> mcp-gateway (allowlist, pending, audit) -> SSH forced command
              -> curl on loopback -> this plugin -> bb.sdk -> bb threads
```

The plugin has no LLM, never exposes the bb API outside and can do nothing but
the eight methods below. No terminals, deletion, arbitrary commands, plugin
installs or file access.

## Install on the bb server

A local path plugin, like `profiles`:

```bash
bb plugin install path:/home/bb/plugins/bb-home-dispatcher
bb plugin token home-dispatcher
bb plugin config home-dispatcher set hmacSecret <random-secret>
```

`bb plugin token` gives the value for `x-bb-plugin-token` and rotates with
`--rotate`. `hmacSecret` is a secret setting (0600), not in code or the DB.
Full rollout with the SSH bridge: `projects/home/proxmox/bb/README.md`.

The `profiles` plugin is required: the project profile comes from its RPC
`listProjects`, the provider and machine allowlists from
`profilePolicy({profile})`. Without it `targets`, `validate_spawn` and `spawn`
answer `profiles_unavailable`; a profile missing from `profiles` gives
`profile_not_found`. `null` in the policy means any provider or any machine.

## Settings

| Key | Default | Purpose |
|---|---|---|
| `hmacSecret` | none | HMAC-SHA256 secret; without it the route answers 503 |
| `clients` | `""` | secret setting: JSON `{"<id>": {"secret": "…", "profiles": ["…"]}}`, the assistant instance clients |
| `workerLimit` | `2` | max `starting`/`active`/`pending` threads created by this plugin at once |
| `permissionMode` | `auto` | for created threads: `auto` or `accept-edits` only; the setting schema rejects `full` |
| `compactAfterTurns` | `30` | compact on the next idle `send` after this many sends since the last compaction |
| `compactAtContextPercent` | `70` | context fill threshold; wins over the turn counter when a measurement exists |
| `dispatcherReminder` | the voice agent role text | added once to the first message after a successful compaction; empty disables it |

## HTTP route

`POST /api/v1/plugins/home-dispatcher/http/rpc` with two auth layers:

1. bb's own `auth: "token"`: header `x-bb-plugin-token` (or `?token=`).
2. HMAC-SHA256 over the body:

```text
x-bb-dispatch-timestamp: <unix seconds>
x-bb-dispatch-signature: <hex hmac_sha256(secret, "<timestamp>\n" + body)>
```

The timestamp window is ±30 s and the signature compare is constant time. The
body is capped at 16 KiB (by `content-length` and by actual bytes). Auth errors
give 401, a non-JSON `content-type` 415, an oversized body 413, a missing
secret 503.

```bash
body='{"method":"targets","params":{}}'
ts=$(date +%s)
sig=$(printf '%s\n%s' "$ts" "$body" | openssl dgst -sha256 -hmac "$SECRET" -hex | awk '{print $2}')
curl -sS -X POST \
  -H 'content-type: application/json' \
  -H "x-bb-plugin-token: $BB_TOKEN" \
  -H "x-bb-dispatch-timestamp: $ts" \
  -H "x-bb-dispatch-signature: $sig" \
  --data "$body" \
  http://127.0.0.1:38886/api/v1/plugins/home-dispatcher/http/rpc
```

## Instance clients

Each assistant instance (agent-host) is a separate client with its own secret
and list of bb profiles. Its requests carry `x-bb-dispatch-client: <id>` and
are signed with that client's secret (same HMAC format); the shared
`hmacSecret` does not work for a client. An unknown id gets 401
`unknown_client`. `id` is `[a-z0-9][a-z0-9-]{0,63}`, the secret at least 32
chars, `profiles` a non-empty list; the setting schema rejects extra fields.

The plugin enforces the limits; the client cannot pick them:

- `targets`: only projects of the client's profiles;
- `status`: only threads of those projects; filtering by another profile
  gives `profile_not_allowed`;
- `validate_spawn`/`spawn`: `profile` must be the client's and match the
  project's profile in `profiles` (`profile_mismatch`); the thread gets
  `pluginMetadata.client`; the machine follows the profile policy as for the
  owner;
- `send`, `turn_result`, `stop`: only plugin-created threads whose profile in
  the plugin record, in `pluginMetadata` and the project's current profile are
  all among the client's profiles.

A request without the header is the owner's (the voice path through
mcp-gateway). On the CT the SSH key decides the client: the forced command
`bb-dispatch --client <id>` signs with
`~/.config/home-dispatcher/clients/<id>.hmac`.

## Request and response

Request: exactly `{"method": "...", "params": {...}}`; extra fields are
rejected. Success is `{ "ok": true, "result": {...}, "speech": "..." }`; a
method refusal (validation, limit, foreign profile) is
`{ "ok": false, "code": "profile_mismatch", "speech": "..." }`. `speech` is a
short Russian phrase for the speaker, at most 160 chars, no Markdown.
Transport and schema errors are HTTP 400/401/413/503; method refusals are
HTTP 200 with `ok: false` so the voice path can speak them.

## Field contract

The schema is strict: an unknown field in `params` is `invalid_request`, and
required fields are checked separately. `contract/params.json` (method to
`required`/`optional`) is the single source of truth:

- `lib/schema.js` keeps the same table in `METHOD_PARAMS`;
  `tests/contract.test.js` fails if they drift.
- `solutions/mcp-gateway` serialises only fields from the fixture; its
  `SpawnRequest`/`SendRequest` types and the golden fixtures in
  `crates/mcp-gateway/tests/contract.rs` pin them. For example,
  `validate_spawn` takes only target fields; `title`, `prompt` and
  `idempotencyKey` exist only on `spawn`.

`contract/answers.json` holds one real answer per method and state, `null`
fields included. The plugin tests compare it with what the plugin returns, and
the gateway tests decode it.

Add or remove a field in the fixture, `schema.js` and the gateway in one
change; CI unit `mcp-gateway` reruns when `contract/` changes.

## Methods

### `targets`

No params. Returns the projects from `profiles` with the source machine and
its status, the effective profile policy, and the allowed providers with their
models and reasoning levels.

Projects and providers load in parallel. A provider's model list is cached in
memory for 60 s per project and machine; failed and empty answers are not
cached. `validate_spawn` and `spawn` read profiles, policy, machine and
available providers fresh, and reload a cached model list before they refuse a
model or level.

### `status`

`{ limit, profile?, recentHours? }` (limit 1 to 100, recentHours 1 to 168).
Profile and window filters apply before `limit`; archived and deleted threads
are excluded. Returns threads with id, title, project, profile, machine,
status, `updatedAt` and `runtimeSeconds` (from the last `turn/started` for
active threads, otherwise `null`). `waiting` means an idle thread has a
pending interaction (waits for the owner). With `recentHours` the result keeps
busy threads (running or waiting) and those updated within the window. Busy
threads come first, then by `updatedAt`. Without the `profiles` plugin an owner
request with no filter still answers, with `profile: null`; a profile filter or
a client request gets `profiles_unavailable`.

Each thread has `compact` for debugging: `turnsSinceCompaction`,
`lastCompactionAt`, `lastCompactionReason` (`turns`/`context`; `nightly` only
in old records), `lastCompactionStatus` (`requested`/`completed`/`failed`),
`pendingReminder`, `compactionPending`. A top-level `compaction` repeats the
effective settings (`afterTurns`, `atContextPercent`).

### `validate_spawn`

`{ profile, projectId, providerId, model, reasoningLevel, machine? }`. Checks
that the project belongs to the profile, the provider and the project machine
are allowed by the profile, the provider is available on the machine, the
model exists, the model supports the reasoning level, the machine is online
and the plugin's active threads are below `workerLimit`.

Codes: `profiles_unavailable`, `profile_not_found`, `project_not_found`,
`profile_mismatch`, `provider_not_allowed`, `machine_not_allowed`,
`machine_missing`, `machine_offline`, `provider_unavailable`,
`model_not_found`, `reasoning_not_supported`, `thread_limit`, `bad_settings`.

`machine` (id or name) is only a check: `threads.spawn` cannot choose a
machine and uses the project source's. A different machine gives
`machine_mismatch`, an offline one `machine_offline`; no thread is created
elsewhere.

### `spawn`

The same fields plus `title`, `prompt`, `idempotencyKey`. Repeats
`validate_spawn`, then creates a **visible** thread with an explicit title,
an explicit `permissionMode` and `pluginMetadata` (`dispatcher`,
`idempotencyKey`, `profile`, `projectId`) marking it as the plugin's. The
prompt gets a Russian tail (`lib/dispatcher.js`) that asks the agent to end
every answer with a separate line `🔊 <1-2 phrases to speak in Russian>`, and
to end that line with «?» only when it waits for the owner. The question mark
matters: the voice path announces the line through
`assist_satellite.start_conversation` and keeps the microphone open only for a
question.

Idempotency: a retry with the same key and parameters returns the same
`threadId` with `idempotent: true`; the same key with different parameters is
`idempotency_conflict`. All spawns run one at a time, so parallel requests
cannot pass `workerLimit`. Without a stored record the plugin looks for a thread
with the same key in `pluginMetadata` before it creates one.

### `send`

`{ threadId, text, idempotencyKey }`, only into plugin-created threads (the
personal profile's agent mode writes into the active thread made by `spawn`).
Returns `afterSeq` (the last seq before sending, the cursor for
`turn_result`), `requestSeq`/`requestId` of the `client/turn/requested` event
if the turn has started, `delivery`, `compactFirst`, `compactTrigger`
(`turns`/`context` or `null`) and `reminder: true` if the role reminder was
added. The compaction decision is made before sending; the counter is saved
only after `threads.send` succeeds.

If the cursor cannot be read, nothing is sent and the answer is `send_failed`.
After delivery the idempotency record is stored first. Later storage or event
errors are only logged, so a retry never delivers the text again; `requestSeq`
is `null` when the turn request was not seen.

### Stored records

`idem:*` records hold a SHA-256 of the parameters, not the text, and are
deleted after 7 days. `thread:*` and `compact:*` go when bb says the thread is
deleted. The cleanup runs at most once a day, on a `spawn` or `send`.

### Auto compaction

The provider's own auto compaction can fire in the middle of a voice turn, so
the plugin compacts the threads it writes to ahead of time and only when idle.
There is no nightly schedule.

- **Threshold.** Each `send` increments a counter in `kv`. If the thread is
  idle and `turnsSinceCompaction >= compactAfterTurns`, the next `send` goes
  with `compactFirst: true` and `mode: "auto"` (the SDK forbids `compactFirst`
  with `mode: "steer"`). When the SDK has a context measurement
  (`threads.context` → `usage.usedTokens` / `modelContextWindow`),
  `compactAtContextPercent` decides and the counter is only the fallback. A
  busy thread gets a plain send and keeps its counter.
- **Reminder.** After a successful compaction exactly one next message gets
  `dispatcherReminder`. With `compactFirst` the compaction runs before that
  same message, so the reminder goes on it.
- **After method `compact`**, a new prompt is sent with `mode: "queue"` so it
  does not cut into the compaction turn, and it carries the reminder. If
  `thread/compacted` does not arrive within 15 minutes the wait is dropped.
- **Cooldown.** For 10 minutes after a compaction neither `send` nor `compact`
  starts another one, because the context measurement can be stale.

### `stop`

`{ threadId, children? }`: `threads.stop`, like `bb thread stop`. With
`children: true` it then stops running threads whose `parentThreadId` or
`lifecycleOwnerThreadId` is `threadId` and returns their ids. Plugin threads
only; for a client, with the profile check. Without `threads.stop` in the SDK:
`stop_unsupported`.

### `compact`

`{ threadId, atContextPercent }` (1 to 100), same rights as `stop`. If the
thread is idle (`idle`/`error`, no pending interaction) and `threads.context`
is at or above the threshold, calls `threads.compact`. Returns `compacted`,
`reason` (`requested`, `pending`, `cooldown`, `busy`, `below_threshold`,
`no_usage`, `refused`, `gone`) and `contextPercent`.

### `turn_result`

`{ threadId, afterSeq }`. Reads events **after** `afterSeq`, finds the first
`client/turn/requested` and then the `turn/completed` after it. This
correlates exactly this turn, so answers of parallel or earlier turns never
leak in.

Statuses: `running`, `idle`, `failed`, `waiting_input` (the agent waits on an
interaction). A finished turn returns `spoken` (the last `🔊` line, or
`null`), `text` (first ~200 chars without Markdown), `requestSeq`,
`completedSeq`, `threadId`, `ref` and `tail` (the last 2000 chars, uncleaned,
for report marker lines). Without `🔊`, `spoken` is `null` and `speech` is
«Готово.» ("Done.").

## Security

- Only this token + HMAC route is exposed; the bb API is not published.
- A client sees and changes only its profiles' threads; the profile list lives
  in the plugin, not in the request.
- No methods for terminals, files, deletion, archiving, plugin installs or
  arbitrary `bb` commands.
- `send` cannot write to an arbitrary thread; `spawn` uses only the project
  source's machine, and only if the profile allows it.
- The thread limit and body limit stop runaway spawning and bloated requests.
- Prompts and message text are not logged; only method, project/thread id,
  idempotency key and outcome are.

## Development

```bash
node --test solutions/bb-home-dispatcher/tests/*.test.js
bb plugin build solutions/bb-home-dispatcher
```

CI unit `bb-home-dispatcher` (`platform/ci/units.mjs`) runs the tests on pinned
Node without npm dependencies; `dist/` is not committed.

## SDK notes and open questions

- `threads.compact({ threadId })` queues the same `/compact` turn as
  `bb thread compact`; it needs `idle`/`error` and a provider with manual
  compaction, otherwise 409 `invalid_request`.
- `threads.send({ compactFirst: true, mode })` is incompatible with
  `mode: "steer"` and `sendAt`.
- `threads.context({ threadId })` returns the last stored measurement
  (`{ usage: { usedTokens, modelContextWindow, estimated } | null }`) without
  calling the provider.
- `turn/completed` has no `turnId`/`requestId`, so correlation goes by seq
  (`afterSeq` → `client/turn/requested` → `turn/completed`). That works for
  sequential sends; simultaneous steers would need a `turnId` in the event.
- `threads.spawn` has no machine parameter for `project-default`; the project
  source decides the machine.
