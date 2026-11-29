# voice-proxy

An OpenAI-compatible passthrough that makes assistant replies safe for
Piper TTS. It is a Rust service (`crates/voice-proxy`) on the shared
`packages/rust` core layer, deployed as a static-musl distroless image next to
Hermes.

```text
Home Assistant conversation agent
  → POST /v1/chat/completions        this proxy
  → POST /v1/chat/completions        Hermes (HERMES_UPSTREAM)
  ← SSE / JSON                       links, citations and Markdown stripped
```

The proxy is **not** an authentication boundary. The client `Authorization`
header is forwarded verbatim; network policy in front of the Pod is the
boundary. The default bind is loopback.

## HTTP surface

| Method | Path | Behaviour |
|---|---|---|
| `GET` | any | Blind passthrough to Hermes; status, body and `Content-Type` relayed |
| `POST` | `/v1/chat/completions` | Cancel guard → (voice router) → `model_options.reasoning_effort` → buffered or streaming relay |
| `POST` | any other | Body is parsed and re-serialised, then proxied |
| other | — | `501 Not Implemented` |

* **Cancel guard.** An exact, normalised match of the last user message against
  the cancel phrases answers `" "` locally (HTTP 200, `id=chatcmpl-ricardo-cancel`)
  and never opens a Hermes turn. A whitespace-only body keeps HA's assistant
  message valid while `tts_input.strip()` still skips TTS.
* **Streaming.** Only `content` deltas and the `assistant` role are forwarded;
  the chunk fields `id`, `object`, `created`, `model` are whitelisted;
  `reasoning_content`, tool calls, tool progress and status events never reach
  HA. `[DONE]` is emitted only after every choice reported a `finish_reason`, and
  a finish frame is always written after the tail it belongs to. A mid-stream
  failure emits exactly one `{"error":…}` SSE frame and closes, never a second
  HTTP response.
* **Buffered.** `choices[].message.content` of a `200` reply is sanitised;
  everything else is relayed unchanged.
* **Timeouts.** 180 s per upstream request. Responses are close-delimited
  (`Connection: close`), and SSE frames are flushed one at a time so Piper can
  start on the first sentence.
* **Client disconnect** cancels the upstream request context, so a closed HA
  connection also interrupts the Hermes turn.
* **Body limit.** 10 MiB; a larger request is answered with the OpenAI-shaped
  503 error.
* **Errors.** Any upstream `>= 400` is normalised: a JSON `error` object is kept,
  a string `error` is wrapped, anything else becomes
  `{"error":{"message":"Hermes upstream returned HTTP <n>","type":"server_error","code":"upstream_error"}}`.
  HA's llama_cpp adapter calls `.get` on the error value, so it is always an
  object.

## Sanitising

`sanitize_text` removes whole citation parentheses, unwraps Markdown links,
deletes bare URLs, strips `#`/list prefixes and `*_` backtick `~` marks,
drops empty parentheses and collapses whitespace. `StreamingSanitizer` releases
complete sentences only at a boundary outside links/parentheses and followed by
whitespace, holds the tail until the stream ends, and never speaks a truncated
link or `http` fragment.

Whitespace classes are written out explicitly (`[\p{Z} …]`) instead of `\s`,
because RE2's `\s` is ASCII-only while the speech rules need the Unicode space
set (NBSP, U+202F, NEL, ideographic space).

## Voice routing

When `HERMES_HA_URL`+token **and** `HERMES_VOICE_GATEWAY_URL`+token are all
present, each chat turn is routed before Hermes:

1. the cancel guard answers `" "` locally and returns — no HA read, no gateway
   call, no upstream turn;
2. only a plain final user message is routed (a tool result, an assistant
   message or a multi-part content array is forwarded unchanged);
3. the profile is read from `HERMES_VOICE_PROFILE_ENTITY` and mapped after
   NFKC + Unicode case folding (`work|рабочий|рабочий профиль` → `work`,
   `personal|личный|личный профиль` → `personal`);
4. `POST /v1/voice/utterance` asks the gateway where the phrase belongs.

| Profile read | Gateway | Result |
|---|---|---|
| failed / unmapped | not called | `Не могу подтвердить профиль.` — fail-closed for every profile |
| any | error | `work`: `Сервер агентов недоступен.`; `personal`: forwarded to Hermes |
| any | `route=hermes` | forwarded to Hermes unchanged |
| any | `route=bb` with `ok:true`, `threadId`, `afterSeq` | ack spoken locally, Hermes never called, final answer announced later |
| any | `route=local` | the gateway phrase is spoken locally |
| any | unknown route or `ok:false` | `Сервер агентов недоступен.` — never forwarded |

