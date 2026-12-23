# APP2. code-index, bb plugins, currency bot

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

"Run" in the evidence means the real `lib/dispatcher.js` was called with a small fake SDK, or the installed `code-index` 0.2.47 was used. Everything else is confirmed by reading the code and its callers.

## APP2-01. `send` can return an old answer as the answer to a new message

- P2, bug, size S
- Where: `bb-home-dispatcher/lib/dispatcher.js:1191-1202`, `:986`, `:1012`, `:1058-1084`
- Problem: `lastEventSeq` turns any `events.list` error into 0. `send` then returns and stores `afterSeq: 0`, takes the first turn request of the whole thread as its own, and `turn_result` reads that turn. One short SDK failure in a thread with history makes voice or agent-host report the first old answer as the new one. The README promises that earlier turns never leak in.
- Fix: let the error fail `send` before delivery; return 0 only for an empty event list. Add a test. S.

## APP2-02. A failure after delivery makes a retry with the same key send the message twice

- P2, bug, size M
- Where: `bb-home-dispatcher/lib/dispatcher.js:989-1034`, `:1042-1056`, `:865-910`
- Problem: `send` delivers the message, then writes the compaction state and polls events, and only then stores the idempotency record. An error in between returns HTTP 500 although the agent already has the message, and a retry with the same key delivers it again. `spawn` has a smaller gap of the same kind: if `kv.set` fails after the thread was created, a retry creates a second thread.
- Fix: store the idempotency record right after `threads.send`, add `requestSeq` later, and treat a polling error as "request not seen yet". For `spawn`, look up `pluginMetadata.idempotencyKey` before creating. M.

## APP2-03. `compact` leaves no state, so the documented queueing, reminder and cooldown do not work after it

- P2, bug, size M
- Where: `bb-home-dispatcher/lib/dispatcher.js:568-590`, `:145-178`, `:982`, `:1005`; `bb-home-dispatcher/README.md:225-231`; caller `agent-host/crates/agent-host/src/tracks/worker.rs:552-555`
- Problem: nothing ever sets `pending`; the only write is `null`. The code that waits for `thread/compacted`, mode `queue`, the 15-minute timeout and `compactionPending` therefore cannot run. After method `compact`, the next `send` uses mode `auto`, which steers into the live compaction turn, the role reminder is not added and the turn counter is not reset. `compact` also has no cooldown, while agent-host calls it for idle workers on every monitor tick (60 s by default), so a stale context measurement can compact the same thread again.
- Evidence: confirmed, run: the message during compaction went out with mode `auto`, the next one had no reminder and `turns` was 2. Two `compact` calls at the same 90% both reached the SDK. How long bb keeps a stale measurement was not checked, so repeated compaction in real use is plausible; the README names stale measurements as the reason for the cooldown in `send`.
- Fix: write `pending` and `lastCompactionAt` in `compactThread`, and apply the cooldown there. Add tests for `compact` followed by `send` during and after compaction. Or delete the pending branch and correct the README. M.

## APP2-04. The HOUR alert often compares with a rate from two hours ago

- P2, bug, size S
- Where: `currency-bot/crates/currency-bot/src/pipeline.rs:112-136`, `:69-82`; `store/mod.rs:152-164`
- Problem: a record gets the time when the fetch finished, and the baseline must be at least 3600 s older than the current finish time. If this hour's fetch finishes at 12:00:01.0 and the previous one finished at 11:00:01.4, the previous record is 0.4 s too young and the 10:00 record is used. The message still says «за час» ("in an hour"), so a two-hour change can trigger an hourly alert. Any hour whose fetch finishes earlier after the minute than the last one is affected. DAY, WEEK and MONTH shift by one record too, which matters less.
- Fix: store the scheduled slot as the record time, or allow a few minutes of tolerance in the cutoff. Add a test with two different fetch durations. S.

## APP2-05. One Telegram message gives the same rate opposite labels

