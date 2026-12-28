# Watch runs: end-to-end flow

Design notes for manual watch runs, the context of a watch's pinned session,
config reload and delivery to the app. Watch mechanics:
[WATCHES.md](WATCHES.md).

## One pipeline

Every run goes through `Watches::run_reserved`:

1. reserve `running[id]` (a second run of the same watch gets `Busy`);
2. load `state_dir/watches/<id>.json`, drop expired `cache`, expire `pending`
   older than `stale_after`;
3. phase: a scheduled run during `sleep_until` is follow-up only, everything
   else polls;
4. prompt: watch `prompt`, `followup.prompt` for due keys, `State: {...}`,
   answer contract;
5. runner turn in a one-off session `watch-<id>-run-<n>` in the phase channel,
   with the same channel and `write_tools` policy as a scheduled run;
6. parse (`Report::parse`), `cache`/`cursor`/`sleep_until` (at most
   `now + max_sleep`), dedup by `key`, cards into the delivery session,
   `notes` into state and log;
7. errors: one owner message per error signature;
8. change the current state, which may hold presses made during the turn: `runs`, `last_run`, `last_success`, `last_error`.

A manual run differs in two ways only: it always polls (even during
`sleep_until`) and it does not move the schedule anchor `last_scheduled`.

## Entry points

| Entry | Caller | Answer | Waits |
|---|---|---|---|
| schedule tick | `Watches::schedule` | | until the run ends |
| Telegram `/run <id>`, `/watch <id> run` | bot | "starting", then a summary | summary at the end |
| Telegram `/run` | bot | list with `next_run` | |
| app `/run <id>` / `/run` | `HostTurns`, no runner | assistant answer in the session | summary as a separate message in the watch session |
| text in a watch session | `HostTurns` | model turn with a watch note | normal turn |
| `watch_run` tool | the model in any chat | `started` / `busy` / `unknown` | no; cards arrive in the watch session |
| `POST /api/watches/{id}/run` | API client | `202`, `409 busy`, `404 unknown` | no; `?wait=true` waits and returns the outcome |
| `POST /api/sessions/{id}/chat/stream` | API client | SSE turn; `/run` without a model | in a watch session: channel, note and cards as in the app |
| config change | `ConfigReload` | `/health.config` | |

### Schedule tick

The anchor is `last_scheduled = now` (and `last_tick`). If a manual run is in
progress the tick pauses 5 s and retries, so a scheduled run is never lost.

### Telegram `/run`

- Unknown id: a short error; running: "already running"; otherwise
  "starting" and a summary (new N, pending M) or "error, details separately".
- A quiet run (nothing new, updated or stale, nothing pending, no errors)
  sends no summary to the app or Telegram; `?wait` and `/health` still show
  it.

### App: `/run` and text in a watch session

- `/run` and `/run <id>` in any app session are handled without a model; the
  run summary is a separate message in the watch session (with push).
- Plain text in `watch-<id>` goes to channel `watch-<id>` (chat policy,
  without phase permissions). Before it the runner gets a short note: watch
  id and title, that `/run <id>` and `watch_run` start it, the latest items as
  a list of titles, and a ban on printing JSON. The note is not stored in app
  history.
- Safety net: if the final answer in a watch session parses as a watch answer
  (an object with non-empty `items`), it is replaced with rendered cards and
  raw JSON never stays in history. That is why deltas are not streamed in a
  watch session: the app gets only the final text.

### The `watch_run` tool

- Built-in MCP server `watches` on the API listener at `/mcp/watches`,
  `Authorization: Bearer ${AGENT_HOST_WATCHES_MCP_TOKEN}` (random per start).
  Registered when `watches` and `api` exist. Tools: `watch_list`,
  `watch_run(id)` (starts in the background).
- `mcp__watches__*` is allowed in every channel. Without phase settings the
  poll and the watch chat share channel `watch-<id>`, so banning it in phases
  would also ban it in the chat; a poll that calls `watch_run` on itself gets
  `busy`.
- Built-in servers (`watches`, `tracks`, `agents`) join the server list of every
  channel whose policy allows at least one of their tools, even when the
  channel sets its own `mcp_servers` (including `[]`): the channel list only
  limits configured servers. To remove a built-in server from a channel use
  `deny_tools: ["mcp__<server>__*"]`.
- This reaches any runner: cli-stream through `state_dir/mcp/<channel>.json`,
  cli-rpc through `mcp_server_args`; the token reaches the process through
  `secret_env`.

### Config reload

- Every 10 s `ConfigReload` compares the config file and the prompt files that
  live next to it: persona, context files, channel prompts, the agent names file
  and the enabled skills. Files from the workspace are covered by the overlay
  fingerprint.
- The new config is built with the code used at start (`base::Base::load`):
  instance secrets and built-in servers first, then the overlay. On error
  the old config stays, with `/health.config.error` and one
  `config_reload_rejected` log line per version; restoring the loaded
  version clears the error.
