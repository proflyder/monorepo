# agent-host

A thin assistant shell around an unmodified CLI agent. It has no model loop
of its own: it runs the official CLI binary as a child process, hands it a
turn and turns its event stream into neutral `Event`s. No direct model API
calls, no SDK, no spoofed headers or identifiers. The CLI login token reaches
only the child's environment through `env_passthrough`; the shell never reads,
parses or logs it.

Parts: core, runners `cli-stream`, `cli-rpc` and `fake`, contract tests,
permission isolation, session store and shared chats, HTTP API, Telegram,
egress proxy, smoke and image. Instance deployment:
[`projects/home/kubernetes/agent-host`](../../projects/home/kubernetes/agent-host/README.md).
Scheduled watches with Telegram cards, proposed replies and the write tool
policy: [WATCHES.md](WATCHES.md). Manual runs, config reload and app
delivery: [WATCH-RUNS.md](WATCH-RUNS.md). Tracks: below.

Example configs: `config.example.yaml` (work instance, cli-stream) and
`config.home.example.yaml` (personal instance, cli-rpc). Subcommands:
`agent-host serve | check | login | cli | smoke | turn | compact`.

## Runner contract

The `Runner` trait (`src/runner.rs`) has `capabilities`, `start`, `resume`,
`session`, `turn`, `cancel`, `commands`, `command`, `shutdown`. Invariants:

- Exactly one terminal event per turn (`Completed` or `Failed{kind}`). The
  final text is the last agent message. `TextDelta`s carry every message of the
  turn, so with text before a tool call their sum is longer. Failure kinds: `rate_limited`,
  `auth`, `agent`, `crash`, `timeout`, `cancelled`, `protocol`. No automatic
  retries.
- A second turn on the same session waits for the first one and for its CLI
  process to exit (up to `turn_timeout_ms` + `cancel_grace_ms`), then `Busy`.
- `command` occupies the session like a turn.
- `forget` drops what the runner keeps for a deleted session: the table entry
  and the warm process. A session with a turn in flight goes when the turn ends.
- `generation` supports rotation: a new session of the same conversation is
  `generation + 1`.
- `TurnInput.quoted` (e.g. a Telegram alert) is rendered at the start of the
  turn as a quote when the channel sets `quote_context`.
- When the CLI assigns its own session id (`cli-rpc`), the shell keeps its own
  id as the key and stores the agent's in `native_id`.

Runner commands exposed to channels are only those that work without the
interactive TUI; a channel narrows them with `allow_commands` and
`deny_commands`.

| Runner | Command | How |
|---|---|---|
| cli-stream | `compact`, `context`, `usage` | a normal turn with `/<name> <args>`; an empty result is reported as done |
| cli-rpc | `compact` | `thread/compact/start`, wait for `thread/compacted` or a `contextCompaction` item |
| cli-rpc | `model` | `model/list`; with an argument, a per-session `model` override in `turn/start` |
| cli-rpc | `status` | current model and `account/rateLimits/read` windows |

cli-stream cannot switch models: in headless mode `/model` does not change a
running process.

## Instance config

Any number of instances; `instance` is part of the session id and
`state_dir` holds its state. Notes beyond `config.example.yaml`:

- Persona, context files and the channel prompt are joined into
  `state_dir/prompts/<channel>.md`.
- `mcp_servers.<name>.token_env` names a variable; the shell never touches the
  value. Headers are a literal, `${NAME}` or `Bearer ${NAME}`.
- A channel's allowlist is built from `toolsets` and `allow_tools`;
  `deny_tools` and `process.default_deny_tools` always win.
- `builtin_tools` per channel defaults to none, and each one must pass the
  channel policy.
- `watches`, `account_connectors`, `cli_config_files`, `write_tools`,
  `tracks`, `commands`, `cli` are top-level blocks, not inside `runner`, so an
  old image skips them instead of failing (see below).
- Binary, model, flags and environment live only in config (values and
  deployment secrets), never in code.

CLI arguments are groups of templates with placeholders (`{session_id}`,
`{mcp_config}`, `{allowed_tools}`, `{server_tools}`, ...). A group is dropped
whole when its placeholder is empty, so an empty allowlist never becomes
`--allow ""`. The exception is `{builtin_tools}`: an empty set is passed as an
explicit empty string, meaning "no built-in tools".

Validation rejects args and params matching `forbidden_arg_patterns`
(default `dangerously`, `skip-permissions`, `bypass`; an empty list is not
allowed), so permission bypass cannot be turned on, unless
`guarantees.full_access: true`.

### Forward compatibility

The instance config arrives from `develop` before the image. An unknown field
does not crash the process: it is dropped, `config_field_ignored` goes to
stderr and `/health` lists it in `config.ignored_fields`. The exception is
sections that control permissions and isolation (`runner`, `channels`,
`mcp_servers`, `toolsets`, `egress`, `bb`): an unknown field there is still an
error, so a new security setting never silently disappears on an old image.

The workspace overlay is strict, except `watches[]` entries (including
`followup` and `actions[]`): unknown fields there are dropped with
`overlay_field_ignored` and listed with an `overlay.` prefix.

## Permission isolation

`runner.guarantees` is required for `cli-stream` and `cli-rpc`; the config
does not load without it. `src/isolation.rs` refuses an instance where
isolation is not ensured:

- `arg_groups` must appear verbatim in the base args: "deny anything not
  allowed without asking", user and project settings sources off, strict MCP
  config. For `cli-stream` one group must contain `{builtin_tools}`.
- `params` (`cli-rpc`) must match `thread_params` (approval policy,
  read-only sandbox).
- `config_dir_env` and `HOME` must be absolute paths inside `state_dir` set in
  `process.env`, never inherited from the host. Directories are created 0700.
- `cli-rpc` with MCP servers: `mcp_server_args` must contain
  `{server_tools}`, the exact allowed tool list. This CLI does not route MCP
  calls through approval. Exact names and `mcp__<server>__*` without deny pass
  as is; for a partial pattern or a per-server deny the shell asks the server
  `tools/list` (cached 5 min) and passes the exact list. If the server
  does not answer, the last known list is used. Without one the server is
  closed, and the process is not kept after the turn, so the next turn asks
  again.

Verified live on 2026-11-28: with the guarantee flags and an empty built-in
set the stream-json CLI had no file search or web, and an MCP tool outside the
allowlist was denied before reaching the server; the app-server CLI denied
shell through approval and, with `{server_tools}`, did not see tools outside
the allowlist at all. An isolated settings directory cannot log in locally
(subscription login is tied to the default directory); in deployment login
uses a token from the child's environment.

