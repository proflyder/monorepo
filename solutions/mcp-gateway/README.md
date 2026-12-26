# mcp-gateway

One extensible MCP gateway for the home: read-only diagnostics, a confirmed
restart, reports, assistant tools, voice routing and the app APIs. The
gateway does not know where it runs: endpoints, namespaces, the service
catalog and secrets come from env or mounted files.

```
MCP client (agent-host, IDE, agent)          voice proxy
        │  Streamable HTTP + Bearer        │  HTTP + voice Bearer
        ▼                                  ▼
   mcp-gateway ── infra.read   → Prometheus / Alertmanager / Loki / Kubernetes REST
        │      ── infra.fix    → rollout restart (the only mutation)
        │      ── infra.report → Telegram Bot API (fixed recipient)
        │      ── agents.read  → agent threads: status (personal profile)
        │      ── agents.act   → agent threads: prepare/confirm/cancel a start
        │      ── /v1/voice/*  → speech routing: assistant or agent
        ▼
  /healthz  /readyz  /metrics

  mcp-gateway ── SSH (one session per call, JSON on stdin) ──► forced command
       on the bb host ──► HTTP loopback ──► bb home-dispatcher plugin
```

The gateway never sees the bb plugin token or HMAC secret: the bridge on the
bb host holds them. The gateway owns only a restricted ed25519 key and a
pinned `known_hosts`.

## Transport and auth

- MCP Streamable HTTP: `POST /mcp` (Rust SDK `rmcp`, server transport only).
- `/mcp` takes the bearer from `MCP_AUTH_TOKEN_FILE`; `/v1/voice/*` takes a
  **separate** one from `MCP_VOICE_TOKEN_FILE`. Neither opens the other's
  routes, both compare in constant time, and they must differ (checked at
  start). App routes use app tokens (below); the Alertmanager webhook has its
  own token. Secrets are read only from `*_FILE`.
- `/healthz`, `/readyz`, `/metrics` have no auth and are for the cluster
  network only (ServiceMonitor, kubelet probes). Never publish them.
- `-healthcheck` is a shell-free self check for distroless: it reads config and
  requests `/healthz` on loopback.
- After each MCP session initialises, the gateway sends
  `notifications/tools/list_changed` once. A client that reconnects may keep
  its old tool registry while the server is silent, so without the
  notification it would not see a new tool set until restarted. A notification
  sent before the standalone GET stream opens is buffered by the SDK and
  replayed on connect; there are no retries, an error is only logged.

## Tool groups

`MCP_GROUPS` (CSV) enables groups; an unknown group fails the start. A new
group implements the `ToolGroup` trait (`tools/mod.rs`) and registers in
`app`, with no transport or auth changes.

Every tool returns `{"speech": "...", "details": {...}}`. `speech` is one
Russian line for the voice path: no markdown, no URLs, at most 160 chars.
`details` is structured data for the model. An unset backend does not crash
the process: the tool says it is not configured and `infra_status` marks the
check incomplete.

### `infra.read` (all `readOnlyHint=true`)

| Tool | What it does |
|---|---|
| `infra_status()` | One aggregated call: active alerts, catalog signals, workload availability, pod restarts in the last hour. Parallel requests within `MCP_STATUS_TIMEOUT` (8 s); what did not answer in time is listed in `errors` and `partial` is true. |
| `infra_service(name)` | Resolves a spoken name (case and ё/е insensitive, light fuzziness) and returns workload, pods, restarts, events, signals and related alerts. |
| `infra_alert(ref)` | Explains one active alert by Alertmanager fingerprint (full or a prefix of 6+) or by name, with the related catalog service, so a follow-up question about "this alert" can be answered. |
| `infra_logs(name, since, grep, limit)` | Loki when the service is there, otherwise `pods/log` (at most three pods). `grep` is applied by Loki over the whole period; for pods it covers the last 5000 lines (4 MB) of each container, and the answer says so when that limit was reached. Secrets are redacted; size is capped by `MCP_LOG_BYTE_CAP`. |
| `infra_query(promql)` | One read-only instant PromQL query (vector or scalar), result capped. A range vector is refused with a hint, and a wrong query returns the reason from Prometheus. |
| `infra_overview()`, resource `infra://catalog` | Topology and catalog for model context. |
| `infra_report(verbose)` | Full report of all catalog services for Telegram (at most 3500 chars, problems first), within `MCP_REPORT_TIMEOUT`. See below. |