- A changed `session` on any watch: restart (session cleanup happens at
  start).
- Only channel-neutral watch fields changed (`schedule`, `timezone`,
  `prompt`, `session_title`, `followup.after/prompt`, `stale_after`,
  `timeout`, `max_sleep`, action labels and prompts) with the same set of
  ids: hot swap; schedulers recompute `next_run` at once.
- Anything else (added or removed watch, model, tools, other sections, a
  changed prompt or skill file):
  restart when idle (waiting at most 10 minutes), like the overlay;
  `/health.config.restart_pending`.
- A run in flight finishes with its own copy of the watch config.
- The ConfigMap directory is mounted without `subPath`, so kubelet updates
  the file in the pod; otherwise there is nothing to reload.

## Delivery to the app

- Cards and summaries are written to chat history (`Chat::post`) and a
  `message` event goes to all SSE subscribers. `Chat::post_notified` also
  sends a push (chat module, session title, link
  `home://chat/session/<id>/message/<id>`).
- API turns via `POST /api/sessions/{id}/chat/stream` into a session that
  exists in app history are written there at once: the user message and a
  `pending` answer at turn start (`Chat::begin_external`), the result at the
  end (`Chat::finish_external`: `done` with push, `failed` with an error key,
  or `chat_interrupted` if the stream broke). Recording does not depend on the
  SSE client, so a disconnected client loses nothing.
- Card button turns show the action label in history, while the item JSON
  goes to the runner as hidden context (`queued_turns` in the host store, keyed
  by the message's client id and kept until the turn completes, so a retry or a
  restart uses the same prompt and channel).

## App interactivity

### Command palette

`GET /v1/chat/sessions/{id}/commands` returns the commands the session's chat
understands: `{commands: [{name, description, args?, options?}]}`.

| Command | When | Execution |
|---|---|---|
| `run` | `watches` exist | no model; `options` are id, title, `nextRun`; the current session's watch first |
| `sync` | `tracks` exist | no model; `Tracks::sync` in the background |
| `new`, `chats` | always | local in the app |

An unknown session is `404 chat_session_not_found`. An app talking to an old
server (`404` without body) hides the palette silently.

### Session header

`GET /v1/chat/sessions/{id}/header` returns `{header: {...}}` or `{}`. Fields:
`sessionId`, `kind` (`watch | tracks`, anything else reads as `other`),
`title`, `nextRun`, `running`, `lastRun`, `lastError` (up to 120 chars),
`counts[]`, `actions[] {kind: run | sync, ...}`.

- A watch's own session (`watch`): next run, running, last error, a run-now
  button (`POST /v1/chat/sessions/{id}/run`, only that session's watch;
  `409` means already running).
- The tracks session (`tracks`): open tracks by status and a sync button.
- Live updates come as SSE `header` events: a watch sends one when a run is
  reserved and after state is written; tracks after a writing `track_*` tool
  and at the start and end of `/sync`. A watch delivering into another session
  sends no header. Old apps skip unknown SSE events.

### Suggestions

`Message.suggestions[] {label, text, kind: text | command}` are short replies
under an assistant message; tapping one sends `text` as the owner's message.

- The label is always a human phrase; a command goes only in `text`. A watch
  run summary carries "show more" and "run again" (`/run <id>`).
- The model may end an answer with
  `[[suggest: Phrase | Run again => /run inbox]]`: left of `=>` the label,
  right of it what to send; a label starting with `/` is dropped. The rule is
  appended to app and Telegram channel prompts (`serves_chat`). `home-chat`
  strips the line when the turn ends and keeps up to 3 suggestions of 40
  chars; the same text not at the end stays text.
- While streaming, the tail from the last `[[` (and a lone trailing `[`) is
  held back from deltas and checkpoints in both the app and Telegram.
- Telegram: inline buttons `say:<text>` on the last part; a button whose
  `callback_data` exceeds 64 bytes is not shown.
- The app shows suggestions only under the last finished assistant message,
  until the owner sends a new one.

## Edge cases

Tests are in `tests/watch_runs.rs` unless named otherwise.

