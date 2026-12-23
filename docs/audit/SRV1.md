# SRV1. agent-host: watch, tracks, Telegram

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are relative to `solutions/agent-host/crates/agent-host/`

## SRV1-01. Pressing Send on several cards posts the wrong draft and marks an unsent one as sent

- P1, bug, size M
- Where: `src/host.rs:98-125`, `src/host.rs:246-249`, `src/cards.rs:288-300`, `src/conversations.rs:130`, `src/watch/mod.rs:1592`, `src/tracks/mod.rs:655-669`
- Problem: The hidden prompt of a button turn is stored under (session, button label), and its channel under the session only. While turn A runs, pressing Send on B and then C overwrites B's entry. B's turn then posts C's text, and C's turn gets only the label «Отправка ответа» in the ordinary channel. If the model answers "sent", B's card says «Ответ отправлен» although B never went out. An ordinary message already in the queue has a similar effect: it takes the channel of a later Send press, and the real send runs in the ordinary channel.
- Fix: Carry the full prompt and the channel inside the queued turn, keyed by its client or reply id, and delete both side maps. This also covers a `Busy` retry and the app's "retry", which lose them today. Add a test with two presses queued behind a running turn. M

## SRV1-02. Owner actions made during a watch run are overwritten when the run ends

- P2, bug, size M
- Where: `src/watch/mod.rs:1110`, `src/watch/mod.rs:1180`, `src/watch/mod.rs:1592-1696`
- Problem: A run loads the watch state, waits for the model (up to the watch timeout) and saves its old copy. Send, skip, edit and reopen change the same file in the meantime without a lock. An edited draft is lost: the new card shows all its buttons, but pressing Send expires it with «Карточка или действие больше не доступны». A pending edit prompt is lost too, so the owner's new draft goes to the active chat as a normal message.
- Fix: Keep the state behind a per-watch mutex and apply the run result to freshly loaded state after the model turn. M

## SRV1-03. After one failure the alert relay stops using the Telegram channel until restart

- P2, bug, size S
- Where: `src/alert_relay.rs:225-229`, `src/alert_relay.rs:312-319`, `src/lib.rs:357`, `src/reload.rs:209-213`, `tests/alert_chat.rs:443`
- Problem: `route` returns the stored status, and nothing refreshes a failed one. A single failed `sendMessage`, or a failed check at startup, sends every new alert to the owner's private chat until the process restarts or the configured target changes. Watches recheck their chat on each run.
- Fix: Recheck an unusable target before the next head, at most once a minute, and drop the manual `check()` calls from the test. S

## SRV1-04. Alerts and alert updates that Telegram refuses are never retried

- P2, bug, size M
- Where: `src/alert_relay.rs:372-396`, `src/alert_relay.rs:440`
- Problem: The new status is remembered even when both the edit and the comment failed, so the channel can keep showing a resolved alert as firing. `Delivered::Failed` is discarded. Events skipped by a lagging receiver, and those that arrive while the process is down, are not caught up. The relay shares a 512-event broadcast with all chat deltas and handles alerts one at a time, including a wait for the forwarded copy.
- Fix: Save the version only after a successful delivery, and reconcile stored alerts against stored heads at start, after a lag and on a timer. M

## SRV1-05. Telegram `/sync` blocks the whole bot while sources refresh

- P2, bug, size S
- Where: `src/telegram/mod.rs:721`, `src/telegram/mod.rs:816`, `src/telegram/mod.rs:832-835`, `src/tracks/mod.rs:535-567`, `src/watch/mod.rs:965-997`
- Problem: The poll loop awaits `tracks.sync()`, which runs `refresh_watch` and waits up to the watch timeout plus 30 seconds. During that time the bot handles no messages, buttons or `/cancel`, and does not see forwarded alert copies. The app starts the same sync in a task (`src/conversations.rs:42`). Local commands and worker buttons block the loop in the same way, but for less time.
- Evidence: the blocking is confirmed by reading. How long it lasts live is plausible only: no instance config in this repository sets `refresh_watch`, and overlays are kept elsewhere.
- Fix: Spawn sync, local commands and worker actions, and make `Tracks.syncing` refuse a second concurrent sync. S

## SRV1-06. Rate-limited Telegram calls are dropped, so answers stay cut

- P2, bug, size S
- Where: `src/telegram/client.rs:80-103`, `src/telegram/mod.rs:1315-1338`, `src/telegram/mod.rs:1389`
- Problem: The client ignores `parameters.retry_after` in a 429 reply. The final edit of a streamed answer is tried once and its error is dropped, so the owner keeps a partial text or "…". A watch card refused this way is only logged, while its item is marked as seen and never shown in Telegram again.
- Fix: Honour `retry_after` in `call` with a small limit, retry the final edit, and send the text as a new message if the edit still fails. S

## SRV1-07. A worker interrupted while starting blocks its track forever

- P2, bug, size S
- Where: `src/tracks/store.rs:666-687`, `src/tracks/store.rs:734-764`, `src/tracks/worker.rs:236-245`, `src/tracks/worker.rs:349-375`
- Problem: `claim_worker` stores `starting` before the remote spawn. If the process stops before `finish_worker`, the row stays. It counts as active, so the card has no worker buttons, but `watched_workers` skips it, so nothing ever resolves it.
- Fix: At start, look for the spawned thread by its press id, and otherwise mark the row failed so the button returns. S

## SRV1-08. Buttons on «Готово», stale and «Обновление» cards do nothing

- P2, bug, size S
- Where: `src/watch/mod.rs:1409-1423`, `src/watch/mod.rs:1486`
- Problem: These follow-up cards are sent with the watch's action buttons, but the key returned by `deliver` is discarded. A press answers «Карточка или действие больше не доступны», and a quoted reply goes to the active chat without the item.
- Fix: Remember the returned key for the item, or send these cards without actions. S

## SRV1-09. Telegram suggestion buttons and confirmations go to the active chat

- P2, bug, size M
- Where: `src/telegram/mod.rs:820-829`, `src/telegram/mod.rs:1106-1123`, `src/telegram/mod.rs:1152-1191`, `src/watch/mod.rs:1755`
- Problem: A suggestion button sends its text to whichever chat is active, not to the session of its message, so a follow-up button on a watch summary asks an unrelated chat. A `confirm: true` action has the same gap: its answer is streamed from the watch session, but the message id is not linked to that session, so the owner's "yes" (typed or as a quote) goes elsewhere. Only quoting the original card works.
- Fix: Store the session for each bot message and use it for buttons and quoted replies. M

## SRV1-10. If the watch state cannot be saved, the watch runs in a loop

- P2, bug, size S
- Where: `src/watch/mod.rs:896-903`, `src/watch/mod.rs:1840-1859`, `src/watch/state.rs:255-260`
- Problem: A failed save (full disk, read-only volume) is only logged. The next wake time is computed from the state on disk, stays in the past, and the watch starts again at once, using model quota and sending the same cards. `WatchState::load` also turns an unreadable or corrupt file into an empty state, so old items are delivered again and the file is overwritten.
- Fix: Keep the last scheduled time in memory with a minimum pause after a failed save. On a parse error, move the file aside and report it. S

## SRV1-11. The same source problem notifies the owner on every run

- P2, bug, size S
- Where: `src/watch/mod.rs:1353-1361`, `solutions/agent-host/WATCHES.md` ("Errors")
- Problem: The signature of a reported problem includes the first 80 characters of the model's own wording. New wording for the same failure counts as a new error, although the document promises one message per distinct error.
- Fix: Ask the report for a fixed `source` field and use kind plus source as the signature. S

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
