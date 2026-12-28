# voice-proxy

An OpenAI-compatible passthrough that makes assistant replies safe for
Piper TTS. It is a Rust service (`crates/voice-proxy`) on the shared
`packages/rust` core layer, deployed as a static-musl distroless image in its
own `voice-proxy` Deployment of the `runtime` release.

```text
Home Assistant conversation agent
  → POST /v1/chat/completions        this proxy
  → POST /v1/chat/completions        agent-host instance of the speaker profile
  ← SSE / JSON                       links, citations and Markdown stripped
```

The proxy is **not** an authentication boundary. The client `Authorization`
header is forwarded verbatim; network policy in front of the Pod is the
boundary. The default bind is loopback.

## HTTP surface

| Method | Path | Behaviour |
|---|---|---|
| `GET` | any | Passthrough to the personal instance with its key; status, body and `Content-Type` relayed |
| `POST` | `/v1/chat/completions` | Cancel guard → (command repair) → (voice router) → `model_options.reasoning_effort` → buffered or streaming relay |
| `POST` | any other | Body is parsed and re-serialised, then proxied |
| other | — | `501 Not Implemented` |

* **Cancel guard.** An exact, normalised match of the last user message against
  the cancel phrases answers `" "` locally (HTTP 200, `id=chatcmpl-ricardo-cancel`)
  and never opens an assistant turn. A whitespace-only body keeps HA's assistant
  message valid while `tts_input.strip()` still skips TTS.
* **Deploy smoke.** The exact normalised phrase of the post-deploy Assist smoke
  (`domain::probe::SMOKE_PHRASE`, the same text as `assist::SMOKE_TEXT` in
  `platform/deploy-rs` and the live HA e2e) is forwarded with
  `x-agent-host-probe: ha-smoke`. agent-host then runs a real turn in a
  throwaway session instead of the pinned speaker session, so the smoke does
  not land in the owner's voice history. The phrase skips the voice router, so
  agent mode cannot send it to the active agent thread either. Changing the smoke text means
  changing all three.
* **Streaming.** Only `content` deltas and the `assistant` role are forwarded;
  the chunk fields `id`, `object`, `created`, `model` are whitelisted;
  `reasoning_content`, tool calls, tool progress and status events never reach
  HA. `[DONE]` is emitted only after every choice reported a `finish_reason`, and
  a finish frame is always written after the tail it belongs to. A mid-stream
  failure emits exactly one `{"error":…}` SSE frame and closes, never a second
  HTTP response.
* **Buffered.** `choices[].message.content` of a `200` reply is sanitised;
  everything else is relayed unchanged.
* **Timeouts.** 180 s to the first byte and between two chunks of a stream; the
  timer restarts with every chunk, so a slow stream has no total limit. Responses are close-delimited
  (`Connection: close`), and SSE frames are flushed one at a time so Piper can
  start on the first sentence.
* **Client disconnect** cancels the upstream request context, so a closed HA
  connection also interrupts the assistant turn.
* **Body limit.** 10 MiB; a larger request is answered with the OpenAI-shaped
  503 error.
* **Errors.** Any upstream `>= 400` is normalised: a JSON `error` object is kept,
  a string `error` is wrapped, anything else becomes
  `{"error":{"message":"Assistant upstream returned HTTP <n>","type":"server_error","code":"upstream_error"}}`.
  HA's llama_cpp adapter calls `.get` on the error value, so it is always an
  object.

## Sanitising

`sanitize_text` removes whole citation parentheses, unwraps Markdown links,
deletes bare URLs, strips `#` and bullet prefixes, backtick and `~` marks, and
`*`/`_` used as emphasis (a single mark inside `2*3` or `my_file` stays),
drops empty parentheses and collapses whitespace. `StreamingSanitizer` releases
complete sentences only at a boundary outside links/parentheses and followed by
whitespace, holds the tail until the stream ends, and never speaks a truncated
link or `http` fragment.

A number at the start of a line is removed only when a neighbouring line has one
too: "1945. The war ended" keeps the year. A stream releases sentence by
sentence and cannot see the next line, so there a list may keep its numbers.

Whitespace classes are written out explicitly (`[\p{Z} …]`) instead of `\s`,
because RE2's `\s` is ASCII-only while the speech rules need the Unicode space
set (NBSP, U+202F, NEL, ideographic space).

## Voice routing

When `VOICE_HA_URL`+token **and** `VOICE_GATEWAY_URL`+token are all
present, each chat turn is routed before the assistant:

1. the cancel guard answers `" "` locally and returns: no HA read, no gateway
   call, no upstream turn;
2. only a plain final user message is routed (a tool result, an assistant
   message or a multi-part content array is forwarded unchanged);
