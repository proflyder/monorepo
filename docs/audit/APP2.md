# APP2. code-index, bb plugins, currency bot

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

"Run" in the evidence means the real `lib/dispatcher.js` was called with a small fake SDK, or the installed `code-index` 0.2.47 was used. Everything else is confirmed by reading the code and its callers.

## APP2-06. Nobody is told when the currency bot stops getting rates

- P2, design, size S
- Where: `currency-bot/crates/currency-bot/src/app.rs:172-174`; `projects/home/kubernetes/observability/rules/`; `projects/home/kubernetes/currency-bot/manifests/servicemonitor.yaml`
- Problem: the hourly job sends a message only when a threshold fires. If kurs.kz changes its page or blocks the bot, every run fails, the pod stays ready and the channel is silent, exactly as on a day with calm rates.
- Fix: add a rule for several failed hourly runs in a row, and one for no successful run in 3 hours. S.
- Left open: only the rules are missing. The bot already exports `currency_bot_job_runs_total` and `currency_bot_job_failures_total` with `job="hourly"`, which is enough for both. The rules directory belongs to the observability scope.

## APP2-11. CI does not type-check `bb-profiles`

- P2, tests, size S
- Where: `platform/ci/units.mjs` (unit `bb-profiles`); `bb-profiles/app.tsx`
- Problem: `tests/server.test.js` now registers the plugin and runs its commands, RPC and dispatch hook, but the CI unit installs no npm packages, so a type error in `server.ts` or `app.tsx` still passes.
- Fix: run `npm ci && npm run typecheck` in the unit. S.
- Left open: the script exists; the unit definition belongs to the CI scope.
