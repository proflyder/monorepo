# SRV3. agent-host: core

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Base: `develop` at `db64ffd4`. Short paths are relative to

## SRV3-01. The connector check lets the turn without connectors run to its end, then runs the same request again

- P2, bug, size S
- Where: `src/host.rs:481`, `src/host.rs:488`, `src/host.rs:449`, `src/host.rs:503`, `tests/connectors.rs:50`
- Problem: When `ToolsReported` lacks a required connector, `Gate::probe` calls `drain(stream)`, which waits for the terminal event. Only after that does `Gate::run` call `runner.cancel`, which has nothing left to cancel. The turn therefore does all its work without the connectors (up to `turn_timeout_ms`), its answer is thrown away, and the same input is sent again. Any side effect of the first turn can happen twice. `README.md` ("Account connector self-healing") promises that the turn is cancelled before the model works and that there is no blind turn.
- Fix: Cancel before draining, in `probe`. Add a test whose first turn stays open after `ToolsReported` and must end as cancelled. S.

## SRV3-02. cli-rpc: a cancelled turn can keep running, and its answer is returned for the next question

- P2, bug, size S
- Where: `src/cli_rpc/mod.rs:528`, `src/cli_rpc/mod.rs:534`, `src/cli_rpc/mod.rs:512`, `src/cli_rpc/protocol.rs:242`
- Problem: If cancel arrives after `turn/start` is written but before its response, the code returns `cancelled` without `turn/interrupt` and puts the process back into the warm pool. The turn goes on unseen, with its tool calls. `open()` does not watch the cancel token either, so a cancel during a cold start reaches an unbiased `select!` that may still send `turn/start`. `TurnTracker` never compares turn ids, so output of the old turn is taken as the answer to the next one.
- Fix: Check cancel before `turn/start`. Once the line is written, wait for the turn id and interrupt it, or stop the process instead of pooling it. Ignore notifications with another turn id. S.

## SRV3-03. Config reload rejects every change when the workspace overlay uses a secret from `mcp_env_dir`

- P2, bug, size M
- Where: `src/reload.rs:152`, `src/runtime.rs:155`, `src/overlay.rs:183`, `src/lib.rs:104`
- Problem: At start `prepare` adds the `mcp_env_dir` secrets and the built-in servers to the base config before the overlay is merged. `ConfigReload::candidate` loads the file without these steps, so an overlay MCP server with a `${NAME}` header fails with "references NAME, which the instance secret does not provide". The decision is `Invalid`: the new config is neither swapped live nor applied by a restart. The ConfigMap has no name hash, so nothing else restarts the pod and the old config stays until someone does.
- Fix: Use one function for "load, add secrets, register built-in servers" in both `prepare` and `candidate`, with the tokens of the running process. Test reload with an overlay that needs a secret. M.

## SRV3-04. cli-rpc: an MCP server that is down for a moment stays closed for the life of the warm process

- P2, bug, size S
- Where: `src/cli_rpc/mod.rs:323`, `src/cli_rpc/mod.rs:340`, `src/mcp_catalog.rs:44`, `src/mcp_catalog.rs:79`
- Problem: When tool discovery fails, the process starts with an empty tool list for that server and then goes into the warm pool as a normal one. On personal the voice, app and Telegram channels deny some `mcp__home__*` tools, so their `home` list always comes from discovery. A first command during a Home Assistant restart leaves the conversation without home tools after HA is back: until 30 idle minutes pass, or until the speaker session rotates. The catalog has the previous list but ignores it once it is older than 5 minutes.
- Fix: Use the last known list when the refresh fails. If there is none, do not return the process to the pool after the turn. S.

## SRV3-05. cli-rpc: if the idle warm process has died, the next message fails