3. the profile is read from `VOICE_PROFILE_ENTITY` and mapped after
   NFKC + Unicode case folding (`work|рабочий|рабочий профиль` → `work`,
   `personal|личный|личный профиль` → `personal`; the Russian values are the HA
   `input_select` options);
4. `POST /v1/voice/utterance` asks the gateway where the phrase belongs.

| Profile read | Gateway | Result |
|---|---|---|
| failed / unmapped | not called | «Не могу подтвердить профиль.» (cannot confirm the profile), fail closed for every profile |
| any | did not act | `work`: «Сервер агентов недоступен.» (agent server unavailable); `personal`: forwarded to the personal instance |
| any | outcome unknown | «Команда могла дойти. Проверь, прежде чем повторять.» (the command may have arrived, check before repeating), never forwarded for any profile; counted as `gateway_unknown` |
| any | `route=assistant` | forwarded to the profile's instance unchanged |
| any | `route=agent` with `ok:true`, `threadId`, `afterSeq` | ack spoken locally, the assistant is never called, final answer announced later |
| any | `route=local` | the gateway phrase is spoken locally |
| any | unknown route or `ok:false` | «Сервер агентов недоступен.», never forwarded |

**Lost gateway answer.** In agent mode the gateway may have delivered the phrase
to an agent thread before its answer is lost, so forwarding it would run the command
twice. The gateway did not act when it is not configured, the connection was
never established, or it answered with a non-2xx status: its utterance handler
returns 200 for every phrase it dispatched, including a failed dispatch.
Anything else after connecting is an unknown outcome: a timeout, a dropped
connection, an unreadable body, or a 2xx body that does not match the contract.

`reqwest` reports the total request timeout the same way during connect and
while waiting for the answer; only its separate `connect_timeout` produces an
error with `is_connect()`. The gateway client therefore limits connecting to
half of `VOICE_GATEWAY_TIMEOUT`, so an unreachable gateway still counts as one
that did not act.

**Client retries.** Home Assistant's `openai` client repeats a completion up to
twice after a 409, a 5xx or a cut body. Every chat completion response carries
`x-should-retry: false`, which that client honours. The exception is an
assistant that was never reached: that 503 carries `true`.

An acknowledgement is always shaped with `EnsureNotQuestion`, because HA
starts continued conversation when a reply ends with `?`.

Only a fresh successful profile read is cached (`VOICE_PROFILE_CACHE_MS`,
2 s). A failed read is unknown and clears the cache, so a stale profile is never
used.

Logs contain the outcome, profile, character count and stream flag — never the
recognised text or the speech.

## Command repair

Home Assistant runs a local command only when speech recognition got every word
right. A text that matched nothing arrives here, and before the assistant the
proxy tries a small deterministic repair, configured by `VOICE_REPAIR_FILE`:

1. a text longer than `max_words` is free speech and is left alone;
2. a leftover of the wake word is removed at the start: a whole word from
   `wake_word.words`, or a prefix from `wake_word.prefixes` glued to the first
   word when at least three letters remain;
3. whole words from `vocabulary` are replaced.

If nothing changed, Home Assistant is not called. Otherwise the candidates go in
one request to its debug command `conversation/agent/homeassistant/debug`, which
names the matching intent and runs nothing. A candidate runs, through
`/api/conversation/process` with the configured `agent`, only when all of this
holds:

- the whole text matches a custom sentence. Built-in intents and sentence
  triggers are ignored;
- the intent is listed in `intents`. An unlisted one is never run;
- the permission allows the kind of repair: `any`, or `wake_word`, where every
  word of the command was recognised and only the wake word leftover was cut;
- no other candidate matches a different custom intent.

A repaired cancel phrase is answered with silence and needs no Home Assistant.

| What happened | Result |
|---|---|
| recognition failed or took over `VOICE_RECOGNIZE_TIMEOUT` | nothing ran, the original text goes to the assistant |
| no permitted match | the original text goes to the assistant |
| Home Assistant answered, also with a handling error | its answer is spoken |
| connection refused, a 4xx, or `no_intent_match` | nothing ran, the original text goes to the assistant |
| timeout, dropped connection, 5xx or unreadable answer after sending | «Команда могла дойти. Проверь, прежде чем повторять.», no repeat and no assistant |

The request from Home Assistant has no device, satellite or conversation id, so
a repaired command runs without them. List only intents that do not use them.
The command and its answer stay in the assistant agent's conversation history in
Home Assistant. The answer never ends with a question mark, so listening does
not continue, the same as after a local command.

A reply to a question is not repaired: when the previous assistant message in
the request ends with `?`, "yes, turn it off" belongs to the assistant.

The log line `command_repair` has the outcome and the length of the text.

## Instance routing

`ASSISTANT_ROUTES_FILE` (YAML) maps the station profile to an assistant
instance and the instance to its upstream and key:

```yaml
profiles:
  personal: {instance: personal, on_gateway_down: forward}
  work: {instance: work, on_gateway_down: refuse}
instances:
  personal: {upstream: "http://agent-host-personal.agent-host-personal.svc.cluster.local:8642", key_file: /run/assistant-keys/personal}
  work: {upstream: "http://agent-host-work.agent-host-work.svc.cluster.local:8642", key_file: /run/assistant-keys/work}
```

A forwarded completion goes to the profile's instance; with `key_file` the
proxy replaces `Authorization` with that key, without it the caller's header
passes through. The personal route is also the default target: `GET`
passthrough (Home Assistant reads `/v1/models`), turns without a routed
profile and `-healthcheck` use its upstream and key. `on_gateway_down`
replaces the hard-coded work/personal fallback. Without the file one
`default` instance on `VOICE_UPSTREAM` serves both profiles. Both profiles
must point to a listed instance.

## Late answers

A routed `agent` turn is polled in the background for up to
`VOICE_RESULT_TIMEOUT` (900 s), with a `VOICE_RESULT_WAIT`
(25 s) long-poll and a `VOICE_RESULT_RETRY` (2 s) pause after a gateway
error, which includes a reply that does not match the contract. A timeout, a
gateway error or a still-running turn speaks nothing.

With the durable queue on, a waiting answer survives a restart. Next to the poll
the proxy stores a `voice.result` task in queue `voice-results`, due in 60 s, with
the thread, sequence, profile and deadline. When the task comes due, a process
that still polls stores the next one; a process that does not know the turn takes
over the poll; after the answer the task is just acked. An answer is resumed up
to `VOICE_ANNOUNCE_TTL` after its deadline.

An empty successful answer becomes «Готово.» (done); an explicitly `failed`
turn becomes «Агент завершил работу с ошибкой.» (the agent failed). The text is sanitised and shortened
(`VOICE_ANNOUNCE_MAX_CHARS`, 200 runes). A question keeps its trailing
`?` and prefers the last question sentence when the answer is too long.

Announcement channel:

* a statement runs `VOICE_ANNOUNCE_SCRIPT` with
  `{message, chime:false}`;
* a question calls
  `assist_satellite.start_conversation` on `VOICE_SATELLITE` with
  `{start_message, preannounce:false}`, which speaks and then keeps listening.
  HA answers only when the speech has ended, so this call has its own timeout of
  60 s instead of `VOICE_HA_TIMEOUT`;
* if HA refuses that call or cannot be reached, the script is tried. A timeout or
  a dropped connection after the request was sent is an unknown outcome and
  counts as spoken: a repeat would talk over the first playback.

## Durable announcement queue

The queue needs `VOICE_SCHEDULER_URL`+token and `VOICE_QUEUE` ≠ 0; the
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
back to the consumer. A failed enqueue is repeated up to three times with the same
key and payload, and `ALREADY_EXISTS` counts as stored. The answer is announced
directly only when the scheduler refused the task or stayed unavailable. After a
timeout the task may be stored, so nothing is spoken directly and the
`voice.result` task tries again.

**Consumer** (`voice-proxy-home`, lease 120 s, one event at a time):

* one worker asks every 3 s; it reads the satellite first and the media player and
  profile only while the satellite is idle;
* leases only the current profile's queue and only when the satellite is
  `idle` and the media player is not `announcing` (unknown/unavailable is
  busy; music `playing` is fine);
* an empty `text` is acked `ACK_OUTCOME_SKIPPED/empty_text`;
* an event older than the TTL (3 h) is acked `ACK_OUTCOME_SKIPPED/stale`
  without speaking;
* an answer that waited more than 2 minutes is prefixed
  «Пока вас не было: » (while you were away);
* a successful announcement is acked `ACK_OUTCOME_DELIVERED` at once, so the lease
  only has to cover the announcement call. The next lease waits: up to 10 s for
  the station to report busy, then until it is idle again;
* a failed announcement is **not** acked: the lease expires back to `PENDING`.

## Configuration

All values come from the environment. A default applies only when the variable
is **unset**, not when it is set to an empty string.