| Case | Decision | Test |
|---|---|---|
| manual run during a scheduled one and vice versa | reserved before the task spawns; manual gets `busy`, scheduled pauses 5 s and retries | `a_started_run_is_reserved_before_it_spawns`, `unknown_and_concurrent_runs_are_refused` (watches.rs) |
| the run's turn cannot get the session within `timeout` | the run is skipped quietly (`last_notes` "Skipped: …", event `watch_run_skipped_busy`), no runner error | `a_turn_that_cannot_wait_reports_busy_instead_of_starting` (session_ids.rs) |
| two `/run`s, unknown id, list | second is "already running", unknown is "no such watch", `/run` lists | `the_run_command_lists_starts_and_reports_busy` |
| run during pod stop | the turn is interrupted, no state written, anchor kept, reservation released | `an_interrupted_run_keeps_the_schedule_anchor` |
| manual run of a sleeping watch | always a full poll; `sleep_until` recomputed from the answer | `sleep_until_holds_scheduled_runs_but_not_manual_or_due_followups` (watches.rs) |
| due follow-ups on a manual run | `due` and `followup.prompt` go into the poll prompt; deadlines move as in a scheduled run | `a_manual_run_polls_with_due_followups_in_the_poll_channel` |
| buttons on manual-run cards | same `actions`; history shows the label, the item is hidden context | `cards_from_a_manual_run_carry_actions_and_reach_the_app`, `telegram_cards_carry_buttons_that_only_the_owner_can_press` (watches.rs) |
| schedule and manual runs | manual does not move `last_scheduled`; `last_run` is any runner call, `last_tick` a scheduled tick | `a_manual_run_keeps_the_schedule` |
| old state without `last_scheduled` | anchor is `max(last_run, last_tick)`, fixed by the first manual run | `a_manual_run_on_old_state_keeps_the_previous_anchor` |
| slots missed during downtime | one catch-up run after start (not before 30 s) | `missed_cron_runs_once_after_restart` (schedule.rs) |
| DST | missing minute skipped, repeated hour once (a double run was found and fixed) | `cron_skips_the_missing_dst_hour`, `cron_runs_once_in_the_repeated_dst_hour` (schedule.rs) |
| schedule, prompt or zone changed | hot swap, new `next_run`, schedulers woken | `a_config_reload_swaps_schedule_prompt_and_timezone`, `a_config_reload_recomputes_next_run_with_schedulers_running` |
| watch added or removed, model, other sections | restart when idle | `a_config_reload_restarts_for_added_removed_or_retuned_watches` |
| prompt or skill file changed | restart when idle, never on a broken config | `a_changed_prompt_file_restarts_only_with_a_valid_config` |
| overlay needs an instance secret | reload builds the config with the same secrets | `reload_accepts_an_overlay_that_uses_an_instance_secret` (workspace.rs) |
| broken config | old one stays, `/health.config.error`, cleared on revert | `a_broken_config_keeps_the_old_one_and_reports_it` |
| reload during a run | the run finishes with its own copy | `a_run_in_flight_finishes_with_its_own_config` |
| non-JSON, empty `items`, huge answer | `unparsable` to the owner (detail up to 600 chars), no cards, no JSON in chat | `bad_or_empty_output_never_reaches_the_chat_as_json` |
| JSON in a watch-session chat answer | note added, JSON rendered as cards; plain text with `{}` untouched | `chat_in_the_watch_session_gets_the_note_and_renders_json_as_cards` |
| other sessions | no note, text as is | `other_sessions_get_no_watch_note` |
| app `/run` | no model; summary into the watch session with push | `the_app_run_command_runs_the_watch_without_the_model` |
| `watch_run` tool | `started`/`busy`/error; token separate from the API key | `watch_tools_list_and_start_runs`, `the_builtin_watch_server_is_registered_on_the_api_port` |
| API | `202`/`200 ?wait`/`409`/`404`/`401` | `the_api_starts_runs_and_mirrors_external_turns_into_the_app` |
| app open session, reconnect, retry | SSE `message` with `version`; reconnect catches up by `after`; repeated `client_id` does not duplicate | `posted_watch_cards_reach_live_subscribers_and_push`, `an_external_turn_is_recorded_once_with_live_events_and_push` (home-chat) |
| quiet run, `notes` | no summary anywhere; `notes` only in `/health.last_notes` and the log | `quiet_runs_and_model_notes_stay_out_of_the_chat` |
| delivery into another session | cards, summaries, errors go to `session`; channel, phases and state stay the watch's own | `a_watch_can_deliver_into_another_watch_session`, `a_watch_delivers_into_the_tracks_session_and_chat_there_keeps_the_tracks_channel` (tracks.rs) |
| `session` added or removed on reload | restart | `adding_or_removing_a_session_redirect_restarts_on_reload` |
| orphaned pinned sessions | archived without kind or pin at start, history kept | `orphaned_watch_sessions_are_retired_on_start`, `unconfigured_system_sessions_are_retired_with_their_history` (home-chat) |
| built-in server in a channel with its own `mcp_servers` | added if the policy allows its tools; a server-wide `deny_tools` removes it | `builtin_servers_join_channels_with_explicit_server_lists` (policy.rs) |
| `watch_run` from chat on both runners | fake cli-stream and cli-rpc get server, token and tool from every entry point | `cli_stream_offers_and_runs_watches_from_every_entry_point`, `cli_rpc_offers_and_runs_watches_from_every_entry_point` (builtin_tools.rs) |
| `write_tools` on a manual run | same phase channel and policy as scheduled | `a_manual_run_polls_with_due_followups_in_the_poll_channel` |
| palette, header, suggestions | API key, `404` for unknown session, `409` while running, `header` events | `tests/palette.rs`, `home-chat` `src/tests.rs` |