- P2, bug, size S
- Where: `src/cli_rpc/mod.rs:510`, `src/cli_rpc/mod.rs:538`, `src/cli_rpc/mod.rs:630`, `src/cli_stream/mod.rs:396`
- Problem: `turn` and `command` take a pooled process without checking that it is alive. If it was killed or crashed while idle, the owner's next request returns `crash`; only the one after it works. cli-stream handles this case by starting a new process when the first write fails.
- Fix: Check `child.try_wait()` in `pool.take`, and open a new process when the first write to a pooled one fails. S.

## SRV3-06. One failure that looks like an auth error blocks Telegram until the credentials file changes

- P2, bug, size M
- Where: `src/process.rs:166`, `src/login.rs:68`, `src/login.rs:88`, `src/host.rs:358`, `src/telegram/mod.rs:1113`, `src/smoke.rs:37`
- Problem: `classify` marks a failure as `Auth` if its text contains `401`, `403`, `login` or `credential` anywhere, including a stderr tail or a request id. `auth_failed` then makes `status()` return `required` until the credentials file gets a newer mtime. A later successful turn does not clear it. Meanwhile Telegram answers every message with the login text and starts no turn, and the smoke test skips its turn and passes. A single temporary 401 or 403 from the provider has the same effect.
- Fix: Clear `failed_at` on a completed turn. Take auth and rate limit from the structured error fields of each CLI, and match whole status codes in the text fallback. M.

## SRV3-07. cli-stream records the tokens of the whole turn as the context size

- P2, bug, size S
- Where: `src/cli_stream/parse.rs:150`, `src/runner.rs:195`, `src/host.rs:397`, `src/compaction.rs:325`
- Problem: `context_tokens` adds up `result.usage`, which covers every model call of the turn. A turn with 20 tool steps on a 30k context is stored as about 600k tokens. The compactor treats this as the last context, so after 15 idle minutes it compacts sessions far below the 30% threshold: extra model calls and lost detail in the conversation. Compaction is on by default, and work does not change it. `backfill` does not correct the value, because it skips sessions that already have tokens and a window.
- Fix: Keep the `usage` of the last main-loop assistant message and store that as the context; leave `result.usage` for cost. Add a fake CLI turn with two steps. S.

## SRV3-08. `agent-host cli` does not get the MCP secrets and drops the channel policy silently

- P2, bug, size M
- Where: `src/process.rs:85`, `src/cli.rs:47`, `src/cli.rs:66`, `src/lib.rs:72`, `README.md` ("`agent-host cli`")
- Problem: `interactive_config` loads the `mcp_env_dir` secrets, but `interactive_command` never passes `process.secret_env` to the child. The generated MCP config still has `${NAME}` headers, so overlay servers start without credentials. `cli.rs` also does not define `allowed_tools`, `denied_tools` or `system_prompt_file`; `process::expand` drops an argument group with an unknown variable, so a `cli.args` entry with the deny list disappears without an error. README promises the turn environment and the channel's policy.
- Fix: Share the environment code between `command` and `interactive_command`, except for the login command. Fill the policy variables in `cli.rs`, reject unknown variables in `cli.args`, and pass the deny list on work. M.

## SRV3-09. Voice failures hide the cause, and a failure after partial text is not spoken

- P3, bug, size S
- Where: `src/api/speaker.rs:110`, `src/api/speaker.rs:139`, `src/conversations.rs:453`, `src/api/completions.rs:61`
- Problem: The speaker path turns `FailureKind` into a chat error key and then into text. A missing login is spoken as "The agent did not answer in time.", and a usage limit as "The agent failed: chat_upstream_failed". The non-speaker path has correct sentences for both. In a streamed reply the final text is sent only if it starts with what was already streamed, so a failure after the first words ends the stream with `stop` and no error. The texts are English on a speaker that talks Russian.
- Fix: Carry the failure kind to `speaker.rs` and use one table of runtime texts. When a turn fails after deltas, send the failure sentence as a new piece. S.

## SRV3-10. The speaker loses its recap if the first turn after a rotation fails