| Variable | Default | Meaning |
|---|---|---|
| `VOICE_UPSTREAM` | `http://127.0.0.1:8642` | Upstream when `ASSISTANT_ROUTES_FILE` is not set |
| `VOICE_PROXY_BIND` | `127.0.0.1` | Listen address |
| `ASSISTANT_ROUTES_FILE` | — | Profile → instance → upstream and key table |
| `VOICE_PROXY_PORT` | `8643` | Listen port |
| `VOICE_REASONING_EFFORT` | `low` | Injected as `model_options.reasoning_effort` |
| `VOICE_HA_URL` | — | Home Assistant base URL (routing) |
| `VOICE_HA_TOKEN_FILE` | — | HA token file; wins over the inline value |
| `VOICE_HA_TOKEN` | — | HA token, inline fallback |
| `VOICE_GATEWAY_URL` | — | mcp-gateway voice base URL (routing) |
| `VOICE_GATEWAY_TOKEN_FILE` | — | Gateway token file |
| `VOICE_GATEWAY_TOKEN` | — | Gateway token, inline fallback |
| `VOICE_PROFILE_ENTITY` | — | Profile `input_select`, required for routing |
| `VOICE_PROFILE_CACHE_MS` | `2000` | Successful-read cache TTL |
| `VOICE_HA_TIMEOUT` | `3` | HA request timeout, seconds |
| `VOICE_GATEWAY_TIMEOUT` | `5` | Gateway request timeout, seconds |
| `VOICE_RESULT_TIMEOUT` | `900` | Result long-poll budget, seconds |
| `VOICE_RESULT_RETRY` | `2` | Result retry pause, seconds |
| `VOICE_RESULT_WAIT` | `25` | Result long-poll wait, seconds |
| `VOICE_ANNOUNCE_MAX_CHARS` | `200` | Announcement truncation limit |
| `VOICE_ANNOUNCE_SCRIPT` | — | Statement announcement script, required for routing |
| `VOICE_SATELLITE` | — | Satellite entity, required for routing |
| `VOICE_MEDIA_PLAYER` | — | Media player idle gate, required for routing |
| `VOICE_SCHEDULER_URL` | — | Scheduler base URL (durable queue) |
| `VOICE_SCHEDULER_TOKEN_FILE` | — | Scheduler token file |
| `VOICE_SCHEDULER_TOKEN` | — | Scheduler token, inline fallback |
| `VOICE_QUEUE` | `1` | Durable announcement queue; `0/false/no/off` disables |
| `VOICE_CONSUMER` | `voice-proxy-home` | Scheduler consumer id |
| `VOICE_ANNOUNCE_TTL` | `10800` | Announcement TTL, seconds |
| `VOICE_REPAIR_FILE` | — | Command repair table (YAML); without it or without HA the repair is off |
| `VOICE_RECOGNIZE_TIMEOUT` | `1` | Limit for asking HA which intent matches, seconds |
| `VOICE_COMMAND_TIMEOUT` | `30` | Limit for running a repaired command, seconds |

A `*_FILE` variable wins over its inline counterpart and is **re-read on every
use**, so a rotated mounted secret needs no restart. A configured but unreadable
file yields an **empty** secret and does not fall back. Routing is enabled only when
`VOICE_HA_URL`+token **and** `VOICE_GATEWAY_URL`+token are present, so
a partially configured deployment keeps the plain sanitiser behaviour. The
queue additionally needs `VOICE_SCHEDULER_URL`+token.

## Diagnostics

The container has no shell, so checks are subcommands:

```text
voice-proxy -healthcheck   # load config, then GET <personal upstream>/v1/models (any status below 500 = up; 401 without the key is fine)
voice-proxy -status        # redacted JSON summary; never a token value
```

`-status` reports `routing_enabled`, `queue_enabled`,
`queue_consumer_enabled`, `command_repair_enabled`, the profile/announce entity ids, the TTL
settings, the result budget and whether each token is configured. It never
prints a token value.

Logs go to stderr as `voice-proxy: <message>`, with an uppercase `ERROR` level
for real failures so the rollout log scan keeps working. They carry outcome,
profile, counts and timings only — never recognised speech.

## Architecture

`crates/voice-proxy/src`: `domain/` is pure logic without I/O (sanitize,
cancel, profile, routing table, announce shaping, queue payload, clock);
`services/` holds HA, gateway, router, late answers and the
durable queue; `api` is the axum surface; `config` the env contract. Clock and
token sources are injected, so the domain is deterministic in tests.
`home-worker` owns the lease → handle → ack loop; the consumer supplies a
`Queue` (idle station + profile) and a `Handler` (stale/empty/announce).

The cancel phrases are the exact ones registered by the HA custom_sentences
`StationCancel` intent; `test_voice_routing_contract.py` in
`projects/home-assistant/deploy` compares the two lists. The guard must never become fuzzy matching;
command repair passes its candidates to the same exact check.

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
(Home Assistant, assistant upstream, gateway and scheduler); the golden HTTP
fixtures in `testdata/contract/` are replayed by `home-contracttest`.

`testdata/repair/cases.yaml` lists heard texts, the candidates and the expected
intent. The Rust tests check the candidates; `test_voice_routing_contract.py`
checks the intents with `hassil` on the deployed sentences, and that
`testdata/repair/table.yaml` equals the deployed table.
