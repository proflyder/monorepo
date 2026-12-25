# phone-push

Delivery to the owner's phone through **FCM HTTP v1**: find my phone and plain
notifications. The service is stateless: device tokens live in the scheduler,
and the FCM service account is this process's only secret.

```
agent-host ──MCP── mcp-gateway ──phone_find / phone_notify──▶ phone-push
scheduler ──sync───────────────────────────────────────────────▶ │
secrets-gateway ──notify (audit)───────────────────────────────▶ │
                                                             │  GET /v1/push/devices
                                                             ▼
                                                        scheduler (token registry)
                                                             │
                                                     OAuth2 + FCM HTTP v1
                                                             ▼
                                                fcm.googleapis.com ──▶ phone
```

Why the registry is in the scheduler and sending is here:

- The phone already authenticates to **one** endpoint with **one** bearer
  token (scheduler, control, intercom). A separate push endpoint would add
  another Remote Config address and another credential on the phone.
- The scheduler is the durable owner of home state (SQLite on a PVC), so the
  registry survives restarts. It **sends nothing**, which keeps delivery out of
  the scheduler.
- The sender is stateless, rolls out and restarts without migrations, and is
  the only holder of the Google credential (neither the gateway nor the
  assistants see it).

## Contract

Bearer is the service token (`PUSH_SERVICE_TOKEN_FILE`, required, no
fallback), compared in constant time; `agent-signal` has another token. App tokens are not accepted. Device
tokens are never returned or logged; responses carry only counters.

| Method | Purpose |
|---|---|
| `POST /v1/push/find` `{reason?, deviceId?}` | high-priority data-only message with a TTL of 60 s, so an offline phone does not start ringing later: the app rings loudly (`USAGE_ALARM`, bypasses DND, full-screen intent) until the found button or 60 s |
| `POST /v1/push/notify` `{title, body, deepLink?, data?, deviceId?, module?}` | plain notification (data-only): title, text, deep link and up to 8 `data` pairs (key up to 32, value up to 256 chars; reserved `type`, `title`, `body`, `notificationId`, `deepLink`, `module`); the app draws it in channel `home_notifications` in the theme colour |
| `POST /v1/push/sync` `{entity, op, id?, originDeviceId?, targetDeviceId?}` | silent data-only message at normal priority: an entity changed, the app fetches it ([details](../../projects/home/kubernetes/phone-push/README.md)) |
| `POST /v1/push/agent-signal` | signal of [agent-hub](../agent-hub/README.md) that an agent finished or waits; own token, see "Agent signals" |
| `GET /v1/push/devices` | ids, names and platforms of registered phones, **no tokens**; the gateway matches names against them |
| `GET /healthz`, `GET /readyz` | probes without a token |

`deviceId` is the phone's stable identity from the app, not the FCM token.
Without it the message goes to every phone; with it, to exactly one. Response:
`{"sent": n, "failed": m, "unregistered": u, "devices": k}`. A dead token
(`UNREGISTERED`) is removed from the registry and counted in `unregistered`.
When the scheduler cannot list the phones, the answer is `502`, so an outage
never looks like "no phone registered".

Phones are served in parallel in a task of their own: a caller that times out
does not cancel the delivery or its history rows. A send that FCM answers with
`401`, `429` or `5xx` is repeated once; a send without any answer is not, as FCM
may have delivered it.

After a successful delivery the service writes a history row to the scheduler
(`POST /v1/push/history`) per delivered `deviceId`. The row `id` is generated
up front and sent in FCM `data` as `notificationId`, so a retry after a
timeout does not create a second row. Writes run after the fan-out, in
parallel, and never block delivery; a failed write is only logged and does not
change the counters. The phone reads history from the same scheduler address
(`GET /v1/push/history`).

`mcp-gateway` resolves names, including Russian declensions of the owner's
name, against `GET /v1/push/devices`; the sender stays a simple fan-out.