`infra_report` notes:

- The image is picked from `containers[0]`, then by workload name or suffix,
  then by container order, so a sidecar never replaces the main container.
- **Flux** check: every Kustomization and HelmRelease must be `Ready=True`.
  `suspend: true` is counted but is not a problem. `Ready=Unknown` with reason
  `Progressing` is a normal reconcile and shows as "updating N" until 15
  minutes pass since `lastTransitionTime`, the same `for:` as the
  `FluxKustomizationNotReady`/`HelmReleaseNotReady` alerts.
- **Catalog coverage** check: any cluster Deployment/StatefulSet/DaemonSet
  not in `services` or `ignore_workloads` is a problem, so a new service
  cannot be left out. `KubernetesCatalogCoverageTests` in
  `platform/quality/test_static.py` (`mise run test:static`) runs the same
  check statically over `projects/home/kubernetes/**/*.yaml`.
- The header time uses `MCP_TIMEZONE`. `verbose: true` adds a versions
  section; versions are always in `details`.

### `infra.fix` (`destructiveHint=true`)

| Tool | What it does |
|---|---|
| `infra_prepare_restart(name)` | Checks `restart.allowed`, that the workload exists, no rollout in progress and the cooldown. Stores **one** pending action (TTL 90 s, replaces the previous one) and returns a short Russian question with the catalog warning. |
| `infra_confirm()` | Runs the pending action. No arguments, so it works even if the client lost history. |
| `infra_cancel()` | Drops the pending action. |

The only verb is a rollout restart: a strategic-merge patch of
`kubectl.kubernetes.io/restartedAt` plus `mcp-gateway/last-restart`. The
cooldown (`MCP_RESTART_COOLDOWN`, 5 min) is read from that annotation, so it
survives a process restart. For `self_disrupting` services the patch waits
`MCP_SELF_RESTART_DELAY` (20 s) so the answer can be spoken first. No delete,
scale, exec or apply, and no restart of external services.

### `infra.report`

`infra_send_report(title, text)` sends to Telegram with HTML escaping, 4096
char chunks and redaction. The recipient is fixed by config (the first id if
the file holds a list); the model cannot choose it.

### `agents.read` and `agents.act` (personal profile only)

| Tool | What it does |
|---|---|
| `agent_status()` | Short summary of running threads, only profile `personal`; work threads never reach `speech` or `details`. |
| `agent_prepare_spawn(project, model?, effort?, task)` | Resolves the project **only among `personal` targets** in the `bb-targets.yaml` allowlist. Provider defaults to `claude-code`; model and reasoning level come from and are checked against the live plugin answer. Calls `validate_spawn`, stores one pending (90 s, key `agents.spawn`, separate from restart) and ends with the confirmation question so the speaker keeps listening. |
| `agent_confirm()` | Takes the pending, calls `spawn` with the stored `idempotencyKey`, then turns agent mode on for the new thread. |
| `agent_cancel()` | Drops the pending. |