- P2, bug, size S
- Where: `currency-bot/crates/currency-bot/src/domain/message.rs:11-31`, `:73-81`; `domain/model.rs:87-92`
- Problem: the header prints `sell` as «Покупка» (purchase) and `buy` as «Продажа» (sale), which the README calls deliberate. Alert lines below use the uninverted names, so `sell` is «продажа». A reader sees 487.20 as the purchase rate at the top and as the sale rate in the alert.
- Fix: use one label mapping for the header and the alerts, and update the frozen vectors. S.

## APP2-06. Nobody is told when the currency bot stops getting rates

- P2, design, size S
- Where: `currency-bot/crates/currency-bot/src/app.rs:172-174`; `projects/home/kubernetes/observability/rules/`; `projects/home/kubernetes/currency-bot/manifests/servicemonitor.yaml`
- Problem: the hourly job sends a message only when a threshold fires. If kurs.kz changes its page or blocks the bot, every run fails, the pod stays ready and the channel is silent, exactly as on a day with calm rates.
- Fix: add a rule for several failed hourly runs in a row, and one for no successful run in 3 hours. S.

## APP2-07. `bb profiles providers` accepts a broken list and can block the profile

- P2, bug, size S
- Where: `bb-profiles/server.ts:667-681`; `bb-home-dispatcher/lib/dispatcher.js:288-294`
- Problem: the list is split and stored unchecked. `claude-code,codex,` stores an empty id; the dispatcher then rejects the policy, and `targets` and `spawn` fail with `profiles_unavailable`. A typo such as `claude-cod` is stored too, and the dispatch hook rejects every message of that profile. The neighbouring `machines` command removes empty items and checks ids. `providers` also publishes no change event.
- Fix: parse the list as `machines` does, check ids against `bb.sdk.providers`, publish the event, move the logic to `lib/policy.js` and test it. S.

## APP2-08. A wrong `defaultProfile` silently removes isolation and limits

- P2, bug, size S
- Where: `bb-profiles/server.ts:142-146`, `:198-208`, `:347-349`, `:371-380`
- Problem: `defaultProfile` is a free text setting and `profileFor` returns it without checking that the profile exists. With a typo, every unassigned project gets no profile env, and both allowlists are `null`, which means everything is allowed. Messages run under the machine's plain logins on any provider.
- Fix: reject messages in the `message.dispatch` hook when the resolved profile does not exist, and validate the setting. S.

## APP2-09. "Add project" can create the project on the wrong machine

- P2, bug, size M
- Where: `bb-profiles/server.ts:299-323`
- Problem: the new project always gets the machine of the first existing project with a local source. The form offers no choice and the profile's machine allowlist is not checked. With several machines the path may not exist there, or the dispatch hook rejects every message of the new project.
- Fix: add a machine field, default to the only allowed machine, and refuse a machine outside the profile's allowlist. M.

## APP2-10. `status` says nothing is running when the profiles plugin is down

- P2, bug, size S
- Where: `bb-home-dispatcher/lib/dispatcher.js:653-662`, `:667-669`, `:722-725`
- Problem: the error from the profiles RPC is swallowed and the profile map stays empty. With a `profile` filter, or for a client with a limited scope, every thread is filtered out and the answer is «Работающих тредов нет.» ("No threads are running"). Other methods return `profiles_unavailable`.
- Fix: rethrow the error when a filter or a client scope is used. S.

## APP2-11. Most of `bb-profiles` is never type-checked, built or tested in CI

- P2, tests, size M
- Where: `platform/ci/units.mjs:1214-1222`; `bb-profiles/server.ts`; `bb-profiles/app.tsx`
- Problem: the CI unit runs only `tests/policy.test.js`. The 730 lines of `server.ts` (env isolation, dispatch hook, CLI) and all of `app.tsx` can break and still pass. APP2-07, 08 and 09 are all in the untested file.
- Fix: add `tsc --noEmit` to the unit and a test that registers the plugin with a fake `bb` object. M.