### Full access (`guarantees.full_access`)

`full_access: true` is the owner's explicit decision to give the CLI all
built-in tools without approvals inside the pod. The deny-unlisted groups,
`{builtin_tools}` pinning and `forbidden_arg_patterns` are then not required.
Still required: `config_dir_env` and `HOME` inside `state_dir`, no secrets
overriding the CLI env, `{server_tools}` for `cli-rpc` MCP servers, `params`
matching `thread_params`, channel policy for `builtin_tools`.

The trade-off: the CLI gets shell, files and web, so the security boundary is
the pod, not the CLI: egress allowlist and NetworkPolicy, separate namespace
and PVC per instance, no service account token or RBAC, Telegram for the owner
only. Anything mounted in the pod (MCP secrets, CLI account, bb key) can be
read by the model and sent to allowed egress hosts.

### CLI helper binaries

`process.feature_helpers` is a start check: agent-host runs the CLI with
`list_args`, reads `<feature> <stage> <true|false>` lines and, for each
enabled feature in `helpers`, requires the named executable next to
`process.program`. A missing file stops the instance at start instead of
failing every MCP call. Feature and file names live only in config.

## cli-stream

- Cold (`process: cold`): one process per turn; `new_session` groups with our
  `{session_id}` first, `resume_session` after. The prompt goes through stdin.
  The result is returned on the `result` event and the process exit is
  collected in the background: the CLI exits about 2.5 s after `result`, and
  waiting for it made a cold turn take 5.5 s instead of about 2.3 s.
- Warm (`process: warm`): one long-lived process per session (stream-json
  input), stopped after `idle_timeout_ms`; after cancel, timeout or crash the
  next turn starts a new process with resume. So does a turn that finds its
  idle process dead, in cli-rpc too.
- The context size for compaction is the usage of the last main-loop message;
  `result.usage` sums every model call of the turn and is only used for cost.
- MCP: `state_dir/mcp/<channel>.json` with the channel's servers only; the
  token is written as `${TOKEN_ENV}` and the CLI substitutes it.
- `permission_denials` in `result` become `ToolDenied`.
- Cancel and timeout: SIGINT to the process group, SIGKILL after
  `cancel_grace_ms`.
- A changed prompt needs no extra work here: `{system_prompt_file}` is passed
  on every process start, resume included, and warm processes do not outlive
  the agent-host process that rendered the prompt.

## cli-rpc

For a CLI with a long-lived JSON-RPC app-server over stdio. The protocol was
checked against the schema the CLI itself emits
(`app-server generate-json-schema`).

- `initialize` → `initialized` → `thread/start` or `thread/resume` with the
  `native_id`; `turn/start`; notifications of other threads are skipped.
  `inputTokens` in `thread/tokenUsage/updated` already includes
  `cachedInputTokens`.
- Tools are normalised to policy names: `mcp__<server>__<tool>`, `shell`,
  `edit`, `web_search`, `dynamicToolCall`.
- Server requests: command and file-change approvals are decided by the
  channel policy; `item/permissions/requestApproval` gets an empty permission
  set; MCP elicitation is accepted only for the channel's servers;
  `item/tool/requestUserInput` gets empty answers; anything else `-32601`.
- Cancel is `turn/interrupt`, then the process stops after `cancel_grace_ms`.
  A cancel that arrives before the `turn/start` response waits for the turn id,
  so the turn is always interrupted; notifications of another turn are skipped.

### Prompt changes in live sessions

The app-server keeps the developer instructions a thread was started with:
`thread/resume` accepts new ones, but the model does not see them until the
next compaction (checked on CLI 0.172.0). So each session stores a fingerprint
of its rendered prompt (`SessionHandle.prompt`), and a mismatch is handled by
session kind:

- the speaker session rotates to a new generation and the recap carries the
  last turns;
- any other session keeps its thread. After `thread/resume` agent-host sends
  the new prompt once through `thread/inject_items` as a developer message that
  replaces the earlier instructions. The history stays; the old prompt also
  stays in the context until compaction drops it. A refused injection is logged
  as `prompt_not_replaced` and retried when the next process opens.

A session without a fingerprint (created by an older release) counts as
changed. The fingerprint covers the prompt files and the `tool_hints` block,
not the tool list fetched from the servers, so a server that is down or gains a
tool never rotates a session.

### Tool hints

The CLI defers MCP tools: without help the model first searches `ALL_TOOLS`
for the name and schema, which costs a model step. `tool_hints` puts the
callable signatures into the prompt:

```yaml
tool_hints:
  intro: Call these directly through exec.
  call: "tools.mcp__{server}__{tool}({args})"
  server_chars: 4000
  servers:
    home: [HassTurnOn, HassTurnOff]
    music: []
```

- The list is built from `tools/list` when a process opens, and only from tools
  the channel policy allows, sorted by name.
- `servers` narrows a large server to the named tools; an empty list hides it.
  `server_chars` caps each server's block. Tools that are not listed still work
  through the CLI's own search.
- Servers are asked in parallel with a 3 s limit. One that fails is left out and
  not asked again for 60 s.
- Only `cli-rpc` supports the block; other runners reject it.

## Latency

```bash
cargo build -p agent-host
target/debug/agent-host turn --config <instance.yaml> --channel <name> \
  --conversation bench-$(date +%s) --repeat 5 "Say hi."
```

Prints `first_event_ms`, `first_text_ms`, `total_ms` per turn. Measured on
2026-11-28 with a short answer: cli-stream cold about 2.1 to 2.5 s, warm
follow-up turns 0.7 to 1.0 s; cli-rpc cold about 5 s, warm follow-ups 1.4 to
2 s. About 1.5 s of a cold turn is process start and session load. Voice with
a budget of a few seconds needs a warm process.

## HTTP API