Plugin answers are decoded against
`../bb-home-dispatcher/contract/answers.json`, which the plugin's own tests
generate the same way. In a policy `null` means any provider or machine and an
empty list means none. A failed call logs `bb call failed` at warn with the
method and `kind`: `ssh` (code `bridge_error`), `timeout`, `decode` (code
`decode_error`, with the field path) or `refused` (the plugin's or the
bridge's own code). Answer bodies are never logged.

A work project looks exactly like a missing one: the same "not found" answer,
no `profile_mismatch` code, no project name. Spawn is always two-step; free
text is never taken as a project.

Allowlist (`MCP_BB_TARGETS_FILE`, deployment data):

```yaml
targets:
  - project: proj_example
    aliases: ["стан лэб", "station lab"]
    provider: claude-code
    model: ""
    effort: ""
    title_prefix: "Голос"
agents:
  - {aliases: ["опус", "opus"], provider: claude-code, model: claude-opus-5-6}
efforts:
  low: ["низкий", "быстро"]
prompt_rules: |
  Rules every worker gets.
```

`project` is a projectId, the exact project name, or `*` plus a name suffix
(for a name that must not appear in the repository); aliases are spoken names
(Russian here). Case endings and close misspellings match too; an ambiguous
name is refused, and the refusal lists the personal projects. `model` and
`effort` also accept the aliases from `agents` and `efforts`. `hub_target` is the alias
of the project on a hub node. The matcher is
`packages/rust/bb-targets`, shared with agent-host, which reads the same file. Empty `model` means the first allowed model, empty `effort` the
model's default level; explicit values are still checked against the plugin's
lists before any pending is stored. `title_prefix` ("Voice") prefixes the
thread title. `prompt_rules` is appended to the task; the
confirmation question and the thread title show only the task. agent-host
appends the same text in `agent_thread_start`.

### `time` (alarms, timers, reminders)

The group talks to `home.v1.SchedulerService` over the same Connect JSON API
as HA and Android; `ha-bridge` still plays the sound through
`script.alarm_start` / `schedule_announce` / `alarm_stop`. HA has no time
templates left: phrases go to the assistant, which calls these tools.

- `time_now()` is the first call for any time phrase: home local time
  (`MCP_TIMEZONE`), RFC3339 with offset, a human string and the IANA zone.
- Writes send `Time-Zone: MCP_TIMEZONE`; the server stores UTC, so the gateway
  never converts time itself.
- `alarm_set(at, label?, repeat?)` needs absolute RFC3339 **with offset**;
  `repeat` is `once`/`daily`/`weekdays`/`weekends`. A one-shot alarm is at
  most 7 days ahead and a past time is rejected. It creates the same
  `CreateSchedule` as HA (`SCHEDULE_KIND_ALARM`, `payloadJson="{}"`).
- `alarm_list`, `alarm_cancel` (disable), `alarm_delete`, `alarm_update`
  (keeps repeat and label; `expectedRevision` guards the race),
  `alarm_snooze` (9 min) / `alarm_stop` (without id they find the ringing
  alarm).
- `timer_set(seconds)` takes 1 to 604800. Without an id `timer_cancel` needs
  exactly one active timer, `timer_pause` exactly one running and
  `timer_resume` exactly one paused.
- `alarm_cancel`, `alarm_delete` and `timer_cancel` with `all=true` say how many
  were done and name the ones left when the scheduler refused some.
- `reminder_set(at, text)`, `reminder_list`: one-shot reminders. Texts and
  labels are limited to 200 bytes, the limit of the scheduler.

Answers always include the resulting local time or duration as speakable
text; scheduler errors become a short phrase without technical detail.

### `phone` (find phone, notify, list)

| Tool | What it does |
|---|---|
| `phone_find(reason?, name?)` | `solutions/phone-push` sends a **data-only** high-priority FCM message with no `notification` block. The app starts a foreground service: loud ring via `USAGE_ALARM` past silent mode and DND, vibration, a lock-screen activity with a stop button, auto-stop after 60 s. Works with screen off, in background and with the app killed: high-priority FCM allows the FGS start and nothing is drawn in the tray. |
| `phone_notify(title, body, deep_link?, name?)` | A normal notification on channel `home_notifications`; button and channel labels come from app resources, the server sends only text. |
| `phone_list()` | Names and ids of registered phones. Read only. |

`name` is the phone name as the owner said it. The gateway matches Russian
case forms and diminutives (e.g. «Стас», «Стаса», «телефон Стаса», «Стасику»
are forms of one name) against `GET /v1/push/devices` and passes the single
match's `deviceId`. With no name and one phone there is no question. A named
phone must match: another person's phone never rings even if it is the only
one; the speech says there is no such phone, lists the registered ones and
hints that the phone name is the name of the app token it registered with.
With several phones and no or an ambiguous name the tool returns the names
and one question; the assistant asks once and never guesses.

The send result is `{device:{id,name}, sent, failed, devices}`; device tokens
never reach speech or `details`. Tokens live in the scheduler
(`/v1/push/devices`); the FCM service account is `phone-push`'s only secret.

### `currency` (exchange rates)

Reads the internal API of `solutions/currency-bot`. `details.display` is a
Markdown subset for Telegram and the app (agent-host `/rates` shows it
without a model turn); `speech` is one plain phrase.

- `currency_latest()`: last USD/KZT and RUB/KZT snapshot. The spoken "buy" is
  the model's `sell` field (the best low quotes, the owner's price) and "sell"
  is `buy`, the same rule as the alerts.