## APP2-12. `status` and `stop` with children see only one page of 200 threads

- P3, bug, size S
- Where: `bb-home-dispatcher/lib/dispatcher.js:548-554`, `:649`, `:681-713`
- Problem: both read one page and filter afterwards. With more than 200 threads, a running child can be left running and a thread can be missing from `status`, although the README says filters apply before `limit`. `status` also reads events and kv one row at a time.
- Evidence: plausible. The SDK documents paging and `countActiveThreads` in the same file already pages, but the thread count of the live server and the sort order of the list were not checked.
- Fix: page through `threads.list`; pass `parentThreadId` for children and add a lookup by lifecycle owner; read rows in parallel. S.

## APP2-13. Dispatcher records are never deleted and contain whole prompts

- P3, design, size S
- Where: `bb-home-dispatcher/lib/dispatcher.js:1275-1277`, `:1388-1390`, `:894-910`, `:141-143`
- Problem: every `send` and `spawn` adds an `idem:*` record whose fingerprint is the full JSON of the parameters, including the message text. `idem:*`, `thread:*` and `compact:*` keys are never removed, so storage grows with each message and keeps old texts for good.
- Fix: store a SHA-256 fingerprint, delete `idem:*` records after a few days, and drop `thread:*` and `compact:*` for deleted threads. S.

## APP2-14. Parallel spawns can exceed `workerLimit`

- P3, bug, size S
- Where: `bb-home-dispatcher/lib/dispatcher.js:809-815`, `:851-862`
- Problem: the count and the spawn run under a lock per idempotency key. Two requests with different keys can both count one active thread with a limit of 2 and both start.
- Fix: use one lock for all spawns around the count and the creation. S.

## APP2-15. Short answers lose underscores in identifiers

- P3, bug, size S
- Where: `bb-home-dispatcher/lib/dispatcher.js:1361-1362`
- Problem: `cleanMarkdown` treats any pair of underscores as emphasis, also inside words. Names in `text` come out wrong.
- Fix: treat `_` as emphasis only at word boundaries. S.

## APP2-16. Two different default reminders, one for a retired role

- P3, docs, size S
- Where: `bb-home-dispatcher/server.js:74-76`; `bb-home-dispatcher/lib/dispatcher.js:41-44`; `bb-home-dispatcher/README.md:44`
- Problem: the plugin setting tells threads they are «рабочий голосовой диспетчер» (the work voice dispatcher), a role removed by decision 83. The library default says "voice agent", as the README does, but production uses the setting.
- Fix: export one default from the library and use it in `server.js`. S.

## APP2-17. A failed currency fetch or Telegram send is not retried

- P3, design, size S
- Where: `currency-bot/crates/currency-bot/src/app.rs:158-175`; `pipeline.rs:112`, `:151-156`; `packages/rust/home-telegram/src/lib.rs:67`
- Problem: one timeout loses the record for that hour, and the next HOUR alert compares with an older one. If Telegram fails, the alert is dropped; the next run compares with a newer baseline and may not fire again. The shared client already tells transient errors apart, but the bot does not use that.
- Fix: retry the fetch and transient Telegram errors two or three times within the same hour. S.

## APP2-18. SQLite calls block async worker threads

- P3, performance, size M
- Where: `currency-bot/crates/currency-bot/src/store/mod.rs:54-84`; `packages/rust/home-sqlite/src/lib.rs:83-123`
- Problem: `Store` puts the async database handle behind a `Mutex` and uses `call_blocking` from HTTP handlers and jobs. A slow query, such as the full history, holds a runtime thread, and all other database calls, including readiness, wait for the mutex. `save_record` also counts the whole table on each insert and the caller ignores the number.
- Fix: make `Store` methods async over `Db::call`, and remove the mutex and the count. M.

## APP2-19. Currency tests do not cover what the README says