An acknowledgement is always shaped with `EnsureNotQuestion`, because HA
starts continued conversation when a reply ends with `?`.

Only a fresh successful profile read is cached (`HERMES_VOICE_PROFILE_CACHE_MS`,
2 s). A failed read is unknown and clears the cache, so a stale profile is never
used.

Logs contain the outcome, profile, character count and stream flag — never the
recognised text or the speech.

## Instance routing

`ASSISTANT_ROUTES_FILE` (YAML) maps the station profile to an assistant
instance and the instance to its upstream and key:

```yaml
profiles:
  personal: {instance: legacy, on_gateway_down: forward}
  work: {instance: work, on_gateway_down: refuse}
instances:
  legacy: {upstream: "http://127.0.0.1:8642"}
  work: {upstream: "http://agent-host-work.agent-host-work.svc.cluster.local:8642", key_file: /run/assistant-keys/work}
```

A forwarded completion goes to the profile's instance; with `key_file` the
proxy replaces `Authorization` with that key, without it the caller's header
passes through. `on_gateway_down` replaces the hard-coded work/personal
fallback. Without the file one `default` instance on `HERMES_UPSTREAM` keeps
the previous behaviour. Both profiles must point to a listed instance.

## Late answers

A routed `bb` turn is polled in the background for up to
`HERMES_VOICE_RESULT_TIMEOUT` (900 s), with a `HERMES_VOICE_RESULT_WAIT`
(25 s) long-poll and a `HERMES_VOICE_RESULT_RETRY` (2 s) pause after a gateway
error. A timeout, a gateway error or a still-running turn speaks nothing.

An empty successful answer becomes `Готово.`; an explicitly `failed` turn
becomes `Агент завершил работу с ошибкой.` The text is sanitised and shortened
(`HERMES_VOICE_ANNOUNCE_MAX_CHARS`, 200 runes). A question keeps its trailing
`?` and prefers the last question sentence when the answer is too long.

Announcement channel:

* a statement runs `HERMES_VOICE_ANNOUNCE_SCRIPT` with
  `{message, chime:false}`;
* a question calls
  `assist_satellite.start_conversation` on `HERMES_VOICE_SATELLITE` with
  `{start_message, preannounce:false}`, which speaks and then keeps listening;
* if that call fails, the script is tried, so the answer is never lost.

## Dispatcher updates

Turns the owner did not start by voice arrive on `/v1/voice/updates`. The poller
bootstraps without history (cursor only), then long-polls with the cursor and a
25 s wait. Errors back off 2 s → 60 s and never speak or reach Hermes.

* **Queue on:** every non-owner item with non-empty `spoken` is enqueued to
  `voice-work` regardless of the current speaker profile. An item older than
  `HERMES_VOICE_ANNOUNCE_TTL` is skipped. On bootstrap the cursor is rewound by
  `HERMES_VOICE_UPDATES_RESCAN` (300), so a restart re-enqueues recent
  completions; the idempotency key drops duplicates.
* **Queue off:** the profile is re-read (no cache) and the whole batch is joined
  into one utterance, spoken only in the work profile.

## Durable announcement queue

The queue needs `HERMES_SCHEDULER_URL`+token and `HERMES_VOICE_QUEUE` ≠ 0; the
consumer additionally needs routing.

**Producer.** One `EnqueueTask` with `taskType=voice.announce`,
`queue=voice-<profile>`, `idempotencyKey=voice:<thread>:<seq>`,
`runAtUnix` as a decimal string and `payloadJson`:

```json
{"text":"…","profile":"work","thread_id":"thr_…","seq":"done:42","created_unix":1700000000}
```

Those keys, the queue names and the idempotency key are a wire contract: a
consumer built against this format can drain any producer's events. The golden
test in `domain::queue_payload` pins the exact payload bytes and feeds them
back to the consumer. When enqueueing fails the answer is announced directly.

**Consumer** (`voice-proxy-home`, lease 120 s, one event at a time):

* leases only the current profile's queue and only when the satellite is
  `idle` and the media player is not `announcing` (unknown/unavailable is
  busy; music `playing` is fine);
* an empty `text` is acked `ACK_OUTCOME_SKIPPED/empty_text`;
* an event older than the TTL (3 h) is acked `ACK_OUTCOME_SKIPPED/stale`
  without speaking;
* an answer that waited more than 2 minutes is prefixed
  `Пока вас не было: `;
