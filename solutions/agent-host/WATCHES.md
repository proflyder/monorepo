# Watches

A watch is a periodic task of an instance: on a schedule agent-host gives the
runner a prompt from config, gets a structured list of items, delivers new
items as cards into a pinned system session (app and Telegram) and tells the
owner about every error. The code holds only the mechanics: what to watch,
prompts, session title and buttons come from the instance config or the
workspace overlay.

## Declaration

Top-level `watches` in `agent.yaml` or the overlay
`.agent-host/instance.yaml` (lists are concatenated, ids are unique):

```yaml
watches:
  - id: inbox
    schedule: "0 9-18 * * 1-5"
    timezone: Europe/Berlin
    session_title: Inbox
    prompt: |
      Find new requests that wait for the owner's answer.
    model: small-model
    reasoning: low
    max_sleep: 12h
    followup:
      after: 2h
      prompt: Check whether each pending request got an answer.
      reasoning: minimal
    stale_after: 2d
    timeout: 10m
    tools: ["mcp__notes__search"]
    connectors: ["mcp__<connector>__*"]
    actions:
      - id: draft
        label: Draft a reply
        prompt: Prepare a draft reply to this request.
        confirm: true
        model: large-model
        reasoning: high
```

| Field | Default | Meaning |
|---|---|---|
| `id` | | `[a-z0-9-]`, up to 24 chars; session and channel `watch-<id>` |
| `session` | own `watch-<id>` | deliver into another pinned session: `tracks` (needs a `tracks` block), `home-app` (needs `chat.alerts`) or `watch-<id>` of a watch without `session`; no own session is created then |
| `schedule` | | interval (`90s`, `15m`, `2h`, `1d`, `1w`, seconds, `{interval: 15m}`) or five-field cron; day of month and day of week follow the cron rule (either one if both are set) |
| `timezone` | process `TZ`, else UTC | IANA zone for cron |
| `channel` | `telegram.channel`, else `api.sessions_channel` | template channel: prompt, toolsets, MCP servers |
| `followup` | none | recheck `pending` items |
| `stale_after` | `7d` | how long an item may stay `pending` |
| `timeout` | `15m` | limit of one run; then the turn is cancelled |
| `tools`, `connectors` | none | extra tool patterns over the channel; account connector patterns (below) |
| `actions[]` | none | card buttons: `id` (`[a-z0-9_]`, up to 16, not `reply`), `label` (up to 40), `prompt`, `confirm`, `model`, `reasoning` |
| `model`, `reasoning` | channel | model and effort of the poll phase (`followup.*` for follow-up runs) |
| `max_sleep` | `24h` | upper bound of `sleep_until` |
| `telegram_chat`, `telegram_threads` | owner's DM, `false` | see "Another Telegram chat" |

`model` and `reasoning` go into runner args as `{model}` and `{reasoning}`;
without them the template channel's settings apply, then
`runner.process.model`. Model names and flags live only in instance config.

An unknown field inside `watches` in `agent.yaml` is dropped with
`config_field_ignored`, so new watch fields are safe for old images.
`channels` is strict: an old image rejects `channels.<name>.model`.

## Runs

For each watch agent-host builds channel `watch-<id>`: a copy of the
template channel, `process: cold`, allowlist extended with `tools` and
`connectors`. A phase with its own `model`, `reasoning` or a
`write_tools.allow_in` permission gets its own copy (`watch-<id>.poll`,
`.followup`, `.action.<action>`); sending a proposed reply always uses
`watch-<id>.action.reply`. Replies to a card go to `watch-<id>`. Each run is a
new runner session `watch-<id>-run-<n>`, deleted after the turn.

The run prompt is the task and a minimal envelope, no repeated docs:

1. the watch `prompt` (poll phase);
2. `followup.prompt` if pending items are due;
3. `State: {...}`: compact JSON with `now`, `cursor`, live `cache` values,
   `pending` (key → next check) and `due`. Empty fields are omitted; seen
   keys and item bodies stay in agent-host;
4. a short answer contract: one JSON object.

```json
{"items":[{"key":"...","title":"...","summary":"...","verdict":"...",
  "links":[{"label":"...","url":"https://..."}],
  "status":"new|pending|done","followup_due":"RFC 3339, optional",
  "reply":{"target":"where to reply","label":"DM | #channel | thread in #channel","draft":"reply text"}}],
 "notes":"...","problems":[{"kind":"needs_auth|tool_missing|other",
  "source":"server or site name","detail":"..."}],
 "cursor":"opaque string","sleep_until":"RFC 3339",
 "cache":{"<name>":{"value":<any JSON>,"expires_at":"RFC 3339"}}}
```

The envelope test (`the_prompt_envelope_is_compact`: 300 seen keys, 3 due
pending) went from 4510 to 1062 bytes. An answer inside a code fence or with
surrounding text is parsed from the first `{` to the last `}`.

