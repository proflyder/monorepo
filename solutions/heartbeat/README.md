# heartbeat: external dead man's switch

A Cloudflare Worker that watches whether home is alive. Alertmanager sends the
always-firing `Watchdog` to `/ping`; the Worker stores the time of the last
signal. A Cron Trigger checks for silence and, after more than the grace
period, writes to Telegram through **the same assistant bot** agent-host uses.
When signals return it sends a recovery message.

It knows nothing about a particular home, DNS, namespace or chat; all of that
comes through the project's `env`. Plain JavaScript ES modules, no npm
dependencies, no build step, Workers runtime only. Project wrapper:
[`projects/home/cloudflare/heartbeat`](../../projects/home/cloudflare/heartbeat/README.md).

## Contract

| Request | Response |
|---|---|
| `GET /health` | `200 ok`, no auth, reveals no state |
| `POST /ping` | `200 ok`; needs `Authorization: Bearer <PING_TOKEN>` |
| any other path or method | `404` |
| wrong or missing token | `401` |
| `PING_TOKEN` unset | `503` (fail closed) |

The `/ping` body is the standard Alertmanager webhook JSON. It is not parsed
except for one case: `{"status":"resolved"}` gets `200` but does **not** count
as a sign of life.

## KV state and budget

Keys: `last_ping_unix`, `state` (`up`/`down`), `down_since_unix` (last ping
before going down), `last_reminder_unix`. Each ping writes `last_ping_unix`
once; `state` is written only on an `up`/`down` transition. A ping every
5 minutes is about 288 writes a day against the free plan's 1000; reads and
deletes do not count.

## Configuration

Vars in the project's `wrangler.toml`: `GRACE_SECONDS` (default `900`),
`REMIND_SECONDS` (default `21600`, `0` disables reminders), `SITE_NAME`
(default «дом», "home", used in the Telegram text). Secrets, only through
`wrangler secret put`: `PING_TOKEN`, `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID`.

Messages are in Russian (the owner reads them), `parse_mode: HTML`, with
`SITE_NAME` escaped. The bot token is part of the Bot API URL, so neither the
URL nor the response body is logged.

## Behaviour

- First run: until the first ping arrives, cron stays silent; otherwise a fresh
  deploy would fire a false alert.
- A ping while `down` sends a "connection restored" message and goes `up`.
- Silence over `GRACE_SECONDS` sends "home has been silent for N minutes: no
  heartbeat from Alertmanager (power, internet, Proxmox, K3s, Alertmanager)"
  and goes `down`. While `down`, a reminder at most every `REMIND_SECONDS`.
- If Telegram is down, the state does not change and the next cron retries.
  If the recovery message fails, Alertmanager gets `502` and retries the ping.
  A KV write failure can produce one duplicate message: at-least-once on
  purpose.

## Tests

```bash
node --test solutions/heartbeat/src/*.test.js
```

`node:test`, no npm. Covers the pure `decidePing`/`decideCron`, payload
parsing, constant-time token comparison, the `/ping` and `/health` routes, KV
writes, Telegram sending and delivery failures, with KV and `fetch` mocked.