- P3, tests, size S
- Where: `currency-bot/crates/currency-bot/src/sources/kurs.rs:78-81`; `telegram.rs:37-43`; `currency-bot/README.md` ("Build and test", "Shared bot token")
- Problem: `oversized_body_is_rejected_by_the_cap` only compares a constant with itself, so it passes if the cap is removed. No test runs the kurs.kz client, so non-2xx and size handling are untested, although the README says fake servers cover kurs.kz. The check for forbidden Telegram methods lists five files plus `telegram.rs`, while the README says any production source.
- Fix: test the client against a local server (200, 500, redirect, oversized body) and scan all files in `src`. S.

## APP2-20. Leftover code and stale docs in the currency bot

- P3, dead-code, size S
- Where: `currency-bot/crates/currency-bot/src/api/mod.rs:46-60`; `sources/kurs.rs:7`; `domain/model.rs:241`; `store/mod.rs:110`, `:248`; `api/history.rs:266-275`; `currency-bot/testdata/store/schema_v1.sql:2`; `currency-bot/README.md` (metrics table)
- Problem: `AlwaysReady`, `NeverReady`, `count_records` and `count_sent_alerts` are used only by tests; `kurs::DEFAULT_URL` is unused; `SentAlert.sent_at` is set but never stored. The schema file names a Go generator that no longer exists. The README omits the job label `render` and the `chatId` field of `/api/trigger`, which falls back to the default chat when the JSON is malformed.
- Fix: move the helpers under `cfg(test)`, delete the unused items, correct the docs, and return 400 for malformed JSON. S.

## APP2-21. The profile switcher can do nothing and hides its errors

- P3, bug, size S
- Where: `bb-profiles/app.tsx:65-91`; `bb-profiles/server.ts:390-397`
- Problem: with two profiles the switcher toggles as soon as it opens, using `active` from localStorage. If another browser changed the profile, the click selects the one already active. If `setActive` fails, the component has returned `null` and the error is never shown. The server stores `active` before it updates the hidden projects, so such a failure leaves the new profile active with the old project list and no change event.
- Fix: wait for the `state` reply before toggling, render the error, and publish the event even if hiding fails. S.

## APP2-22. Unused UI components and dependencies in `bb-profiles`

- P3, dead-code, size S
- Where: `bb-profiles/components/ui/{card,checkbox,dialog,icon,responsive-overlay}.tsx`, `components/ui/overlay-trigger.ts`, `components/ui/hooks/*`, `hooks/useBrowserDimmingModal.ts`, `lib/portal-scope.ts`, `package.json`
- Problem: `app.tsx` imports only `button` and `input`; the listed files are used only by each other. Many packages have no import in the source, including `better-sqlite3`, `hono`, `cron-parser`, `sonner`, `vaul`, `@pierre/diffs` and most Radix packages. They add updates and install time.
- Evidence: the unused files are confirmed by an import search. The packages are plausible: whether `bb plugin build` needs any of them was not checked.
- Fix: delete the files and their packages, then run `bb plugin build` and remove the rest one by one. S.

## APP2-23. `code-index` leaves out imported types from crates with a hyphen in the name

- P3, bug, size S
- Where: `code-index/crates/code-index/src/related.rs:285-293`, `:382-390`
- Problem: the path is split on `-` before `part.replace('-', "_")`, so the replacement never has anything to change. An import from `code_index_core` cannot match the directory `code-index-core`, and simple type names from that crate are missing from "Defined elsewhere, used above". Most crates here have hyphens.
- Fix: also compare whole path parts with `-` replaced by `_`, before splitting on `-`. Add a test with two crates. S.

## APP2-24. `code-index show` does not suggest nested files without an extension

- P3, bug, size S
- Where: `code-index/crates/code-index-core/src/symbols.rs:153-158`
- Problem: for a file without an extension the comparison uses its full path instead of its name, so the distance is too large for anything below the root. The README promises the closest path.
- Fix: use `unwrap_or((file_name(known), ""))`. S.
