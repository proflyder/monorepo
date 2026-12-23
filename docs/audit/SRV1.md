# SRV1. agent-host: watch, tracks, Telegram

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are relative to `solutions/agent-host/crates/agent-host/`

## SRV1-14. A track with two pull requests closes when the first one merges

- P3, bug, size S
- Where: `src/tracks/github.rs:289-301`
- Problem: Only the first `github:` source of a track is checked, so its merge closes the track while the other pull request is open.
- Fix: Check every pull request source and close the track only when all of them are finished. S

## SRV1-15. Worker reports can reopen a closed track or leave it "running"

- P3, bug, size S
- Where: `src/tracks/worker.rs:320-338`, `src/tracks/worker.rs:541-560`
- Problem: Closing a track does not stop its worker, and the worker's next report sets the track back to an open status. Separately, a worker that goes idle with an empty answer yields no change, so its card shows it as running forever.
- Fix: Do not change the status of a closed track, and offer to stop its worker. Treat an empty idle answer as "finished without a report". S

## SRV1-17. Long Telegram answers can be split in the middle of a word

- P3, bug, size S
- Where: `src/telegram/text.rs:14-19`
- Problem: The splitter takes the last blank line first and checks its position afterwards. If that blank line is in the first half, it never tries a later newline or space and cuts at the limit.
- Fix: Apply the position check to each separator separately. S

## SRV1-18. No typing indicator while a tool runs

- P3, bug, size S
- Where: `src/telegram/mod.rs:1359-1371`
- Problem: Typing and buffered text are refreshed only when a new delta arrives. During a long tool call the chat shows an old fragment and no activity.
- Fix: Add an interval branch that sends typing and flushes the buffer. S

## SRV1-19. Two constants have no production use

- P3, dead-code, size S
- Where: `src/watch/mcp.rs:15`, `src/tracks/worker.rs:27`
- Problem: `RUN_TOOL` is not used anywhere. `WORKER_CHOICES` is used only by `tests/tracks.rs:1277`.
- Fix: Delete `RUN_TOOL` and list the choices in the test. S

## SRV1-20. The command lists in the README and `/help` are incomplete

- P3, docs, size S
- Where: `solutions/agent-host/README.md:368-370`, `src/telegram/mod.rs:34`
- Problem: The README's menu order leaves out `/login`. `/help` leaves out `/run`, `/watch` and `/sync`, so the owner cannot find them there.
- Fix: Build the help text from the registered menu and add `/login` to the README. S