### Cache, cursor, sleep

- `cache`: expired entries are dropped before each run and live ones passed
  in. Entries the runner does not return live until `expires_at`; a past or
  unreadable expiry or `value: null` deletes; at most 64. A fact with a
  natural end (end of shift, token expiry, page cursor) should carry it as
  `expires_at` so it never goes stale silently.
- `cursor`: returned in `State` so the runner reads only new data. A missing
  field keeps it, an empty string resets it.
- `sleep_until`: no poll before that time, capped at `now + max_sleep`.
  While asleep only due follow-ups run (follow-up phase, without the watch
  prompt); `/watch <id> run` forces a full poll. A poll without
  `sleep_until` wakes the watch; a follow-up without it keeps the sleep. If
  nothing is due on wake-up the runner is not called at all.

### Items

- Dedup by `key`: a seen key is never delivered again, even if returned.
- One run delivers at most 50 new or pending items. If the report has more, the
  run records a failure and keeps the old `cursor`, so the rest come with the
  next run.
- `pending`: delivered once and tracked; next check at `followup_due`, else
  after `followup.after`. When the runner returns it as `done`, a short "done"
  card replies to the original. Buttons and quotes work on every card of the
  item, not only the first.
- Pending longer than `stale_after`: removed from pending and escalated as a
  reply to the original card.
- `notes` never go to chat or Telegram: see `last_notes` in `/health.watches`
  and the `watch_notes` log line.

State: `state_dir/watches/<id>.json` on the PVC (temp file + rename): run
counters, last error, seen keys (up to 5000), pending, the last 300 items and
their Telegram card ids, active escalations, `cache`, `cursor`,
`sleep_until`, `last_tick`.

The copy in memory is the truth and every change is written at once. A run
applies its result to the current state after the model turn, so a draft edit,
a skip or a send pressed during the run stays. If the file cannot be written,
runs go on from memory and the owner gets one error; the changes are lost only
if the process restarts before a write succeeds. A file that cannot be read is
renamed to `<id>.json.damaged`, the watch starts from an empty state and the
owner is told, because old items can come again.

Scheduler: an interval counts from the previous scheduled run
(`last_scheduled`; manual runs do not move it); cron is the next matching
minute after it, and a run missed during downtime runs once at once. On a DST
jump a nonexistent minute is skipped and a repeated hour fires once. The
first run after start is at least 30 s later. One run per watch at a time.

## Delivery

- Session `watch-<id>` is created at start: kind `watch`, pinned after the
  speaker and alerts sessions, never deleted or archived, visible in the app
  and `/chats`.
- With `session: <id>` cards, run summaries and errors go to that session.
  Channel, phases, `write_tools`, state and run sessions stay the watch's own.
  Text typed in a shared session goes to its owner's channel, prefixed with a
  note about each watch writing there. Buttons and quote replies to a card go
  to the watch channel, which the queued turn carries (`WatchTurn.channel`).
- At start, pinned sessions no longer in config (removed or redirected
  watches, removed `chat.speaker`, `chat.alerts`, `tracks`) are unpinned and
  archived with history; the app gets a `session` event with
  `archived: true`.
- Each card is an assistant message in the session and an owner message in
  Telegram with inline `actions` (`callback_data` `watch:<action>`).
- Only the owner can press. A press sends a turn into the watch session with
  the action `prompt` and the item as JSON. With `confirm: true` the turn also
  requires: no external writes, a draft first and the owner's explicit
  consent in this chat.
- A quote reply to a card continues the conversation about that item in the
  watch session without changing the active chat.
- With tracks on, a new card has an "add to track" button
  (`watch:to-track`). The watch need not check `track_list` itself:
  `track_upsert` with a link to the same Slack thread, Jira issue or GitHub
  PR/issue updates the open track instead of duplicating it.

## Card markup

`summary` (and track text) may use a small Markdown subset, also safe in
normal chat answers: `**bold**`, `_italic_`/`*italic*`, `` `code` ``,
`[text](https://...)`, `- item` lines, a `**Heading**` line, a blank line as
a section break.

- `_` and `*` inside a word (`snake_case`, `2*3`) stay text; unclosed markup
  and non-`http(s)` links are shown as is.
- A card is: bold title, `verdict`, `summary`, then one links line built from
  `links`. Over 3800 chars only the summary is shortened, never the draft. Non-`http(s)` links render as "label: address".
- Telegram: `parse_mode=HTML` with escaping, link previews off. On a Bot API
  400 `can't parse entities` the same message is resent as plain text. Over
  4096 chars it splits by sections, then lines; an entity is never cut.
  Buttons go on the last part, the reply-to on the first; the card id is the
  last part's id.
- The app renders the same message with `ChatMarkdown`. Voice gets plain text
  (`markup::to_plain`).