`module` (a module id from `home-app-auth`, e.g. `alerts`, `chat`) narrows the
recipients to devices whose token has that module and is passed in FCM `data`;
the app hides `module=secrets` content from the lock screen
(`VISIBILITY_SECRET`). phone-push passes it to `GET /v1/push/devices?module=`
unchecked. The scheduler rejects an unknown id with `400`, and phone-push then
answers `502` and logs a `warn` "push registry unavailable … HTTP 400": the
push goes to nobody (fail closed), not to everybody. There is no metric (phone-push has no metrics endpoint); alert on
the log. Senders (mcp-gateway) take the id from the `Module` enum, not a
string.

## Agent signals

`POST /v1/push/agent-signal` takes the push request of
[hub-relay](../agent-hub/crates/hub-relay/README.md) and sends FCM data with
`type=agent_signal`, `v=1`, `kind`, `node_id`, `ref` and `occurred_at_unix_ms`.
An unknown field is refused, so no text can pass. The bearer comes from
`PUSH_AGENT_SIGNAL_TOKEN_FILE`. Without that file, or if it holds the service
token, the route does not exist and the service runs as before. The file is read
at start.

The relay acknowledges a signal on any 2xx answer, so 200 means that FCM took it
for at least one phone:

| Answer | Meaning |
|---|---|
| 200 `delivered`, `duplicate` | sent now, or within the last 2 hours |
| 400, 413 | wrong format, more than 512 bytes |
| 401 | wrong token |
| 409 | the same signal is being sent; repeat later |
| 429 with `Retry-After` | more than 30 signals a minute from one node or 60 in total |
| 502 | registry or FCM failed, or no phone is registered; repeat |

- Recipients are phones with the module `system`, where the app shows machines.
  An enrolled phone without that module gets no signals.
- Delivery goes on when the relay stops waiting after 5 seconds. The repeat then
  gets 409 or `duplicate`.
- Sent signals are remembered in memory, so a restart can cause one repeated
  notification; the app replaces the notification with the same `ref`. The rate
  limit also bounds this memory.
- There is no history row, because the signal has no text.
- `signal_contract_tests` sends each kind with the sender code of the relay and
  compares the FCM data with the constants in the Android decoder.

## FCM

`PUSH_FCM_SERVICE_ACCOUNT_FILE` is the service account JSON. RS256 signing
(`ring`), exchange for an access token at `oauth2.googleapis.com/token`,
cached in memory until expiry minus a minute. Nothing is written to disk.

Every message is **data-only**, never with a
`notification` block. Otherwise, while the app is in the background, the FCM
SDK draws the tray entry with the app icon and no colour instead of the app
drawing it with the theme colour, channel and deep link. Text and extra pairs
go in FCM `data`; every label and action on the phone comes from app
resources.

## Environment

Required: `PUSH_SERVICE_TOKEN_FILE`, `PUSH_SCHEDULER_URL`,
`PUSH_SCHEDULER_SERVICE_TOKEN_FILE` (`scheduler-auth#service_token`),
`PUSH_FCM_SERVICE_ACCOUNT_FILE`. Optional: `PUSH_LISTEN` (`0.0.0.0:8095`),
`PUSH_TIMEOUT` (`10s`, 0.5 to 60 s per request), `PUSH_AGENT_SIGNAL_TOKEN_FILE`, and `PUSH_TOKEN_URL` /
`PUSH_FCM_URL` for tests.

## Build and tests

```bash
cargo test -p phone-push
bazel test //solutions/phone-push/...
bazel build //solutions/phone-push:phone-push_image
```

The tests are hermetic: fake OAuth and FCM servers, signatures checked with a
real RSA key from `crates/phone-push/testdata/` (a throwaway test-only key on
the Gitleaks allowlist). CI never sends real pushes.

Deployment, secrets and service account setup:
[`projects/home/kubernetes/phone-push/README.md`](../../projects/home/kubernetes/phone-push/README.md).