* after a successful announcement the consumer waits up to 10 s for the station
  to report busy, then up to 180 s for it to become idle, and only then acks
  `ACK_OUTCOME_DELIVERED` (detail `idle_timeout` if it never settled);
* a failed announcement is **not** acked: the lease expires back to `PENDING`.

## App chat relay

The Android chat (`mcp-gateway` `/v1/chat/*`) needs Hermes' sessions API,
which listens only on loopback inside the Hermes Pod. The proxy is already in
that Pod, so it carries a second, optional listener that relays only the app's
own sessions: `HERMES_CHAT_RELAY_SESSION` (`home-app`) and ids starting with
`HERMES_CHAT_RELAY_PREFIX` (`app_`; ASCII letters, digits, `_`, `-`, at most
96 characters):

| Method | Path | Rule |
|---|---|---|
| `POST` | `/api/sessions` | JSON body `id` must be an app session |
| `GET` | `/api/sessions/<session>` | read the session (auto title) |
| `PATCH` | `/api/sessions/<session>` | body may only contain `title`; `archived` and the rest are refused, Hermes archive triggers retention deletion |
| `DELETE` | `/api/sessions/<session>` | delete the session |
| `POST` | `/api/sessions/<session>/chat/stream` | the SSE body is passed through unchanged |
| `GET` | `/v1/health` | Hermes health, read-only |
| `GET` | `/v1/skills`, `/v1/toolsets` | installed skills and `api_server` toolsets for the app Hermes screen, read-only |
| `GET` | `/api/sessions?source=<telegram\|api_server>` | read-only list; the relay rewrites the query to `source` + `limit=30`, any other source is `403` |
| `GET` | `/api/sessions/<session>/messages` | read-only; allowed only when Hermes reports the session `source` as `telegram` or `api_server`; the relay asks for `order=latest&limit=40` |

The read-only routes serve the mcp-gateway Hermes panel (`/report` answers,
recent voice turns); nothing on them can create, change or delete a session.
Everything else answers `404`; a wrong caller token `401`; another session or
a refused field `403`. The caller presents `HERMES_CHAT_RELAY_TOKEN_FILE`
(`k8s/home-assistant/hermes-chat-relay`); upstream calls carry
`Authorization: Bearer <API_SERVER_KEY>` from `HERMES_API_KEY`, so the gateway
never sees the Hermes key. The listener is off unless
`HERMES_CHAT_RELAY_LISTEN` is set; the deployed port and its firewall rule are in
[`docs/NETWORK.md`](../../docs/NETWORK.md).

## Configuration

All values come from the environment. A default applies only when the variable
is **unset**, not when it is set to an empty string.