## Proposed reply

An item or a track may carry `reply: {target, label, draft}`: `target` is
where to reply in the send tool's terms, `label` an optional readable place
without ids or times, `draft` the exact text. A `reply` without `target` or
`draft` is dropped. The card shows the place and the draft. The place is
`label`, else derived from `target` (thread in #channel, #channel, DM); raw
ids (`U…`, `C…`, `D…`), message stamps and dates are always removed from the
visible place, never from `target`. Buttons:

- Send (`watch:reply-send`): a turn with `send_turn_text`, "send exactly
  this text to target once, nothing else", and `{"target","text"}`, in channel
  `watch-<id>.action.reply` (tracks: `tracks.action.reply`). This is the only
  place where `write_tools.allow_in.action:reply` lifts the send ban. The
  reply is closed at press time, so a second press gets "already sent or
  cancelled", not a second turn. The result comes from the completion event of
  the write tool, not from the answer text. If the tool started and never
  finished, or agent-host restarted meanwhile, the card says that the result is
  unknown and the buttons stay closed. Unfinished sends are settled at start.
- Edit (`watch:reply-edit`): the bot asks for new text as a reply; the next
  such reply replaces the draft without a model and resends the card. One
  press, one replacement. Track worker comments use the same mechanism.
- Don't reply (`watch:reply-skip`): closed without sending.

Nothing is sent without a press: polls, follow-ups, replies to the card and
other buttons run in channels without send permission.

## Write policy (`write_tools`)

Both instances run with `guarantees.full_access`, so bans are explicit
`{denied_tools}`, which works with full access too. Top-level, lenient,
extended by the overlay (`deny` concatenated, `allow_in` merged by key):

```yaml
write_tools:
  deny: ["mcp__<server>__send_*", "mcp__<tracker>__create_*"]
  allow_in:
    watch:<id>.poll: ["mcp__<server>__send_*"]
    watch:<id>.followup: [...]
    watch:<id>.action.<action>: [...]
    action:<action>: [...]
    action:reply: ["mcp__<server>__send_*"]
```

- `deny` goes into `{denied_tools}` of every channel: chats, app, Telegram,
  watches, tracks.
- `allow_in` lifts the ban for one phase: a `deny` pattern that overlaps an
  allowed pattern (one matches the other) is not passed to that phase, and
  the allowed one is added to `{allowed_tools}`. The whole `deny` pattern is
  lifted, so write bans as precisely as permissions.
- `action:<action>` applies to that button id in any watch; `action:reply`
  is sending a proposed reply. The permitted phase channel always exists, but
  a turn reaches it only on the owner's press.
- Patterns go to the CLI as is; the CLI decides what `*` means. Connector
  tool names depend on the account, so they live in the overlay.

## Errors

The owner gets a Telegram message and a session message for each distinct
error: a runner error by kind, a timeout, a non-JSON answer, `needs-auth` or a
failure of an MCP server whose tools are in `tools`/`connectors`, a denied
tool, `problems` from the answer, a damaged or unwritable state file. The
signature is kind plus subject (for `problems` the `source`, without case, so
other wording of `detail` is the same error); a
repeat in later runs is not sent. After a run without the error the signature
is cleared and a new occurrence is reported again. MCP servers not in the
instance's `mcp_servers` do not enter `LoginState`, so account connectors
never trigger `/login` notifications.

## Account connectors

`--strict-mcp-config` disables everything except servers from
`--mcp-config`, including the CLI's account connectors (verified 2026-11-30
on CLI 2.1.330). `--tools <list>` also hides them: with `--tools ""` or
`--tools ToolSearch` connector tools are absent; without `--tools` the model
finds them through ToolSearch. Therefore:

- `account_connectors.replace_arg_groups` replaces base arg groups (`from` →
  `to`, empty `to` removes) in channels that need connectors. `from` must be a
  `runner.args.base` group; groups with `{builtin_tools}`, `{allowed_tools}`,
  `{denied_tools}` cannot be replaced, and `to` passes
  `forbidden_arg_patterns`.
- `drop_arg_groups` removes groups that pin `{builtin_tools}` (only a group
  with `{builtin_tools}` and without `{allowed_tools}`/`{denied_tools}`). In
  exchange `deny_builtin_tools` (CLI built-ins that act on the system) is
  required and added to `{denied_tools}`, and `allow_tools` (the CLI's
  deferred tool loader) is added to `{allowed_tools}`. Validation requires the
  connector channel to keep `{allowed_tools}`, `{denied_tools}` and at least
  one unreplaced `guarantees.arg_groups` group, and `allow_tools` must not
  overlap `deny_builtin_tools`.
- Only watches with non-empty `connectors` get such a channel; others keep
  the strict flag.
- Permissions do not widen: deny-unlisted mode, the allowlist and the
  built-in ban stay; connector tools are reachable only through the watch's
  `connectors` patterns.