`agent-host serve --config <instance.yaml>`. The bearer key comes from
`api.key_env`; without it the service does not start. Only `/health` and
`/v1/health` are open. Request body up to 12 MiB. Response shapes are a
contract: `tests/api.rs` runs the real clients against the service (the
mcp-gateway panel `RelayClient` and voice-proxy's `Proxy`); app chats are
`home-chat`.

Main routes: `/v1/models`, `/v1/capabilities`, `/v1/skills`, `/v1/toolsets`,
`POST /v1/chat/completions` (SSE with `stream: true`), `/api/sessions` CRUD
and `POST /api/sessions/{id}/chat/stream`, `/api/watches` and
`POST /api/watches/{id}/run`, the session command palette and header
(`/v1/chat/sessions/{id}/commands|header`), `POST /v1/chat/sessions/{id}/run`
and `POST /mcp/watches` (built-in `watch_list`/`watch_run` with its own
token). The `/api/chat/...` palette and header paths remain for old app
builds; the app uses `/v1/chat/...` because mcp-gateway proxies only that
prefix.

Chat completions are stateless on the client side: each request carries the
whole history. The shell keeps a continuation key (UUIDv5 of the history plus
the last answer); a request with the same history continues the same session
and warm process, and only the new message goes to the CLI. Otherwise a new
session starts and prior messages go into the first turn as text. Completion
sessions are listed with `source=api_server` and deleted after 30 days without
a turn. A turn error is returned as the answer text; the non-stream response
also carries `agent_failure: {kind, message}`. Owner-facing failure texts have
one table, `FailureKind::text`, used by completions, the speaker, the app
stream and Telegram. The shared chat stores only an error key, so the kind of
the last 64 turns, with the state of their write tool, is kept in memory
(`src/outcomes.rs`).

`system_message` in `chat/stream` is ignored: the channel prompt comes from
config. Images in messages are not passed yet.

## Shared chats

The instance's SQLite (`chat.database`, default `state_dir/chat.sqlite`) and
media (`chat.media_dir`) are the only source of its chats. The logic is the
shared crate [`packages/rust/home-chat`](../../packages/rust/home-chat).
agent-host serves its `/v1/chat/*` under the same bearer key; the app reaches
it through the mcp-gateway proxy, Telegram and voice in process.

- Turns of one session from any channel run one at a time in arrival order;
  different sessions run in parallel. `Busy` never leaks out. Stop waits until
  the runner has really cancelled the turn.
- `Host::turn` waits for a free session (up to 10 min, or the watch run's
  `timeout`). A runner session stays busy until the previous cold CLI process
  exits, and an idle warm process with the same id is stopped before a cold
  start; otherwise the CLI fails with "Session ID … is already in use" (seen
  on the shared `session: tracks` where a scheduled run meets `/run`, a button
  or a chat turn).
- `POST /v1/import/chat/conversations` and
  `PUT /v1/import/chat/attachments/{id}` import history from mcp-gateway.
  Re-import is idempotent; an unfinished answer is imported as interrupted.
  The prefix is outside `/v1/chat/` on purpose, so the gateway proxy does not
  pass it.

### Alerts session

`chat.alerts: {title}` creates the system session `home-app` (the id of the
old main chat, so history and cards survive), pinned second, never deleted or
archived. Only with this block is `POST /v1/chat/alerts` served; otherwise
404. The gateway forwards alerts only to the default instance, so only
`personal` has it.

`chat.alerts.telegram_chat` (`-100…` id or `@username`) also posts alerts to
a Telegram channel; without it agent-host sends no alerts to Telegram.

- One head post per alert fingerprint. Every later change (resolved, firing
  again, severity, update) is a comment in the post's thread, and the head is
  edited in place.
- The thread is the channel's linked discussion group
  (`getChat.linked_chat_id`). The bot finds the automatic forward of the head
  (`is_automatic_forward` + `forward_origin.message_id`) and replies to it; it
  never leaves that group and ignores messages there. No group, bot not in it,
  or no copy within 10 s: the reply goes to the head in the channel itself;
  the reason is in `/health.alerts.threads`.
- Formatting, splitting and plain-text fallback as for watch cards. No
  buttons; the runbook is a link.
- Channel unavailable: the head goes to the owner plus one error message,
  repeated only after a post to the channel succeeds and it fails again (flag
  in SQLite). The channel is checked again before a new head, at most once a
  minute.
- An update counts as delivered when the head edit or the comment succeeds.
  At start, after lost events and every minute the relay compares the last 50
  alerts of the past 24 h with what was delivered and sends what is missing.
  An alert that fired and was resolved before any delivery is not sent.
- Fingerprint → head and post → copy mappings live in SQLite on the PVC.
  Changing `telegram_chat` applies on config reload without restart.
- Code: `src/alert_relay.rs`, `src/threads.rs`; tests: `tests/alert_chat.rs`.

### Speaker session

`chat.speaker: {title, channel, context_turns}` creates the system session
`speaker`, pinned first, never deleted or archived
(`409 chat_session_protected`). Without the block the session is archived at
start and deleted like any other. All voice of the instance
(`POST /v1/chat/completions` from voice-proxy and HA) is written into it: only
the last user message goes into the turn, the caller's `system` and history
are ignored (prompt and tools come from `chat.speaker.channel`, default
`api.completions_channel`, with its warm process). A failure after the first
words is spoken as one more sentence.
Writing to this session from the app or Telegram uses the same voice channel.

Long history stays out of the voice turn: after `context_turns` turns the
next one opens a new CLI session (generation + 1, key `speaker-g<N>`) and its
first message is a short recap of the last `context_turns` exchanges, each
line cut to 300 chars. The recap is built without a model call to save the
answer budget. The CLI session therefore always holds between `context_turns`
and `2 × context_turns` exchanges; the full history stays in the chat. A CLI
session that was never established, for example because the first turn after a
rotation failed, gets the recap again. The previous generation is deleted after
the first completed turn of the new one.

A request with the `x-agent-host-probe` header (smoke) bypasses the speaker
session: a real turn on `api.completions_channel` in a separate `chat_*`
session that is deleted right after the answer.

## Telegram

Block `telegram`: `token_env`, `owner_id_env` (exactly one numeric id),
`channel`. Long-poll `getUpdates` with
`allowed_updates: [message, callback_query]`; the offset is in SQLite.

- Only the owner's private chat is served: `from.id` and `chat.id` equal the
  secret id and the sender is not a bot; buttons too. Everything else is
  ignored silently; the bot leaves groups, supergroups and channels.
- Telegram is a window into the shared chats. The active chat is stored on
  the server; `/chats` lists chats as buttons, `/new` creates one (visible in
  the app at once), `/cancel` stops the current answer. Messages sent during a
  turn queue up.
- Every bot message with an answer or a `/run` summary is linked to its chat
  for 90 days (`bot_messages`). A quoted reply to it and its suggestion
  buttons continue that chat; the active chat does not change. Text without a
  quote goes to the active chat.
- The answer starts as `…` and is edited as deltas arrive (at most every
  `edit_interval_ms`); long answers split at 4000 chars.
  If the last edit fails twice, the answer is sent as new messages.
- On a 429 the client waits `retry_after` and tries again, up to three times;
  a wait over 30 s counts as a failure.
- `/sync`, local commands and worker buttons run beside the poll loop, so
  other messages are answered meanwhile. A second `/sync` is refused while one
  is running.
- While a turn runs, typing is sent again every 4 s and pending text is shown,
  also during a long tool call.
- Voice, audio and video notes get a polite refusal.
- The bot registers its menu at start: `deleteMyCommands` for `default`,
  `all_private_chats`, `all_group_chats` (removes menus left by earlier token
  owners), then `setMyCommands`. Order: `/new`, `/chats`, `/cancel`,
  `/login` (plus `/run`, `/watch`, `/sync` when watches and tracks exist),
  runner commands, then channel skills from `skills.commands`. `/help` lists
  the same menu. Bot API errors are logged and
  the bot keeps running.
- A runner command runs through `command` in the active chat; skill commands
  and other `/...` go into the turn as text.

### Local commands

Top-level `commands` call a tool of an instance MCP server directly, without
a model turn:

```yaml
commands:
  - name: rates
    description: "Курсы валют; /rates day|week|month — сводка"
    server: infra
    tool: currency_message
    arg_tool: currency_history
    arg: period
```

The description is the Russian menu text ("exchange rates; /rates
day|week|month for a summary"). Without an argument `tool` is called with
`{}`, with one `arg_tool` (or `tool`) gets `{<arg>: "<text after the
command>"}`. The answer is `structuredContent.details.display`, else
`speech`, else the result text. If the result has `details.html` (ready
Telegram HTML), it goes to Telegram unchanged and to the app without tags.
Errors give one short message; details only in the log
(`local_command_failed`).

## Egress

Block `egress`: `listen` (loopback only), `allow_hosts` (exact names or
`*.suffix`), `allow_ports` (default 443). agent-host runs a CONNECT proxy; the
Telegram client uses it, the CLI uses it through `HTTPS_PROXY`/`HTTP_PROXY`,
and validation requires `process.env` to point there. Denials go to stderr as
`egress_denied`. The cluster NetworkPolicy still allows only DNS and public
443; the proxy is a domain layer on top.

A CLI that needs a host outside `allow_hosts` does not fail at once: it
retries until `turn_timeout_ms`. Look for `egress_denied`.

## CLI login

`runner.login`: `args` is the CLI's own interactive login subcommand,
`credentials_file` the file where the CLI keeps its account (inside the
`config_dir_env` directory). The shell holds no long-lived CLI tokens: the
CLI stores and refreshes its account and the shell never reads it.

- `agent-host login --config <instance.yaml>` runs the CLI login with the
  same env, settings dir and working dir as turns, attached to the user's
  terminal. The browserless flow prints a link and takes a code back.
- `serve` and `login` set `umask 077`.
- `cli_config_files` merges keys into a settings file the CLI also writes. The
  file is replaced by a rename and only when a key differs; a file that is not
  a JSON object is an error, never overwritten.
- `LoginState` is `required` when the credentials file is missing or a turn
  failed with `auth` after its last change, `ok` otherwise, `unknown` without
  a `login` block. A completed turn clears the failure. The kind of a failure
  comes from the CLI's own error field; the message text is a fallback. `/health` shows it, smoke skips the turn on `required`, and
  Telegram tells the owner.
- Concurrent token refresh is serialised by the CLI itself (a lock file in
  the settings dir, seen in CLI 2.1.326); the shell adds nothing. Recheck when
  the CLI version changes.

`agent-host cli --config <instance.yaml> [--channel <name>]` starts the
interactive CLI with the turn environment, the channel's MCP servers and
policy, `mcp_env_dir` secrets included, and the workspace as working dir. Its
`cli.args` pass the same `forbidden_arg_patterns` check and may use
`{instance}`, `{channel}`, `{state_dir}`, `{model}`, `{reasoning}`,
`{allowed_tools}`, `{denied_tools}`, `{builtin_tools}`,
`{system_prompt_file}` and, on cli-stream, `{mcp_config}`; an unknown name is a
config error. `agent-host login` gets no MCP secrets.

### Login from Telegram and notifications

- Runners report MCP server status (`connected`, `needs_auth`, `failed`):
  cli-stream from `system/init`, cli-rpc from
  `mcpServer/startupStatus/updated` (`reauthenticationRequired` means
  `needs_auth`). The owner is notified once per cause, again only after
  recovery.
- `/login` runs `runner.login.args` without a terminal; output without escape
  sequences is sent to the owner in batches (700 ms pause), and while login
  runs any owner text goes to the CLI's stdin as the confirmation code. The
  process stops after 15 minutes.
- `/login <server>` does the same for an MCP server with
  `mcp_servers.<name>.login.args`. Without it the bot suggests
  `mise run assistant:cli <instance>`: a localhost-redirect login cannot be
  completed from Telegram.
- `/health` returns `auth: {cli, mcp: {<server>: <status>}}`; mcp-gateway
  passes it to the app panel.

## Workspace

Block `workspace` attaches an external git repository with everything about
the instance's purpose. The monorepo keeps only the mechanics; working
content arrives at runtime from the clone and secrets.

```yaml
workspace:
  url_env: AGENT_HOST_WORKSPACE_URL
  token_env: AGENT_HOST_WORKSPACE_TOKEN
  branch: main
  refresh_interval_s: 600
  max_age_s: 900
  overlay: .agent-host/instance.yaml
```

- Credentials in the URL are rejected. `branch_env`, if set and non-empty,
  replaces `branch`: the branch belongs to the deployment, not the monorepo.
  `refresh_interval_s` is at least 30; a turn refreshes first if the last
  check is older than `max_age_s`.
- The clone is `<state_dir>/workspace` on the PVC. Refresh is `git fetch
  --depth 1` into `refs/remotes/workspace/head`, `reset --hard`,
  `clean -ffdx`: local edits and untracked files are removed. Git calls are
  serialised.
- The CLI working dir is the workspace root (unless `process.working_dir`),
  so the CLI finds the repo's `CLAUDE.md`/`AGENTS.md` itself.
- The token never reaches a URL, argv or log: git runs with an empty env,
  `credential.helper=`, `GIT_TERMINAL_PROMPT=0`, and `GIT_ASKPASS` points at
  the agent-host binary itself, which sees `AGENT_HOST_ASKPASS` and prints the
  user name or the token from `AGENT_HOST_ASKPASS_TOKEN` (env of the git
  process only). Git errors are cut to the stderr tail with the token
  replaced by `[redacted]`.
- `/health` shows branch, commit, time, `stale` and error. Without network at
  start the previous clone is used; with no clone the instance runs on the
  base config.

### Workspace overlay

The overlay YAML only adds to the base config. Paths are relative to the
workspace root and cannot leave it (`..`, absolute paths and outward
symlinks are rejected). Unknown keys are errors.

```yaml
persona_file: assistant/persona.md
context_files: [assistant/glossary.md]
mcp_servers:
  tracker:
    url: https://mcp.example.com/mcp
    headers:
      Authorization: Bearer ${TRACKER_TOKEN}
      X-Tenant: ws-repo
    description: example tracker
toolsets:
  tracker-read: ["mcp__tracker__get_*", "mcp__tracker__search_*"]
channels:
  telegram:
    prompt_file: assistant/prompts/telegram.md
    toolsets: [tracker-read, bb-threads]
    deny_tools: ["mcp__tracker__get_secret*"]
skills:
  dir: assistant/skills
  enabled: [summary]
egress_hosts: [mcp.example.com]
bb:
  project: ws-project
  provider: provider-a
  model: model-x
  reasoning_level: medium
  machine: work-mac
```

| Key | Merge |
|---|---|
| `persona_file`, `context_files` | appended to the system prompt after the base persona |
| `mcp_servers`, `toolsets` | new names only; `agents` and base names are taken |
| `channels.<name>` | existing channels only; `prompt_file` is appended, lists are extended |
| `skills` | `dir` only if the base has none; `enabled` extended |
| `egress_hosts` | extend `egress.allow_hosts` (needs a base `egress`) |
| `bb` | replaces the given `bb.defaults` fields |
| `agents` | only `target`, the project on the hub |
| `tracks` | `tools`/`connectors` extended; `worker_prompt`, `refresh_watch`, `github` replaced (needs a base `tracks`) |

A header value `NAME` must be a key of the instance secrets
(`mcp_env_dir`); any other `$` is rejected. The overlay cannot set `runner`,
`process`, args, `builtin_tools`, `turn_params` or `guarantees`: the schema
does not know them. After merging the whole config passes the same
`validate` as the base.

An invalid overlay is not applied: the instance runs on the base with the
workspace as working dir, `/health` shows `instance.overlay.state: invalid`,
and the owner gets one Telegram message per new error. After a background
refresh a changed overlay is validated again: invalid keeps the running config
(`pending_error`); valid sets `restart_pending` and the process exits once no
turns are active, but after at most 120 s of waiting (watch and tracks
schedulers do not count as turns). Open API connections drain for at most
10 s; Kubernetes restarts the pod with the new overlay. The fingerprint covers
the overlay and the files it references; other workspace files (instructions,
skills) are seen by the CLI at once, without restart.

## Account connector self-healing

After several hours the CLI sometimes stops exposing account connectors
(`connectors:` of watches and tracks) while local MCP servers are fine.
Restarting the CLI processes fixes it, so `Host` checks every turn of a
channel with non-empty `connectors`:

- the tool list from `init` (`tools_reported`) is compared with the channel
  patterns grouped by server (`mcp__<server>__*`, a `claude_ai_` prefix is
  dropped in the label);
- if a group is missing, the turn is cancelled before the model works, the
  runner stops warm processes (`Runner::recycle`) and the turn is retried once
  on a fresh process;
- still missing: one error naming the missing groups, no blind turn;
- healing at most once per 10 minutes; inside that window a turn with a
  missing connector gets the same error at once;
- a watch answer with `tool_missing` or "no tool" also marks the group
  missing and triggers healing under the same limit.

`/health` shows `connectors.groups.<group>` and `connectors.healed_at`; logs
`connector_missing` and `connector_healed`. Events are buffered until
`tools_reported`, so a cancelled turn reaches neither the client nor the
history, and only one `user` record remains.

## Idle session compaction

```yaml
compaction:
  enabled: true
  interval: 15m
  idle: 15m
  threshold: 0.30
  context_window: 200000
  session_files: /data/cli-config
```

Every `interval` agent-host walks all store sessions and compacts those with
no turn running, idle for at least `idle`, whose last turn context
(`input + cache_read + cache_write`) exceeds `threshold` of the context
window. Compaction uses the runner's own mechanism (`Runner::compact`) and
only for established sessions; nothing is written to the store or channels.
The context counter is reset after compaction, so a session compacts again
only after new turns. A session whose compaction failed is tried again after
2, 4, 8 … intervals, at most a day apart (`postponed`). Deleting a session
deletes its counters. `/health` has a `compaction` block.

The window is never guessed. Sources in order:

1. `compaction.context_window`, an explicit override (unset by default);
2. the window the runner reported for this session: cli-stream
   `modelUsage.<model>.contextWindow` in `result` (the model with the largest
   input), cli-rpc `tokenUsage.modelContextWindow`;
3. the window another session reported for the same model;
4. cli-rpc only: the CLI model catalog `<root>/models_cache.json`,
   `context_window * effective_context_window_percent / 100`. The CLI computes
   `model_context_window` the same way and writes `null` when it does not
   know the model; without the catalog such a session stayed
   `window_unknown` forever.

Sessions with no turn since deploy, or with no window or model, are
backfilled at start and on each sweep from the CLI's own session files on the
PVC (`cli_stream/session_files.rs`, `cli_rpc/session_files.rs`); the root is
`compaction.session_files`, default the `config_dir_env` value.

`agent-host compact --config <instance.yaml> --all [--dry-run]` runs in the
pod and calls `POST /api/compaction/run` of the running server, so busy
sessions are respected. It prints a table with a decision per session.

## Instance MCP secrets

`mcp_env_dir` is a directory where each file is a variable; in the cluster it
is a mounted Secret from an OpenBao path. Values reach only the child CLI's
env, never agent-host's env or `Debug`. Names outside `[A-Z_][A-Z0-9_]*`,
files over 64 KiB and keys that would override the CLI env (`HOME`, `PATH`,
`*_PROXY`, `LD_*`, `SSL_CERT_FILE`, the settings dir, `process.env` and
`env_passthrough` keys) are skipped and listed by name in `/health`.

cli-stream writes headers into the CLI's MCP config as is and the CLI
substitutes `${NAME}`. cli-rpc passes `Authorization: Bearer ${NAME}` as
`{token_env}`, other `${NAME}` headers as `{env_http_headers}`, literals as
`{http_headers}`; validation requires `mcp_server_args` to use them when such
headers exist.

## Inline skills

A CLI without a file-reading tool spends a shell step on each `SKILL.md`, and
the runtime image has `sh` but no `cat`. With `skills.inline: true` the bodies
of the channel's skills go into its system prompt, and `skills_link` points at
an empty read-only directory in `state_dir`, so the CLI does not offer the same
skills again.

## Coding agents

Block `bb` enables the built-in MCP server `agents` on loopback:

```yaml
bb:
  listen: 127.0.0.1:8650
  address_env: BB_SSH_ADDR
  key_file: /run/secrets/agent-host/bb-ssh/id_ed25519
  known_hosts_file: /run/secrets/agent-host/bb-ssh/known_hosts
  defaults: {project: ws-project}
  locked: false
  thread_url: null
```

- `locked: true` needs `defaults.project` after the overlay merge.
  `agent_thread_start` then refuses project, provider, model, reasoning and
  machine from arguments: a value equal to config (case-insensitive) passes,
  anything else fails with `<key> is locked by the instance config`. These
  fields are removed from the tool schema.
- `defaults.machine` is sent to the plugin's `spawn` as `machine`. The plugin
  does not choose the machine (spawn uses the project source's machine); it
  checks it and returns `machine_mismatch` or `machine_offline`, and no thread
  is created on another host.
- `child_reasoning_level` (`low`), `monitor_interval_s` (60) and
  `worker_compaction {enabled: true, context_percent: 70}` are for track
  workers.
- `thread_url` is a link template with `{id}`; without it cards show the bare
  id.

The server is registered as `http://<listen>/mcp` with
`Authorization: Bearer ${AGENT_HOST_AGENTS_MCP_TOKEN}` (random per start, known
only to the CLI). Tools: `agent_threads`, `agent_thread_start`,
`agent_thread_status`, `agent_thread_send`, `agent_thread_result`,
`agent_thread_stop`, for channels whose policy allows `mcp__agents__*`. Names,
descriptions and prompts do not say which backend runs the agent, so a switch
changes no prompt.

### Backends

```yaml
agents:
  backend: bb
  hub_state_dir: /data/hub
  relay: relay.example:7444
  target: null
```

`backend` decides where new agents start: `bb` (default) through the
`bb-dispatch` SSH bridge and the `home-dispatcher` plugin, `hub` in T3 Code on a
node of the agent hub. Both implement `AgentWork` and `WorkList`
(`crates/agent-work`): targets, start, status, result, send, stop and list. The
traits have no call that approves something or answers a question of an agent,
so no backend can offer one. `Agents` (`src/agents.rs`) sits in front of both
and serves the MCP tools, `POST /api/agents/call` and track workers.

- `hub_state_dir` holds the channel key (mode 0600) and the address of the node.
  Without an enrolled node the process still starts and logs
  `agent_hub_not_ready`. With `backend: hub` every call is then refused; nothing
  falls back to bb.
- `relay` (`host:port`, a DNS name is fine) is where the instance reaches the relay.
  It wins over the address in the invite and the enrolled one, in `hub-enrol` and
  at work, so a new address needs a restart and no new enrolment. The keys pinned
  at enrolment do not depend on it. An unreachable relay fails a call with
  `relay_away` after at most 10 seconds.
- `target` is the project used when none is named. `locked` covers both
  backends: on the hub a locked instance needs `target` and refuses any other
  project, agent, model or effort. The workspace overlay may set `target` but
  not `backend` or `relay`.
- The `bb` block stays required, because workers started in bb are followed
  there after the switch.
- The list, titles and results cover only the tasks of this client. `after_seq`
  counts turns on the hub and events in bb; pass back the value an earlier
  answer gave.
- A task title goes to the node, and agent-host keeps a copy in `agent_tasks`
  because the answers of the node carry none.
- The node offers a list of agents, models and efforts per project and takes the
  first one when nothing is named. A named agent is matched against that list
  before the start, and the refusal prints the list. A node too old to send the
  list gets no choice, because it would ignore one silently.
- `no_grant` (access closed or revoked) and `not_enrolled` are shown to the owner
  and not retried. The text for `no_grant` names the Machines screen of Home.

`POST /api/agents/call` (API key of the instance) takes one `WorkCall` and
returns one `WorkAnswer`. mcp-gateway uses it, so only the assistant holds a
channel key.

The personal voice channel starts threads only with `agent_thread_start`: its
prompt makes it a two-turn flow (say what will start and ask «Да?», "Yes?", call
the tool only after an explicit «да» in the next turn), and the tool
description repeats that rule. The gateway card tools `agent_prepare_spawn`,
`agent_confirm` and `agent_cancel` are left out of voice (no `agent-cards`
toolset): with both sets visible the model called the prepare tool right away
and skipped the spoken question. App and Telegram keep the card tools.
`example_configs_are_valid` checks this split.

### Switch to the hub and back

Do this per instance. `<i>` is `personal` or `work`.

1. Update the node on the Mac first, then run `~/AgentHub/hub assistant on`.
2. Run `~/AgentHub/hub assistant invite --name <i>` on the node.
3. Enrol the instance and paste the invite on standard input. Compare the code
   and confirm it on the node:

   ```bash
   mise run kubectl -- -n agent-host-<i> exec -it deploy/agent-host-<i> -- \
     agent-host hub-enrol --config /etc/agent-host/agent.yaml
   ```

   The address in the invite is for the LAN; the pod uses `agents.relay` instead.
   `the relay at … cannot be reached` means that the invite is still unused.

4. Give this client its own targets with `hub assistant target add --client <i>`. Put the default agent first in
   each one and name the personal targets like `hub_target` in `bb-targets.yaml`.
   Never give a work project to `personal`.
5. Open tasks for this client in Home, Machines. The access lasts until it is
   revoked there.
6. Restart the pod and read its log. The key loader refuses a key that the group
   or others can read, so a start without `agent_hub_not_ready` proves that the
   key kept mode 0600 on the volume.
7. For `work`, set `agents: {target: <alias>}` in the workspace overlay.
8. Set `agents.backend: hub` in the instance `agent.yaml` and merge.
9. Check: ask for the agents, start a small task in a test project, find its
   thread in T3 Code, ask for the result, stop it.
10. For the gateway, set `MCP_AGENT_WORK` to `assistant` after `personal` works.

Roll back by setting `backend: bb` (and `MCP_AGENT_WORK: bb`). Do this before
any return to an image from before this option: that gateway rejects `assistant`. Track workers
started on the hub are still followed there. Other hub threads stay in T3 Code
and are no longer visible to the assistant. Leave the key and the grant in place
to switch again, or revoke the access in Home.

`project`, `provider`, `model` and `reasoning_level` accept what the owner
said. Names are matched in code (`packages/rust/bb-targets`), not by the model:

- Exact ids and names win, then aliases, Russian case endings and close
  misspellings. An ambiguous or weak match is refused, and the refusal lists the
  available projects. A project from `bb.defaults` is matched exactly only.
- In bb, with no agent named, `bb.defaults` decides. A named provider without a model
  gets that provider's own model from the alias file, or its first one, never
  the default model of another provider.
- An effort the model does not support is refused when the owner named it. A
  default one falls back to the model's own.

```yaml
bb_spawn:
  targets_file: bb-targets.yaml
```

`targets_file` is the gateway's alias file; agent-host uses its project aliases,
`agents`, `efforts` and `prompt_rules`, and ignores the per-project provider,
model and effort. `hub_target` of a project is its alias on the node, so the same
spoken names work with both backends. If the file cannot be read, agent-host logs a warning, only exact
names work and workers start without the shared rules.
`prompt_rules` is appended to the prompt of `agent_thread_start`, so the model
passes only the task. Track workers have their own prompt and do not get it.
An instance can set `bb_spawn.prompt_rules` to replace the shared text; an empty
string turns the rules off. `bb_spawn` sits outside `bb` because an older image
rejects unknown fields there.

In bb the limits are enforced by bb, not agent-host: the instance key on the CT is
bound to `bb-dispatch --client agent-host-<instance>`, the plugin checks the
client's signature, sees and spawns only its profiles, and checks the
project's profile and thread metadata; the profile policy picks the machine.
Contract: [bb-home-dispatcher](../bb-home-dispatcher/README.md).

## Tracks

A track is a long-running topic while it needs the owner: `id` (`t1`, ...),
`title`, `status` (`waiting_me | waiting_others | in_progress | done`),
`next_step`, `links`, `sources` (external item keys that tie tracks to watch
items), `history` (last 50 notes), `reply` (a proposed reply). Stored in
`state_dir/tracks.sqlite`.

```yaml
tracks:
  listen: 127.0.0.1:8651
  session_title: Треки
  channel: telegram
  tools: []
  connectors: []
  worker_prompt: Extra rules for track workers.
  refresh_watch: tracks-refresh
  github:
    owner_login: example-owner
    token_env: GITHUB_TOKEN
    api_url: https://api.github.com
```

`session_title` is the app-visible session name ("Tracks").

- **Built-in MCP server `tracks`** (loopback, random bearer per start):
  `track_list`, `track_upsert`, `track_note`, `track_close`, allowed in every
  channel. `track_upsert` without `id` finds an open track by `sources` or its
  link keys and updates it (`existing: true`), else creates one; at most 200
  open tracks.
- **Source keys are derived by the server**, not the model: Slack link →
  `slack:<CHANNEL>:<thread root ts>`, Jira `/browse/KEY-1` → `jira:KEY-1`,
  GitHub PR/issue → `github:owner/repo#N`; query, fragment and case are
  dropped. Stored tracks are re-keyed at start.
- **`refresh_watch`**: `/sync` (Telegram, app palette, sync button) first
  runs this watch like `POST /api/watches/{id}/run`, ignoring work-hours
  sleep, and waits for it (at most the watch `timeout` plus 30 s); if a run is
  already going it waits for that one. A failed or timed out run does not
  cancel the summary; it adds one "sources not checked" line.
- **`github`** closes tracks by PR state without a model. Before each `/sync`
  and each scheduled `refresh_watch` run, open tracks with a
  `github:owner/repo#N` source are checked over REST (at most 4 in parallel,
  15 s timeout, no retries). A track with several PRs closes only when each of
  them is finished: merged → closed with a note; closed unmerged →
  closed; a `waiting_me` track with an `owner_login` review that is
  `APPROVED` or `CHANGES_REQUESTED` (any time) or `COMMENTED` on the current
  head → closed as "review left". It never reopens tracks. A 404 (an issue,
  not a PR) is skipped. The token is looked up in instance secrets first,
  then in agent-host's env. `/health` shows `tracks.github.last_run`.
- **Sessions and channels**: the pinned session `tracks` is visible in the
  app and `/chats`; `/sync` writes the summary and cards there. Channels
  `tracks` (button turns and replies to cards) and `tracks.action.reply`
  (only sending a proposed reply) are cold copies of `channel` with `tools`
  and `connectors`.
- **Card buttons** (`Tracks::actions`, shared by Telegram and the app):
  refresh and close; with an open proposed reply also send, edit, don't
  reply. "Propose a reply" (`Track::can_propose`) appears only on a
  `waiting_me` track without an open draft that has a reply target
  (`reply.target`). Links carry no type, so a track with only a Jira link gets
  no such button. Close changes status without a model; the rest are turns in
  the `tracks` session with the track as JSON. A button that no longer exists
  runs no turn: its card turns stale. Quoting a card continues that track.
- **Watch cards** get an "add to track" button when tracks are on: the track
  is created without a model. A new watch item whose `key` is in an open
  track's `sources` is appended to the track history instead of sending a
  card.

### Track workers

With a `bb` block a track card has a worker button and the track becomes the
worker's console (`src/tracks/worker.rs`).

- Pressing it starts nothing: it is replaced by start, start with comment and
  cancel. Then agent-host, without a model turn, spawns a root thread with the
  target from `bb.defaults` (`BbTools::pinned_target`, as under `locked`).
  Title (`tracks::title::worker_title`): `<ref> · <topic>[ · <comment gist>]`,
  at most 60 chars cut at a word. The prompt holds the track, the owner's
  comment, AGENTS.md rules, a ban on posting to Slack/Jira/PR without
  approval, report markers, child thread rules and `tracks.worker_prompt`.
- One root worker per track: each press creates a `track_workers` row
  (`offered`); start claims it atomically (`starting`) and refuses while the
  track has an active worker. The plugin idempotency key is
  `track-worker-<press>`, so a double press spawns one thread. A launch cut by
  a restart is settled on the next monitor tick: `status` of the plugin is
  searched for that key; without a match the launch is marked failed and the
  track asks the owner to check bb for a stray thread.
- While active, the button becomes stop (`stop` with `children: true`).
- Children: the prompt lets the root spawn children for very large tasks with
  a command built from config
  (`bb thread spawn --parent-self --lifecycle-owner-thread "$BB_THREAD_ID" ...
  --reasoning-level <bb.child_reasoning_level>`). Children spawn nothing; the
  root deletes each after collecting it and checks none are left before
  reporting done. Without provider/model in the target the prompt says not to
  start other threads.
- Feedback: agent-host polls the thread itself every
  `bb.monitor_interval_s` with `turn_result` from the worker's cursor instead
  of waiting for the worker to write. This survives restarts on both sides and
  does not depend on the agent remembering to report. Each answer ends with a
  marker (the last one in the tail; a 🔊 line is skipped): `TRACK-ASK:`,
  `TRACK-REVIEW:`, `TRACK-DONE:`, `TRACK-FAILED:`. No marker means a question
  (the last line). Each finished turn is handled once
  (`handled` = `completedSeq`).
- A question makes the track `waiting_me` with the question as `next_step`
  and an answer button; the answer goes to the thread with `send` and the
  track is `in_progress` again. `waiting_input` (the worker waits for a bb
  confirmation) asks the owner to confirm in bb.
- Done, review, failed or a deleted thread add a note, set `waiting_me` and
  stop tracking; the worker button returns. An empty answer counts as finished
  without a report.
- Closing a track does not stop its worker: the card keeps only the stop
  button. Later reports add notes and never change the status of a closed
  track.
- With `agents.backend: hub` a worker starts in T3 Code under `agents.target` with
  the first agent of the node. The row keeps its backend, so a worker started in
  bb is followed, answered and stopped in bb after the switch, and the reverse.
  The exact launch is stored before it is sent. A launch without an answer is
  repeated with the same key on each tick, at most 30 times, and the node returns
  the first task instead of a second one. A refusal ends it.
- The result of a hub task is cut to its first 2000 characters, so there the
  prompt asks for the marker on the first line. It has no child threads and no
  compaction: T3 Code compacts its own threads. A task that waits for an approval
  or a question shows as waiting in T3 Code.
- On each poll of an idle root tracked in bb agent-host calls the plugin's
  `compact` with `bb.worker_compaction.context_percent`; the plugin checks
  idleness, pending interactions and the context measurement. Only roots
  spawned for tracks are touched.

## Image and smoke

`//solutions/agent-host:agent-host_image`: base `cgr.dev/chainguard/git`
(Wolfi, glibc and git with HTTPS; the native CLI build links glibc and the
workspace needs git), the static agent-host binary, and the CLI agent at
`/opt/agent-cli/bin/agent-cli`. Which CLI and version is set only in
`MODULE.bazel` (`http_file agent_cli_linux_amd64` with `sha256`). User 65532.

`agent-host smoke --url <api> --key-env <VAR>`: `GET /health` and a short
chat completion, retried within `--retry-window-s`. A reply with
`agent_failure` counts as failure. With `login: required` the turn is skipped and smoke
passes with a warning. A provider rate limit (`agent_failure.kind:
rate_limited`) passes at once as `smoke_degraded` (`reason: provider_quota`).
Auth errors, a CLI crash, an empty answer and an unreachable `/health` fail.

The amd64 image under emulation on an arm64 Mac hangs on the first CLI
request; the same CLI natively answers at once. In the cluster amd64 is
native.

## Code notes

- The child env is cleared (`env_clear`); only `env_passthrough`, `env`
  constants and `mcp_env_dir` secrets pass, so tokens of other channels never
  reach the CLI.
- The process runs in its own group (`process_group(0)`) and cancel signals
  go to the whole group: the CLI starts MCP subprocesses.
- `TurnGuard` clears the active-turn flag on `Drop`. cli-rpc drops it before
  the terminal event is sent. cli-stream sends the event first and drops it
  when the process has exited, so the next turn waits for that exit.
- A session is `established` once the CLI sent `init` or `result`
  (cli-stream) or returned a thread id (cli-rpc). New vs resume depends on it,
  so a failed first turn without `init` is retried as new.
- Every new runner session gets a random UUIDv4 (`SessionSpec::new`), never
  derived from the conversation name: the CLI keeps sessions on disk, and a
  repeated id after a pod restart or failed start gave "Session ID ... is
  already in use". Only an `established` handle is resumed; a deleted store
  row (watch runs delete theirs) means a new id. The deterministic
  `SessionId::derive` is only for `agent-host turn`.
- A client that disconnects from `/v1/chat/completions` cancels the turn. For
  `/api/sessions/{id}/chat/stream` and the speaker session the turn goes on, and
  its answer is written to the history.
- `main` checks `AGENT_HOST_ASKPASS` before parsing args: as askpass the
  binary is called by git with the prompt text instead of a subcommand.
- The built-in `agents` and `tracks` servers are marked `builtin` (not readable
  from YAML), so validation can tell them from a base or overlay trying to
  take the name.
- Track and watch buttons share the `watch:` prefix; the message id decides
  whose card it is (`Tracks::owns`). Built-in actions contain `-`
  (`reply-send`, `track-close`), so they never clash with watch action ids
  (`[a-z0-9_]`).
- Write policy: `src/writes.rs`; `policy::resolve_channel` adds
  `write_tools.deny` to each channel's `{denied_tools}` except patterns the
  channel's phase permits (`Channel.write_scopes`).
- `has_checkout` looks at `refs/remotes/workspace/head`, not `.git`: after
  `git init` with a failed first fetch an empty repo is not a checkout.
- `LoginFlow` reads CLI output in chunks, not lines: the code prompt has no
  trailing newline.
- Fake CLIs in `testdata/` understand neutral flags (`--new-session`,
  `--resume-session`, `--stream-input`) and trigger words in the prompt
  (`hold`, `tool`, `forbidden`, `ratelimit`, `crash`, `expired`, `approval`,
  `failing`).

## Open questions

- Telegram voice messages are refused; transcription is a separate decision.
- CLI login with an isolated settings dir is verified only in deployment.
- With the stream-json CLI, MCP tools outside the allowlist are visible to the
  model (the call is denied). Put them in deny to hide them.
- Skills per channel: without `skills.inline` the CLI sees the whole
  `skills_link` directory.
- No cross-session semaphore (shared subscription limit) and no pre-warmed
  process for new voice conversations.
- `/v1/capabilities` reports `run_submission: false`.

## Personal instance

The personal assistant is the `personal` instance (`runner.kind: cli-rpc`),
decision 75 in `docs/DECISIONS.md`. The personal profile's speaker voice, the
app's personal tab, the personal Telegram bot, alert replies (quote →
`quote_context`, skill `alert`), reports (`report`) and the HA conversation
agent all go to it. Config and deployment:
[`projects/home/kubernetes/agent-host`](../../projects/home/kubernetes/agent-host/README.md).