- `currency_message()`: `GET /api/render`, the rates channel message;
  `details.html` is exactly the channel HTML (one formatter, in currency-bot).
  Sends nothing.
- `currency_history(period? | from+to)`: `hour`/`day`/`week`/`month` or an
  RFC3339 range up to 35 days; first → last, min/max/mean, change in percent
  per side; broken values are skipped.
- `currency_check()`: `POST /api/trigger`, a fresh scrape posted to the
  channel (not written to history).

## Voice routing (`/v1/voice/*`)

Only for the voice proxy in the same namespace.

| Route | Purpose |
|---|---|
| `POST /v1/voice/utterance {text, profile}` | Route one phrase. |
| `POST /v1/voice/result {threadId, afterSeq, waitSeconds}` | Long-poll `turn_result` (at most 25 s): `{status, speech}` or `{status:"running"}`. |
| `GET /v1/voice/state` | `{agentMode, threadId?}` for debugging. |

The agent tools, voice and the app panel start and follow agents through
`AgentWork` and `WorkList` (`../agent-host/crates/agent-work`).
`MCP_AGENT_WORK=bb` (default) uses the SSH bridge, `src/bb_work.rs`.
`MCP_AGENT_WORK=assistant` sends each call to `POST /api/agents/call` of the
assistant marked `agents: true`, with the API key the gateway already holds
(`src/agents.rs`). That assistant decides whether bb or the agent hub runs the
agent. The gateway therefore needs no enrolment, no channel key and no route to
the relay, and the owner grants access to one client. If the assistant is down,
agent calls fail; nothing falls back to bb. A model or effort is checked against
the list of the target before the pending start is stored. Steps for the switch:
[agent-host README](../agent-host/README.md#switch-to-the-hub-and-back).

Utterance routes, in order:

1. An exit phrase, matched whole, not as a substring (for example «выйди из
   режима агента», "leave agent mode") turns agent mode off and answers
   `route:"local"` with a spoken confirmation; the proxy does not forward it.
   It works in any profile.
2. A profile routed `assistant_agent_mode` with agent mode on: `send` to the
   active thread, `{route:"bb", threadId, afterSeq, speech}`. The proxy
   collects the late answer through `/v1/voice/result`. A bb error stays on
   `route:"bb"` with `ok:false` and a short phrase.
3. Otherwise `{route:"assistant"}`; the proxy calls the profile's instance.

`MCP_VOICE_PROFILE_ROUTES` maps profiles to `assistant` or
`assistant_agent_mode`; default and deployment:
`personal=assistant_agent_mode,work=assistant`. So `work` always goes to its
own instance, even with agent mode on, and agent mode is not reset. Agent
mode is in memory, one active thread, gone on restart: a routing hint, not
config. Text is capped at 2000 chars and rate limited; logs carry route,
profile, thread id and length, **never** the text.

## App APIs

Enabled by `MCP_APP_API=true`. Auth is an app token checked by the shared
`home-app-auth` against the scheduler snapshot (`/v1/access/snapshot`, cached
30 s, read with the scheduler service token). MCP and voice tokens get `401`
(realm `home-app`). The external route covers only `/v1/system/`,
`/v1/chat/`, `/v1/assistant/` and `/v1/instances`, never `/mcp`; see the
[deployment README](../../projects/home/kubernetes/mcp-gateway/README.md) and
`projects/home/kubernetes/ingress/routes/routes.yaml`. Without the
`Path(/v1/instances)` rule the request falls into the `ha-control` catch-all
and the app hides the instance switcher; `platform/ci/control_routes.test.mjs`
checks that every app route is covered.

Golden responses are shared with the Android `core/network` tests. Rebuild
with the `UPDATE_*_GOLDEN=1` env var below and copy the files into
`projects/mobile/android/core/network/impl/src/test/resources/fixtures/<area>/`:

| Area | Goldens | Rebuild |
|---|---|---|
| system | `crates/mcp-gateway/src/system/testdata/contract/` | `UPDATE_SYSTEM_GOLDEN=1 cargo test -p mcp-gateway --lib system` |
| chat | `packages/rust/home-chat/src/testdata/contract/` | `UPDATE_CHAT_GOLDEN=1 cargo test -p home-chat` |
| assistant | `crates/mcp-gateway/src/panel/testdata/contract/` | `UPDATE_PANEL_GOLDEN=1 cargo test -p mcp-gateway --lib panel` |

### System dashboard (`/v1/system/*`, module `system`)

A read-only aggregator for the app's System tab, in `src/system/`. There is
no separate service: the gateway already reads Prometheus, Alertmanager and
the push registry, and the dashboard is one more view of them.

| Route | Sources |
|---|---|
| `GET /v1/system/summary` | all sections and Alertmanager |
| `GET /v1/system/hosts` | PVE node exporter (`job="pve-node"`), pve-exporter (`job="pve-guests"`), `up` per scrape job |
| `GET /v1/system/k8s` | kube-state-metrics, cAdvisor |
| `GET /v1/system/devices` | Pulsar exporter (`job="station"`), `phone-push` (no tokens) |
| `GET /v1/system/hud` | all of the above, Flux, vzdump, TCP probes, Open-Meteo |

- Section cache 15 s with one shared refresh; 5 s per request, 8 s per
  section.
- A failing or missing source makes the section `unknown`; HTTP stays `200`.
  Levels: `ok < unknown < warning < critical`; overall status is the worst of
  measured sections and alerts. `Watchdog`, `InfoInhibitor` and
  `severity=none` are ignored. A stopped guest with autostart is `critical`.
- Numbers are JSON numbers; an unknown value is omitted, never `0`.
- Alerts are firing only: Alertmanager gets only fired rules, and the gateway
  takes `active` without silenced and inhibited.
- Guest memory: when node-exporter has a node whose `nodename` equals the PVE
  guest name (the K3s VM), used = `MemTotal - MemAvailable`.
  `pve_memory_usage_bytes` counts the guest's page cache as used and showed
  about 99%.

The HUD (`/v1/system/hud`) is one call for the
[wallpaper](../bulb/wallpaper/README.md); golden `hud.json`.

- Flux: `Ready=True` is fine. `Ready=Unknown`, or `Ready=False` with reason
  `DependencyNotReady`, `Progressing` or `Reconciling`, is `pending` and does
  not degrade status. Other `Ready=False`, or any non-ready longer than 15
  minutes, is `notReady` (`warning`). The reason comes from a separate
  kube-state-metrics metric (`gotk_resource_ready_reason`) so a reason change
  does not reset the alerts' `for:` on `gotk_resource_info`.
- Backup age: oldest of the latest vzdumps, over 30 h `warning`, over 72 h
  `critical`.
- No addresses in the answer: `MCP_HUD_PROBES`
  (`vpn=<host>:443,motion=<host>:8929`) are bare TCP connects with a 2 s
  timeout; only `up` is returned. The station's motion port opens nothing on a
  bare connect.
- Weather (`MCP_HUD_WEATHER=true`): place from `lat`/`lon` (rounded to
  0.01°), else `city` (Open-Meteo geocoder), else the gateway's external IP
  (`ipwho.is`). Forecast cached 10 min per place, geocoding a day; an error
  serves the previous value or drops `weather`. Bad parameters are `400`.
- The wallpaper is opened from `file://` (origin `null`), so only this route
  has CORS: `OPTIONS` without a token returns `204` with
  `Access-Control-Allow-Origin: *` and `Allow-Private-Network: true`; `GET`
  still needs a token. No cookies are used, so `*` grants nothing extra.

### Chat (`/v1/chat/*`, module `chat`)

For an assistant instance with an agent-host upstream, the gateway stores no
chat: the chat routes are proxied to agent-host with the instance key
(`src/shared_chat/proxy.rs`; a new route must be added to its list), SSE and attachments are streamed. Chats,
messages, attachments and STT live in the instance (`packages/rust/home-chat`,
decision 74); the goldens there are the contract. An unreachable instance is
`503 chat_upstream_unavailable`. Alert messages (`kind=alert`) are served only
to tokens with module `alerts`.

Two supervised background jobs:

- migration: the old `chat-<id>.sqlite` (plus `MCP_CHAT_DB` for the default
  instance) is opened read only and sessions, messages and media go to
  `/v1/import/chat/*`. On success `<file>.migrated` is written; on error it
  retries in 30 s. The old store is never deleted or written again;
- push: subscribes to the instance's `/v1/chat/events` and pushes each message
  whose `notifyVersion` is new since the relay started (title = instance name;
  for an alert, its icon and name). A later edit of the message keeps the old
  `notifyVersion`, so it is not pushed again.

Contract points the goldens do not show:

- `POST /v1/chat/messages` with the same `clientId` returns the same pair
  without a new turn, so the phone's offline queue can retry safely.
- SSE `delta` `offset` is in UTF-16 units (like Kotlin `String.length`); the
  client applies a delta only if it continues its text, otherwise it waits for
  the next `message`. A lagging subscriber is closed and reconnects with its
  `after`.
- The server sends no user-facing strings: errors are `{"code": "<key>"}`
  (the same field as Connect errors) and the app maps keys to resources.
- Voice attachments are `audio/wav` PCM 16 kHz mono 16-bit up to 4 MB, passed
  as is to the instance's Wyoming STT; the transcript is stored on the user
  message. Images (`jpeg|png|webp`, signature checked) reach the assistant the
  same way as Telegram photos.
- Alertmanager posts `warning|critical` alerts to `POST /v1/chat/alerts`
  (own bearer `MCP_CHAT_ALERTS_TOKEN_FILE`, realm `home-alerts`); the gateway
  forwards to the default instance. Card key is fingerprint + `startsAt`: a
  repeated group adds no card, `resolved` updates the same card, a re-fire
  after resolve is a new card. A reply to an alert card is a normal `replyTo`;
  the assistant reads the fingerprint and uses `infra_alert`, as in Telegram.
- Push (`phone-push`, deep link
  `home://chat/session/<id>/message/<id>?instance=<instance id>`): once per new
  firing alert (module `alerts`) and once per finished answer or announced
  post (module `chat`). Resolves, user messages and posts with `notify = false`
  are not pushed. An app that does not know `instance` opens the chat but does
  not scroll to the message.

### Assistant panel (`/v1/assistant/*`)

The read-only Assistant screen of the app, in `src/panel/`. Needs
`MCP_ASSISTANTS_FILE`; one panel per instance. No mutations, so no audit; a
source error gives `available=false`, never `5xx`.

| Route | Source |
|---|---|
| `GET /v1/assistant/agents` | agent threads of the last 24 hours, at most 60, from the chosen backend |
| `GET /v1/assistant/reports` | instance sessions (`source=telegram`, `api_server`) whose turn called `infra_report` or used the `report` skill |
| `GET /v1/assistant/voice` | instance `/v1/health` and voice sessions (`api-…`) |
| `GET /v1/assistant/toolsets` | instance `/v1/toolsets` |
| `GET /v1/assistant/skills` | instance `/v1/skills` |

Not there, and why:

- **Toggling memory, toolsets or skills.** The instance API is read only; the
  config is the instance overlay in Git, and a switch in the app would drift
  from GitOps.
- **Stopping an agent.** The plugin has `stop`
  ([bb-home-dispatcher](../bb-home-dispatcher/README.md)); the gateway needs a
  confirmed, audited tool first.
- **A bb agent's report.** `turn_result` needs the turn's `afterSeq`, which
  `status` does not return. Needs a "last finished turn" method.
- **Voice failures before the assistant.** voice-proxy refusals are not
  stored; only turns that reached the instance are visible.

### Instances (`/v1/instances`)

`MCP_ASSISTANTS_FILE` lists `default` and `instances.<id>` with `title`,
required `url` + `token_file`, and `agents` (show agent threads in the panel, and serve them when `MCP_AGENT_WORK=assistant`).
An instance with an unreadable key is skipped with a warning.
`GET /v1/instances` returns only the instances the token may use.
`/v1/chat/*` and `/v1/assistant/*` pick the instance by
`X-Assistant-Instance`, default `default`. The default instance needs module
`chat`, others `assistant:<id>` (the owner sees all); otherwise
`403 assistant_forbidden`.

## Configuration

Required: `MCP_AUTH_TOKEN_FILE`. Each group needs its backend:
`MCP_INFRA_CATALOG_FILE` (infra), `TELEGRAM_*_FILE` (report),
`MCP_BB_SSH_ADDR`, `MCP_BB_SSH_KEY_FILE` and `MCP_BB_KNOWN_HOSTS_FILE` (bb and
voice),
`MCP_BB_TARGETS_FILE` (`agents.act`), `MCP_SCHEDULER_URL` +
`MCP_SCHEDULER_SERVICE_TOKEN_FILE` (time and app APIs), `MCP_PUSH_URL` +
`MCP_PUSH_SERVICE_TOKEN_FILE` (phone), `MCP_CURRENCY_URL` +
`MCP_CURRENCY_TOKEN_FILE` (currency). The full list with defaults is in
`crates/mcp-gateway/src/config.rs`.

`MCP_TIMEZONE` is the home IANA zone for the scheduler `Time-Zone` header and
human-readable times; it is validated at load and tzdata is built into the
binary for distroless. `MCP_HUD_PROBES` accepts only `vpn` and `motion`.
`MCP_BB_TIMEOUT` is 1 to 60 s.

## Service catalog

Full neutral example: `testdata/catalog.example.yaml`. The parts that are not
obvious from it:

- A signal's PromQL must describe the **bad** state (`up{job="x"} == 0`):
  any non-empty result counts as firing. Only `status: true` signals enter
  `infra_status`; the rest show in `infra_service`.
- `title` replaces the first alias in all human-readable places; `group` sets
  the report section (ordered by `group_order`); `host_title` keeps a raw
  external address out of speech. If set, none may be empty.
- `ignore_workloads` (`namespace/Kind/name`, exactly three parts, no
  duplicates) lists workloads that exist on purpose but are not services, such
  as K3s system DaemonSets.
- `ignore_alerts` (case-insensitive) lists always-firing alerts
  (`Watchdog`, `InfoInhibitor`). `infra_status` moves them to
  `details.ignoredAlerts` and does not speak them; `infra_alert` and
  `infra_service` still show them.
- `checks:` declare external probes (`tcp`, `http` with `auth: none|ha`,
  `ha_state`, `ha_template`, `ha_unavailable_summary`); hosts and URLs come
  from the catalog (rendered at deploy). They run eight at a
  time, 3 s each, and end with the timeout of the calling tool; without `MCP_HA_URL` and token the `ha_*` checks are
  `skipped`, not failed. `http` never returns the body.
- Validation: unique `id`, at least one alias; `k8s` needs namespace and a
  supported workload kind; `external` forbids workload, restart and pod logs;
  `restart.allowed` needs a `warning`; `loki` needs a selector.

## Security

- Read only plus one mutation: the rollout restart annotation patch. Targets
  come only from the catalog, never from free text. Restart is always two-step
  with the confirmation held on the server (TTL 90 s, one at a time).
- bb: SSH by key to a forced command only, one JSON on stdin, no shell, no
  arbitrary methods. Only `personal` projects from `bb-targets.yaml`.
- Voice: its own token, only `/v1/voice/*`; bb errors for `work` never fall
  back to the personal instance; speech text is never logged.
- Logs and reports go through redaction (bearer/Authorization, `token=`,
  `password=`, JWT, long hex/base64). Mutations are audited as JSON logs
  (`event=action`) and `mcp_gateway_actions_total{action,target,outcome}`.
- TLS: the workspace `reqwest` has no built-in roots, so external HTTPS
  clients load the system PEM bundle through `packages/rust/home-tls`
  (`SSL_CERT_FILE`, else `/etc/ssl/certs/ca-certificates.crt`). The
  Kubernetes client trusts **only** the service account CA.
- RBAC, NetworkPolicy and TLS are decided by the deploying project.

## Build and tests

```bash
cargo test -p mcp-gateway
bazel test //solutions/mcp-gateway/... //projects/home/kubernetes/mcp-gateway/...
bazel build //solutions/mcp-gateway:mcp-gateway_image
```

The image is a static `x86_64-unknown-linux-musl` binary on digest-pinned
distroless static; `rust_service_image` applies the musl transition itself.
Tests are hermetic: fake HTTP backends, a built-in fake SSH server for bb, a
fake dispatcher for voice, frozen MCP fixtures in
[`testdata/contract`](testdata/contract/README.md).
`tests/deploy_contract.rs` checks the tracked catalog and bb allowlist with
the real validators.