With `guarantees.full_access: true` (instance `work`) only
`replace_arg_groups` is needed. cli-stream only: a watch with `connectors`
fails validation on `cli-rpc` (watches without connectors work there).
Connector traffic goes through the CLI vendor's connector proxy (a host from
the CLI's official network requirements, already in `egress.allow_hosts` for
`work`) and our egress proxy. Without the host connector calls fail with
`egress_denied` and the watch escalates.

## Working directory trust

`cli_config_files: [{path, merge}]` are JSON files in the CLI settings dir
that agent-host deep-merges at start without touching other keys.
`{working_dir}` and `{state_dir}` are substituted; values pass
`forbidden_arg_patterns`. Instance `work` marks its workspace trusted this
way: otherwise the non-interactive CLI warns that the working dir is not
trusted and ignores `permissions.allow`.

## Another Telegram chat

`telegram_chat` moves a watch's item cards (new, updates, stale) to another
chat, such as a channel where the bot is an admin. The app session still
gets the cards.

- Same markup, splitting and plain fallback; no quote of an earlier card.
- Buttons there are only the watch's own `actions` (no reply or track
  buttons). A press is accepted only from the owner
  (`callback_query.from.id`) and only from the verified chat; the action turn
  streams to the owner's DM. The card gets a negative local key; the chat +
  message → key mapping is in the store, and post-action card edits go to the
  same chat.
- Errors, login prompts and `/run` summaries go only to the owner.
- `getChat` is checked at start, after config reload and at the start of a
  run if the chat is not verified (`/health.watches[].telegram_chat`). If the
  chat is unreachable or `sendMessage` is refused, that run's cards go to the
  owner and `delivery:<chat>` is reported once like any watch failure.
- `telegram_threads: true` (needs `telegram_chat`): item updates (new verdict,
  done, stale) are comments in the card's thread instead of new cards, and the
  card is edited in place. Thread mechanics are shared with alerts (README,
  alerts session).
- Code: `Watches::check_targets`/`route` (`src/watch/mod.rs`),
  `cards::publish_card`; tests: `tests/watch_chat.rs`.

## Monitoring watches

- `/health`: `watches: [{id, title, runs, running, last_run, last_success,
  last_error, next_run, sleep_until, pending, telegram_chat?}]`.
- Telegram: `/watch` lists with status; `/run <id>` (or `/watch <id> run`)
  runs now and reports a short summary; `/run` without id lists `next_run`.
  The commands are in the menu only when watches exist.
- App `/run`, the `watch_run` tool, `POST /api/watches/{id}/run` and config
  reload: [WATCH-RUNS.md](WATCH-RUNS.md).

## Cards in the app

Watch and track cards are one server model `card` on a home-chat message:
`title`, `meta`, `body`, `links`, `actions[{id,label,style,confirm}]`,
`reply{label,draft}`, `state: open|done|expired`, `stateNote`. `text` stays a
readable fallback for old clients; unknown fields and values are ignored on
both sides (`style` → `secondary`, `state` → `expired`).

- An action is defined once and run by `cards::Actions::press`
  (`src/cards.rs`) whatever the surface: Telegram `watch:<action>` or
  `POST /api/chat/messages/{id}/actions/{action}` (body `{"text"}` for edit).
- After a press the card state changes through a new message version and an
  edit of the Telegram message. Pressing a closed or removed button is a no-op
  returning the current state; an unknown action is
  `404 chat_action_unknown`.
- Send removes all three reply buttons at once. `cards::send_failure` reads
  the send turn's answer: one starting with `sent` or the Russian
  `отправлен` ("sent") counts as sent; otherwise, or on a turn error, the
  reply reopens and send and edit return. Other buttons are untouched.
- Routing and `write_tools` are the producer's (`WatchTurn.channel`), so a
  reply sent from the app uses the same `*.action.reply` channel.

## Code notes

- `WatchConfig::session()` is the delivery session, `own_session()` the
  `watch-<id>` runner prefix; `Watches::owner_of` finds the watch that owns a
  session.
- `install_channels` runs both after parsing `agent.yaml` and after the
  overlay merge; `WatchConfig.split_phases` (not from YAML) lists phases that
  need their own channel.
- `src/watch/schedule.rs` does intervals and cron without external crates
  (next minute searched up to a year ahead, zones through `jiff`).
- A phase-specific button turn: `cards::send_turn` stores the prompt and the
  channel under the message's client id, `HostTurns` finds them by the reply
  that is streaming, and `TurnInput.channel` passes the channel to the runner.
  Other messages of the session never see it.
  cli-stream uses that channel's settings for the cold process; cli-rpc
  ignores the field.
- Watch tests run on the scripted `FakeRunner` (`FakeRunner::script`) with a
  fake Bot API in `tests/watches.rs`.