- P3, bug, size S
- Where: `src/conversations.rs:173`, `src/conversations.rs:178`
- Problem: `speaker_plan` saves the new generation before the turn starts, and only the rotating turn gets the recap. If that turn fails before it reaches the model or is cancelled early, the next one sees `turns = 1` and goes into an empty session without a recap. The assistant forgets the conversation until the next rotation.
- Fix: Add the recap whenever the planned host session has no established handle, or save the window after the turn completes. S.

## SRV3-11. Runner and compaction state of deleted and retired sessions is never removed

- P3, design, size M
- Where: `src/store.rs:207`, `src/compaction.rs:96`, `src/sessions.rs:60`, `src/conversations.rs:346`, `src/api/completions.rs:148`, `src/watch/mod.rs:1345`
- Problem: `Store::delete` removes the session row but leaves up to three `compaction.*.<session>` settings, which adds rows for each watch run and smoke probe. `SessionTable` has no removal, so those entries stay in memory until restart. Old `speaker-g<N>` sessions, `chat_*` completion sessions and the CLI session files on the volume are kept forever. The compaction sweep then lists all of these sessions every 15 minutes, may spend a model call on a speaker generation that will never be used again, and retries failed compactions with no backoff.
- Fix: Delete the settings with the session, add `Runner::forget`, delete the previous speaker generation after a successful rotation, and give completion sessions an age limit. M.

## SRV3-12. Rewriting the CLI settings file is not atomic and discards a file it cannot parse

- P3, bug, size S
- Where: `src/isolation.rs:225`, `src/isolation.rs:231`, `src/isolation.rs:234`, `src/login.rs:164`, `src/cli.rs:43`
- Problem: `prepare` reads `.claude.json`, merges a few keys and overwrites it in place. It runs at start and also on every `/login` and `agent-host cli`, while live CLI processes use the same file. A change the CLI makes between the read and the write is lost. If the read catches a half-written file, parsing fails and the file is replaced with only the merged keys.
- Evidence: plausible: the code path is confirmed and work has this file in `cli_config_files`. I did not reproduce the race or check how the CLI writes the file.
- Fix: Skip the write when the merge changes nothing (the usual case), write to a temporary file and rename it, and return an error for an unparsable file. S.

## SRV3-13. Dead code and settings that do nothing

- P3, dead-code, size S
- Where: `src/connectors.rs:27`, `src/config.rs:27`, `src/config.rs:502`, `src/config.rs:1024`, `src/main.rs:234`, `src/conversations.rs:227`, `README.md:336`
- Problem: `connectors::Verdict` and `InstanceConfig::channel()` have no users. `bb_profile` is set in three configs but only a test reads it. `reply_budget_ms` is validated and never applied, though README presents it as part of the speaker's voice channel. `agent-host turn --resume` passes `native_id: None`, so on cli-rpc it starts a new thread. `HostTurns::start` repeats `Host::turn` up to 600 times on `Busy`, although that call already waits for the whole turn timeout.
- Fix: Delete the first four with their config lines, or implement the budget. Reject `--resume` for cli-rpc. Replace the retry loop with one call. S.

## SRV3-14. README states three invariants the code does not keep

- P3, docs, size S
- Where: `README.md:28`, `README.md:856`, `README.md:867`, `src/cli_stream/mod.rs:563`, `src/cli_rpc/protocol.rs:265`, `src/api/sessions.rs:389`
- Problem: (1) "The sum of `TextDelta`s equals the final text" fails when a turn has several agent messages, for example text before a tool call: the deltas contain all of them, the final text only the last. (2) "`TurnGuard` clears the flag before the terminal event is sent" is true for cli-rpc; cli-stream sends the event first and releases the session after the process exits. (3) "A client disconnecting from SSE cancels the turn" is false for `/api/sessions/{id}/chat/stream` and for the speaker, where the turn goes on.
- Fix: Correct the three statements and name the endpoints where a disconnect cancels. S.