| Variable | Default | Meaning |
|---|---|---|
| `HERMES_UPSTREAM` | `http://127.0.0.1:8642` | OpenAI-compatible upstream |
| `HERMES_PROXY_BIND` | `127.0.0.1` | Listen address |
| `HERMES_PROXY_PORT` | `8643` | Listen port |
| `HERMES_VOICE_REASONING_EFFORT` | `low` | Injected as `model_options.reasoning_effort` |
| `HERMES_HA_URL` | — | Home Assistant base URL (routing) |
| `HERMES_HA_TOKEN_FILE` | — | HA token file; wins over the inline value |
| `HERMES_HA_TOKEN` | — | HA token, inline fallback |
| `HERMES_VOICE_GATEWAY_URL` | — | mcp-gateway voice base URL (routing) |
| `HERMES_VOICE_GATEWAY_TOKEN_FILE` | — | Gateway token file |
| `HERMES_VOICE_GATEWAY_TOKEN` | — | Gateway token, inline fallback |
| `HERMES_VOICE_PROFILE_ENTITY` | `input_select.ricardo_voice_profile` | Profile `input_select` |
| `HERMES_VOICE_PROFILE_CACHE_MS` | `2000` | Successful-read cache TTL |
| `HERMES_HA_TIMEOUT` | `3` | HA request timeout, seconds |
| `HERMES_VOICE_GATEWAY_TIMEOUT` | `5` | Gateway request timeout, seconds |
| `HERMES_VOICE_RESULT_TIMEOUT` | `900` | Result long-poll budget, seconds |
| `HERMES_VOICE_RESULT_RETRY` | `2` | Result retry pause, seconds |
| `HERMES_VOICE_RESULT_WAIT` | `25` | Result long-poll wait, seconds |
| `HERMES_VOICE_UPDATES` | `1` | Dispatcher updates poller; `0/false/no/off` disables |
| `HERMES_VOICE_UPDATES_RETRY` | `2` | Updates retry minimum, seconds |
| `HERMES_VOICE_UPDATES_RESCAN` | `300` | Bootstrap rescan window with the queue on |
| `HERMES_VOICE_ANNOUNCE_MAX_CHARS` | `200` | Announcement truncation limit |
| `HERMES_VOICE_ANNOUNCE_SCRIPT` | `script.schedule_announce` | Statement announcement script |
| `HERMES_VOICE_SATELLITE` | `assist_satellite.iandeks_stantsiia_midi_assist_satellite` | Satellite entity |
| `HERMES_VOICE_MEDIA_PLAYER` | `media_player.iandeks_stantsiia_midi_media_player` | Media player idle gate |
| `HERMES_CHAT_RELAY_LISTEN` | — | `host:port` of the app chat relay; empty disables it |
| `HERMES_CHAT_RELAY_SESSION` | `home-app` | The legacy app session the relay accepts |
| `HERMES_CHAT_RELAY_PREFIX` | `app_` | Prefix of the other app sessions; empty admits only the legacy one |
| `HERMES_CHAT_RELAY_TOKEN_FILE` | — | Caller Bearer file (mcp-gateway) |
| `HERMES_CHAT_RELAY_TOKEN` | — | Caller Bearer, inline fallback |
| `HERMES_API_KEY_FILE` | — | Hermes `API_SERVER_KEY` file for relayed calls |
| `HERMES_API_KEY` | — | Hermes `API_SERVER_KEY`, inline fallback |
| `HERMES_SCHEDULER_URL` | — | Scheduler base URL (durable queue) |
| `HERMES_SCHEDULER_TOKEN_FILE` | — | Scheduler token file |
| `HERMES_SCHEDULER_TOKEN` | — | Scheduler token, inline fallback |
| `HERMES_VOICE_QUEUE` | `1` | Durable announcement queue; `0/false/no/off` disables |
| `HERMES_VOICE_CONSUMER` | `voice-proxy-home` | Scheduler consumer id |
| `HERMES_VOICE_ANNOUNCE_TTL` | `10800` | Announcement TTL, seconds |

A `*_FILE` variable wins over its inline counterpart and is **re-read on every
use**, so a rotated mounted secret needs no restart. A configured but unreadable
file yields an **empty** secret and does not fall back. Routing is enabled only when
`HERMES_HA_URL`+token **and** `HERMES_VOICE_GATEWAY_URL`+token are present, so
a partially configured deployment keeps the plain sanitiser behaviour. The
queue additionally needs `HERMES_SCHEDULER_URL`+token.

## Diagnostics

The container has no shell, so checks are subcommands:

```text
voice-proxy -healthcheck   # load config, then GET <upstream>/v1/models (any status below 500 = up; 401 from an API-key Hermes is fine)
voice-proxy -status        # redacted JSON summary; never a token value
```

`-status` reports `routing_enabled`, `updates_enabled`, `queue_enabled`,
`queue_consumer_enabled`, the profile/announce entity ids, the rescan and TTL
settings, the result budget and whether each token is configured. It never
prints a token value.

Logs go to stderr as `voice-proxy: <message>`, with an uppercase `ERROR` level
for real failures so the rollout log scan keeps working. They carry outcome,
profile, counts and timings only — never recognised speech.

## Architecture

`crates/voice-proxy/src`: `domain/` is pure logic without I/O (sanitize,
cancel, profile, routing table, announce shaping, queue payload, clock);
`services/` holds HA, gateway, router, late answers, updates poller and the
durable queue; `api` is the axum surface; `config` the env contract. Clock and
token sources are injected, so the domain is deterministic in tests.
`home-worker` owns the lease → handle → ack loop; the consumer supplies a
`Gate` (profile + idle station) and a `Handler` (stale/empty/announce).

The cancel phrases are the exact ones registered by the HA custom_sentences
`StationCancel` intent; the guard must never become fuzzy matching.

## Tests

```text
cargo test -p voice-proxy
bazel test //solutions/voice-proxy/crates/voice-proxy:unit_tests
bazel build //solutions/voice-proxy:voice-proxy_image
```

Behaviour is pinned by table-driven tests next to each module: one case per
branch of `sanitize_text`, `ensure_not_question` and `announce_text`, plus a
streaming test that feeds the same text char-by-char and at every split index.
`domain::queue_payload` pins the `voice.announce` payload bytes and feeds them
to the consumer. HTTP dependencies are local `axum` servers in the unit tests
(Home Assistant, Hermes upstream, gateway and scheduler); the golden HTTP
fixtures in `testdata/contract/` are replayed by `home-contracttest`.
