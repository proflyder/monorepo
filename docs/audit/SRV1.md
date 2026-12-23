# SRV1. agent-host: watch, tracks, Telegram

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are relative to `solutions/agent-host/crates/agent-host/`

## SRV1-12. The result of a send is guessed from the model's text

- P3, workaround, size M
- Where: `src/cards.rs:24`, `src/cards.rs:303-326`
- Problem: Only an answer that starts with "sent" or «отправлен» counts as success. "**sent**", «Сообщение отправлено» or a timeout after a real post reopens the buttons, and a second press posts twice. The follow-up lives in memory, so a restart during a send leaves the card at «Отправка ответа…».
- Fix: Take the result from the send tool's completion event, show "unknown, check the thread" after a timeout, and settle unfinished sends at start. M

## SRV1-13. Telegram can offer Send for a draft that is only partly shown

- P3, bug, size S
- Where: `src/watch/mod.rs:38`, `src/watch/mod.rs:395-419`
- Problem: Card text is cut at 3800 characters with the draft last. After a long summary the draft is cut or missing, but Send posts all of it. The app shows the full draft.
- Fix: Shorten the summary instead, or let the card split. S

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

## SRV1-16. Items after the fiftieth are lost silently

- P3, bug, size S
- Where: `src/watch/mod.rs:37`, `src/watch/mod.rs:1402`
- Problem: Extra items in a report are dropped without a log line, but the cursor still moves on, so the next run does not return them.
- Fix: Keep the old cursor when a report is cut, and record a failure. S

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
