# intercom: phone to speaker call signalling

`home.v1.IntercomService` controls a WebRTC call. Media flows **directly**
between the phone and the speaker over UDP (DTLS/SRTP, Opus); this service
never relays or stores audio. It registers endpoints, keeps call state, relays
SDP/ICE and fans events out to `Watch` streams.

```
phone ──Connect/HTTP1.1──▶ intercom (K3s) ◀──Connect/HTTP1.1── station
   └────────────── WebRTC media: UDP, P2P ───────────────────┘
```

Decision and boundaries: `docs/DECISIONS.md` (48). Contract (RPCs and
`WatchEvent`): `packages/proto/home/v1/intercom.proto`. Transport:
`docs/GRPC.md`.

## Why `Watch` + `SendSignal`, not bidi

Android already speaks Connect over HTTP/1.1 (JSON). Connect **server
streaming** works over HTTP/1.1; **bidi** needs HTTP/2. So call events come
through one long-lived `Watch` server stream per endpoint, and outgoing SDP/ICE
goes through a plain unary `SendSignal`. Clients need neither h2 nor
WebSocket.

## Sequence

```mermaid
sequenceDiagram
    participant P as Phone
    participant S as intercom
    participant K as Station (pulsar-call)

    K->>S: Watch(station)  (always open)
    P->>S: Watch(phone)
    P->>S: StartCall(callee=station, key)
    S-->>K: CallEvent RINGING
    S-->>P: CallEvent RINGING
    K->>S: Answer(call)
    S-->>P: CallEvent CONNECTING
    S-->>K: CallEvent CONNECTING
    P->>S: SendSignal(sdp_offer)
    S-->>K: SdpEvent offer
    K->>S: SendSignal(sdp_answer)
    S-->>P: SdpEvent answer
    S-->>P: CallEvent ACTIVE
    S-->>K: CallEvent ACTIVE
    par trickle ICE
        P->>S: SendSignal(ice_candidate)
        S-->>K: IceCandidateEvent
        K->>S: SendSignal(ice_candidate)
        S-->>P: IceCandidateEvent
    end
    Note over P,K: WebRTC media: UDP P2P, DTLS/SRTP
    P->>S: Hangup
    S-->>K: CallEvent ENDED (HANGUP)
    S-->>P: CallEvent ENDED (HANGUP)
```

## States and timeouts

```
RINGING --Answer(callee)--> CONNECTING --offer+answer--> ACTIVE
   |                            |                          |
   +-- 30 s --------------------+-- 20 s ------------------+-- max call -->
                                  any live state --Hangup/loss--> ENDED
```

- One live call per endpoint; a second `StartCall` gets `FAILED_PRECONDITION
  (busy)`.
- `caller == callee` is `INVALID_ARGUMENT`; unknown callee `NOT_FOUND`;
  offline callee `UNAVAILABLE`.
- Only the callee answers; only the caller sends the offer, only the callee
  the answer.
- `Hangup` while `RINGING`: from the caller `CANCELED`, from the callee
  `DECLINED`; in `CONNECTING`/`ACTIVE` it is `HANGUP`.
- Any timeout ends the call as `ENDED/TIMEOUT`.
- Losing an endpoint's last `Watch` ends its live call as `UNREACHABLE`.
- An idle `Watch` gets an empty `WatchEvent` every 15 s; clients ignore it. It
  makes TCP notice a client that vanished without closing the connection, so
  the endpoint goes offline when the retransmissions give up (about 15 minutes
  with Linux defaults), not at the call limit.
- `ENDED` is kept 60 s (for `GetCall` or a late `Hangup`) and then dropped,
  releasing the idempotency key. A restart loses all state, on purpose: calls
  are ephemeral, so rollback is forward-only.
- `StartCall` is idempotent by key: the same callee returns the original call,
  a different one gets `ALREADY_EXISTS`.

## Auth

- Phone: `Authorization: Bearer <app_token>`, any valid app token with module
  `intercom_call` (shared AccessClient, refresh every 30 s, on demand for an
  unknown token at most once a second).
- Speaker: a separate `station_token` (device secret).
- The endpoint identity **comes from the token**; `id`/`kind` in requests are
  ignored, and `WatchRequest.endpoint_id` must equal the identity.
- A non-participant gets `PERMISSION_DENIED`.
- Tokens come from `*_TOKEN_FILE` (it wins) or `*_TOKEN` and never appear in logs or
  errors; SDP bodies are not logged (only direction and size).

## Configuration

Required: `INTERCOM_ACCESS_URL` (scheduler `/v1/access/snapshot`),
`INTERCOM_SERVICE_TOKEN_FILE` (for the snapshot), `INTERCOM_STATION_TOKEN` or
`_FILE`. Timeouts: `INTERCOM_RING_TIMEOUT_SECONDS` (30),
`INTERCOM_CONNECT_TIMEOUT_SECONDS` (20), `INTERCOM_MAX_CALL_SECONDS` (3600),
`INTERCOM_ENDED_RETENTION_SECONDS` (60). ICE: `INTERCOM_STUN_URLS`, and
`INTERCOM_TURN_URLS` + `INTERCOM_TURN_USERNAME` + `INTERCOM_TURN_CREDENTIAL`
together. Endpoint ids, names and capabilities have defaults (`phone`,
`station`, `audio`); the full list is in
`crates/intercom/src/config.rs`.

An empty ICE config means host candidates for LAN/VPN. Adding TURN later
changes neither the contract nor the clients.

## Health and metrics

- `GET /healthz` and `/readyz` return plain `200 ok`.
- `GET /metrics`: `intercom_calls_started_total`, `intercom_calls_ended_total`,
  `intercom_signals_total`, `intercom_watch_opens_total`,
  `intercom_active_calls`, `intercom_endpoints_online`.
- `intercom -healthcheck` hits loopback `/healthz` for the distroless image.
- `intercom -status` calls `GetStatus` with the station token: the status is
  global and intercom does not accept the service token.

## Tests

```bash
cargo test -p intercom
bazelisk test //solutions/intercom/...
```

The state machine tests cover ring, answer, active, hangup, both timeouts,
busy, hangup while ringing, caller == callee and idempotency. `Watch` tests
check that events reach both sides and SDP/ICE only the peer, and that losing
the last `Watch` ends the call. An integration test runs a real Connect
listener: unary and server streaming over HTTP/1.1, unauthorised request,
foreign `endpoint_id`, `GetIceConfig`.

Deployment: [`projects/home/kubernetes/intercom/README.md`](../../projects/home/kubernetes/intercom/README.md).
