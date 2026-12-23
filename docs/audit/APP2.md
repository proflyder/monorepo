# APP2. code-index, bb plugins, currency bot

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

"Run" in the evidence means the real `lib/dispatcher.js` was called with a small fake SDK, or the installed `code-index` 0.2.47 was used. Everything else is confirmed by reading the code and its callers.

## APP2-06. Nobody is told when the currency bot stops getting rates

- P2, design, size S
- Where: `currency-bot/crates/currency-bot/src/app.rs:172-174`; `projects/home/kubernetes/observability/rules/`; `projects/home/kubernetes/currency-bot/manifests/servicemonitor.yaml`
- Problem: the hourly job sends a message only when a threshold fires. If kurs.kz changes its page or blocks the bot, every run fails, the pod stays ready and the channel is silent, exactly as on a day with calm rates.
- Fix: add a rule for several failed hourly runs in a row, and one for no successful run in 3 hours. S.
- Left open: only the rules are missing. The bot already exports `currency_bot_job_runs_total` and `currency_bot_job_failures_total` with `job="hourly"`, which is enough for both. The rules directory belongs to the observability scope.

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

## APP2-11. Most of `bb-profiles` is never type-checked, built or tested in CI

- P2, tests, size M
- Where: `platform/ci/units.mjs:1214-1222`; `bb-profiles/server.ts`; `bb-profiles/app.tsx`
- Problem: the CI unit runs only `tests/policy.test.js`. The 730 lines of `server.ts` (env isolation, dispatch hook, CLI) and all of `app.tsx` can break and still pass. APP2-07, 08 and 09 are all in the untested file.
- Fix: add `tsc --noEmit` to the unit and a test that registers the plugin with a fake `bb` object. M.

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
