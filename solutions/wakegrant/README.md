# wakegrant

One-time grants for a machine controlled by Home Assistant. The contract is
[`packages/contracts/wakegrant/PROTOCOL.md`](../../packages/contracts/wakegrant/PROTOCOL.md);
this directory implements both the v1 (no `purpose`) wire format and the
purpose-aware extension, and pins every test vector.

```text
HA switch.komp.turn_on
  → POST /v1/grants  {"purpose":"logon"}      grant in SQLite (PVC)
  → Wake-on-LAN
PC logon component
  → POST /v1/challenge                        single-use nonce, 60 s
  → POST /v1/claim (HMAC)                     one logon grant consumed

HA «разблокируй комп» (unlock komp)
  → POST /v1/grants  {"purpose":"unlock","ttlSeconds":60}
PC unlock component
  → POST /v1/claim {"purpose":"unlock","waitSeconds":20}   long-poll
```

Every error is fail-closed: no grant or a failed MAC means the normal
sign-in/lock screen. Both machine messages are authenticated with HMAC-SHA256
over a server nonce, so nothing secret travels over the LAN.

`logon` and `unlock` are separate: a grant is only ever consumed by a claim of
the same purpose, and a new grant replaces the previous one only within
`(machine, purpose)`.

## API

| method | path | auth | result |
|---|---|---|---|
| `POST` | `/v1/grants` | `Authorization: Bearer <issuer_token>` | `201 {"grantId","expiresAt"}` |
| `POST` | `/v1/challenge` | none | `200 {"nonce","expiresIn":60}` |
| `POST` | `/v1/claim` | HMAC in body | `200 {"granted","grantId?","mac"}` |
| `GET` | `/healthz` | none | `200 ok` |

`purpose` on `/v1/grants` is `logon` (default when omitted) or `unlock`.
`ttlSeconds` is 30..600 (default 180, capped by `WAKE_GRANT_MAX_TTL_SECONDS`).

On `/v1/claim`, omitting `purpose` keeps the v1 format byte for byte (logon).
An explicit `purpose` appends it as the last MAC line, and `waitSeconds`
(1..25) turns the claim into a long-poll for that purpose. The service holds one
wait per `(machine, purpose)`: a newer one replaces the older, which gets
`granted:false` at once.

Challenge and claim are each limited to 60/min per source IP. Claims also have
a budget of 60/min per machine, charged only after the MAC is verified. Over the
limit the answer is `429`; each long-poll claim counts once, so one wait per
~25 s fits easily.

The service is transport-agnostic: run it behind HTTPS or a private network
without protocol changes. It contains no project-specific endpoint or secret.

## Configuration

All values come from the environment; secrets are files only.

| variable | default | meaning |
|---|---|---|
| `WAKE_GRANT_LISTEN` | `127.0.0.1:8099` | HTTP listen address |
| `WAKE_GRANT_DB_PATH` | `wakegrant.db` | SQLite file (PVC in the home deployment) |
| `WAKE_GRANT_ISSUER_TOKEN_FILE` | — (required) | issuer bearer token |
| `WAKE_GRANT_ISSUER_TOKEN` | — | direct token value, used only when `_FILE` is not set |
| `WAKE_GRANT_MACHINES_FILE` | — (required) | machine → key map |
| `WAKE_GRANT_MAX_TTL_SECONDS` | `600` | operator cap inside 30..600 |
| `LOG_LEVEL` | `info` | `debug`, `info`, `warn`, `error` |

The machines file is a mounted Secret, either a JSON object
`{"komp":"<base64 32-byte key>"}` or `machine=base64key` lines. Every key must
decode to exactly 32 bytes; otherwise the process refuses to start.

## Behaviour notes

- The grant lives in SQLite (`WAL`, one connection) so a pod restart between
  Wake-on-LAN and the claim does not lose it. Nonces are in memory: a restart
  only forces the machine to request a fresh challenge.
- Schema version 2 adds `grants.purpose`; migration defaults every existing row
  to `logon`, which is exactly what a v1 grant meant.
- `claim` consumes the nonce **before** verifying the MAC, as the protocol
  orders it, so a forged request burns the nonce and replays always fail.
- Concurrent claims for the same `(machine, purpose)` race on a single
  `UPDATE ... RETURNING` statement; exactly one wins.
- Long-poll waiting is per `(machine, purpose)`. A provider that stops leaves its
  request open, so the newest wait is the only one that may take a grant. The
  waiter registers before it reads the store and a grant wakes it after the
  SQLite commit, so a grant created in between is not missed. Server shutdown or client disconnect ends
  the wait with no MAC (fail-closed).
- The request timeout is 40 s so the 25 s long-poll is never cut off.
- Structured JSON logs contain only `machine`, `outcome` and `grantId`. Nonces,
  MACs, tokens and keys are never logged.

## Implementation

Rust crate `crates/wakegrant`, a static `x86_64-unknown-linux-musl` binary on a
distroless static base. `-healthcheck` probes the loopback address for the
Deployment probe.

## Tests

```bash
bazel test //solutions/wakegrant/... //packages/rust/...
```

Covered: both PROTOCOL.md test vectors and the golden HTTP fixtures in
`testdata/contract/` (replayed by `home-contracttest`), the full issue →
challenge → claim flow, purpose isolation, nonce replay and expiry, rate
limiting, waiter replacement and machines-file parsing.

Deployment lives in
[`projects/home/kubernetes/wakegrant`](../../projects/home/kubernetes/wakegrant).
