# currency-bot

One static Rust binary scrapes
[kurs.kz](https://kurs.kz), stores USD/KZT and RUB/KZT snapshots in SQLite,
sends threshold alerts to one Telegram chat, and serves a small internal JSON
API. It has no bot of its own: it sends with the personal assistant's bot token
and only calls `sendMessage`. Commands and questions about rates go to the
assistant (`/rates`, `/currency_check`, MCP tools `currency_*` in
`solutions/mcp-gateway`). The crate lives in `crates/currency-bot`; the home
deployment is described in
[`projects/home/kubernetes/currency-bot/README.md`](../../projects/home/kubernetes/currency-bot/README.md).

## Behaviour

- **Hourly scrape.** At `HOURLY_MINUTE` (default `0`) the bot fetches
  `https://kurs.kz`, extracts the embedded `var punkts = [...]` array, removes
  IQR outliers per field and averages the best five quotes:
  - `sell` = lowest five (cheapest rate when you buy currency),
  - `buy` = highest five (best rate when you sell currency).
  The `buy`/`sell` labels in the Telegram message are **deliberately inverted**
  relative to the model: "Покупка" prints `sell`,
  "Продажа" prints `buy`.
  A non-2xx response or a body larger than 10 MiB fails the job instead of
  being parsed. A non-positive or non-finite rate is skipped by the threshold
  check, so a broken historical row cannot produce a `+Inf` alert.
- **Alerts only.** The scheduled job does **not** broadcast rates. It sends a
  message only when at least one threshold fires.
- **Thresholds** are evaluated in this order: HOUR, DAY, WEEK, MONTH. Each
  period compares against the newest stored record that is **at least** that
  old (not the record closest to the cutoff).

  | Period | Lookback | Warning | Critical | Re-alert band |
  |---|---|---|---|---|
  | HOUR | 1h | 0.5% | 1.0% | 0.25% |
  | DAY | 24h | 1.0% | 2.0% | 0.50% |
  | WEEK | 168h | 2.0% | 4.0% | 1.00% |
  | MONTH | 720h (30 days) | 3.0% | 5.0% | 1.50% |

  Per period the four checks run in this order: USD sell, USD buy, RUB sell,
  RUB buy. Thresholds are inclusive.
- **Deduplication** uses `sent_alerts` keyed by `(pair, period, rate_type)`:
  1. no previous alert → send;
  2. stored WARNING, candidate CRITICAL → send;
  3. direction changed → send;
  4. rate moved at least the re-alert band since the last alert → send;
  5. otherwise suppress.
  When a threshold no longer fires, the corresponding row is cleared.
- **Retention.** A weekly job at `CLEANUP_WEEKDAY` `CLEANUP_HOUR` (default
  Sunday 00:00) deletes history older than 35 days.
- **Shared bot token.** The assistant long-polls the same bot, so this service
  must never call `setWebhook`, `deleteWebhook` or `getUpdates`: a webhook would
  silently stop the assistant's polling. `telegram::tests` fails the build if
  any production source names those methods, and checks that a send hits only
  `sendMessage`.
- **Time zone.** Schedules run in `TZ` (default `UTC`, any IANA zone).
- **Manual trigger asymmetry (kept intentionally).** `POST /api/trigger`
  (the assistant's `currency_check`) skips dedup reads and always send, but still write
  `sent_alerts` and never save history. This can suppress the next scheduled
  alert until the rate leaves the re-alert band.
- **One message formatter.** `domain::message::format` is the only renderer
  of the channel message. `GET /api/render` (the assistant's `/rates`) runs
  the same fetch and alert plan as the manual trigger and returns that text
  without sending, saving history or touching `sent_alerts`;
  `pipeline::tests` asserts the rendered text equals what the sender gets.
- **Labels.** «Покупка» is the `sell` field and «Продажа» is `buy`, as the
  channel has always shown them; every assistant tool keeps that mapping.

## Configuration

All settings come from the environment. The process fails fast when a required
variable is missing.

| Variable | Required | Default | Meaning |
|---|---|---|---|
| `BOT_TOKEN` | yes | — | Telegram bot token used only for `sendMessage` (the assistant's bot). Never logged. |
| `CHAT_ID` | yes | — | Alert chat id. A comma-separated value is accepted; only the first entry is used. |
| `API_TOKEN` | yes | — | Bearer token for the internal API. Never logged. |
| `DB_PATH` | no | `/data/currency-bot.db` | SQLite file (WAL enabled). |
| `HTTP_ADDR` | no | `:8080` | Internal API listener. |
| `TZ` | no | `UTC` | IANA zone for both schedules. |
| `KURS_URL` | no | `https://kurs.kz` | Rates page (tests/overrides). |
| `TELEGRAM_API_URL` | no | `https://api.telegram.org` | Bot API base URL (tests). |
| `HOURLY_MINUTE` | no | `0` | Minute of every hour for the scrape job. |
| `CLEANUP_WEEKDAY` | no | `sunday` | `0..6` or a weekday name. |
| `CLEANUP_HOUR` | no | `0` | Hour of the weekly cleanup. |
| `LOG_LEVEL` | no | `info` | `debug`, `info`, `warn`, `error`. |

There is no `.env` loader and no secret has a default. The retired
`WEBHOOK_SECRET`, `WEBHOOK_URL` and `WEBHOOK_ADDR` are ignored if still set.

## HTTP

### Listener (`HTTP_ADDR`, default `:8080`)

| Method | Path | Auth | Description |
|---|---|---|---|
| `GET` | `/` | none | `Hello World!` compatibility probe. |
| `GET` | `/healthz` | none | Liveness. |
| `GET` | `/readyz` | none | Readiness; pings the SQLite store. |
| `GET` | `/metrics` | none | Prometheus text exposition. |
| `GET` | `/api/history` | Bearer | Full history or a filtered range. |
| `GET` | `/api/latest` | Bearer | Newest stored snapshot (`404` when empty). |
| `DELETE` | `/api/history` | Bearer | Deletes all history (not `sent_alerts`). |
| `POST` | `/api/trigger` | Bearer | Runs the pipeline in-process, always sends; `html` is the sent message. |
| `GET` | `/api/render` | Bearer | Fresh rates rendered as the channel message (`html`), nothing sent or stored. |

Auth is `Authorization: Bearer <API_TOKEN>` with a constant-time comparison.

`/api/history` filters:

- `?date=YYYY-MM-DD` → `[00:00Z, next midnight)`, so a record at exactly
  `00:00:00.000` belongs only to that day;
- `?from=RFC3339&to=RFC3339` (both required) → inclusive range;
- otherwise the full history, newest first.

An unparseable `date`, `from` or `to` returns `400 Bad Request` with the usual
error envelope and `errorCode=BAD_REQUEST`.

Response shape:

```json
{"records":[{"timestamp":"2026-10-31T12:00:00Z",
  "rates":{"usdToKzt":{"buy":485.5,"sell":487.2},
           "rubToKzt":{"buy":4.85,"sell":4.92}}}],"totalCount":1}
```

```json
{"timestamp":"2026-10-31T12:00:00Z",
 "rates":{"usdToKzt":{"buy":485.5,"sell":487.2},
          "rubToKzt":{"buy":4.85,"sell":4.92}}}
```

```json
{"message":"Currency rates updated and sent to Telegram successfully","executionTimeMs":123}
```

Errors use the compatibility envelope (`timestamp`, `status`, `error`,
`message`, `path`, `errorCode`, `service`, optional `details`). Trigger failures
return `502 EXTERNAL_SERVICE_ERROR` with
`Failed to update and send currency rates: <cause>`.

## Metrics

| Metric | Type | Labels |
|---|---|---|
| `currency_bot_rate` | gauge | `pair` (`USD_TO_KZT`, `RUB_TO_KZT`), `type` (`BUY`, `SELL`) |
| `currency_bot_job_runs_total` | counter | `job` (`hourly`, `trigger`, `cleanup`) |
| `currency_bot_job_failures_total` | counter | `job` |
| `currency_bot_parse_duration_seconds` | histogram | `job` |
| `currency_bot_telegram_send_failures_total` | counter | — |
| `currency_bot_http_requests_total` | counter | `route`, `status` |

## Logs

JSON via `home-telemetry` to stdout (no files, no Promtail). Every line has
`level` and `msg`; business and HTTP lines add `event`:

- `event=currency_rate_updated` with `currency_from`, `currency_to`,
  `rate_buy`, `rate_sell`, `timestamp` (epoch ms);
- `event=http_request` with `http_method`, `http_path`, `http_status`,
  `duration_ms`;
- `event=job_started`, `job_failed`, `cleanup_completed`.

`BOT_TOKEN`, `API_TOKEN` and message bodies are never logged.

## Storage

SQLite through the shared `home-sqlite` single-writer actor (WAL):

- `currency_history(id, timestamp, usd_buy, usd_sell, rub_buy, rub_sell)`,
  index on `timestamp`; `timestamp` is Unix milliseconds UTC.
- `sent_alerts(id, pair, period, rate_type, level, direction, rate_at_alert,
  change_percent)` with a unique index on `(pair, period, rate_type)`.

## Build and test

```bash
cargo test -p currency-bot
bazel test  //solutions/currency-bot/...
bazel build //solutions/currency-bot:currency-bot_image
```

Tests are hermetic: fake HTTP servers cover Telegram and kurs.kz, SQLite uses a
temporary file, and the parser fixture is a captured kurs.kz response with names,
addresses, phones and coordinates stripped. The crate's `unit_tests` target
replays the frozen data below and runs `rustfmt`/`clippy` as separate targets.

`testdata/` is frozen contract data (HTTP goldens, domain vectors, store
schema); see [`testdata/README.md`](testdata/README.md).

The OCI image is one static
`x86_64-unknown-linux-musl` binary on the digest-pinned distroless base, built
without a Docker daemon. Targets:
`//solutions/currency-bot:currency-bot_image`, `:currency-bot_load`,
`:currency-bot_push` (repository `ghcr.io/proflyder/currency-bot`).
