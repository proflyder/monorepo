# SRV3. agent-host: core

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Base: `develop` at `db64ffd4`. Short paths are relative to

## SRV3-01. The connector check lets the turn without connectors run to its end, then runs the same request again

- P2, bug, size S
- Where: `src/host.rs:481`, `src/host.rs:488`, `src/host.rs:449`, `src/host.rs:503`, `tests/connectors.rs:50`
- Problem: When `ToolsReported` lacks a required connector, `Gate::probe` calls `drain(stream)`, which waits for the terminal event. Only after that does `Gate::run` call `runner.cancel`, which has nothing left to cancel. The turn therefore does all its work without the connectors (up to `turn_timeout_ms`), its answer is thrown away, and the same input is sent again. Any side effect of the first turn can happen twice. `README.md` ("Account connector self-healing") promises that the turn is cancelled before the model works and that there is no blind turn.
- Fix: Cancel before draining, in `probe`. Add a test whose first turn stays open after `ToolsReported` and must end as cancelled. S.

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
