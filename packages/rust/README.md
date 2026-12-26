# packages/rust

Shared core of first-party Rust: crates with two or more consumers (decisions
40, 41).

- A package never imports `projects/**` and has no project endpoints, DB paths
  or deployment specifics.
- Crates are members of the root Cargo workspace; dependencies go through
  `[workspace.dependencies]`, lints through `[lints] workspace = true`.
- A new crate needs a real second consumer.

| Crate | Purpose |
|---|---|
| `android-attestation` | Android key attestation chain against the pinned Google roots, with a choice of required user authentication; application identity and the revocation list of Google, which the caller fetches |
| `bb-targets` | spoken bb project, agent and effort names resolved against the alias file; worker rules added to a prompt |
| `home-telemetry` | `tracing` bootstrap: level, stderr/file, text or JSON, custom `Layer`s |
| `home-runtime` | `shutdown_signal()` and `Supervisor` (`spawn` for `Send`, `spawn_local` for `!Send`; `shutdown(timeout)` returns the tasks that did not finish) |
| `home-actor` | `Handle<C>` and `channel()`, an actor command channel |
| `home-linux` | errno text without `(os error N)`, sysfs, the station kernel ABI (fb, i2c, evdev, tty) over `rustix` |
| `home-secret` | `Secret`/`Token` (zeroize, no value in `Debug`, constant-time compare); file tokens are unix only |
| `home-app-auth` | app module catalogue, sha256 token snapshot ([README](home-app-auth/README.md)) |
| `home-http` | axum bearer auth, `healthz`, limits, graceful `serve` |
| `home-probe` | container healthcheck: loopback URL of a listen address, `GET` with a timeout that accepts only 200, exit code |
| `home-config` | `clap` + env: secret from `NAME_FILE`/`NAME`, value bounds |
| `home-sqlite` | `rusqlite` behind a single-writer thread, WAL, migrations via `schema_meta` |
| `home-contracttest` | golden fixture runner for HTTP contracts ([README](home-contracttest/README.md)) |
| `home-proto` | committed Rust code for `home.v1` (`connectrpc` + `buffa`) and scheduler/scenario clients |
| `home-worker` | lease, handle, ack loop with backoff over `home-proto` |
| `home-ha` | Home Assistant REST and WebSocket client, `Transient`/`Permanent` errors |
| `home-chat` | app chat as a library ([README](home-chat/README.md)) |
| `home-telegram` | Telegram `sendMessage` with escaping and 4096-char splitting |
| `home-tls` | system CA bundle for `reqwest` (decision 45) |
| `release-provenance` | offline check of a GitHub build attestation against a repository, reference and workflows given by the caller |
| `forced-ssh` | one-exec SSH client for a forced command with pinned `known_hosts` |
| `voice-contract` | serde types of the mcp-gateway voice API `/v1/voice/*` |
| `wakegrant-protocol` | portable wakegrant wire layer, no I/O, builds for Windows ([PROTOCOL](../contracts/wakegrant/PROTOCOL.md)) |
| `windows-owner` | Windows jobs, consoles, pipes and sockets checked against the user who runs the program ([README](windows-owner/README.md)) |

## Code notes

- `bb-targets`: three passes, exact, same sound, close; the first pass with a
  hit decides, and two different targets in it are ambiguous. "Same sound"
  strips Russian case endings and folds both alphabets to one key. "Close"
  allows one error from 5 letters of the key and two from 10, so short words
  match only by sound. An alias of a configured but absent project still takes
  part, so its name never falls through to a neighbour.
- `home-config`: when `NAME_FILE` is set its content is authoritative. A read
  error or an empty file does not fall back to `NAME`, so a broken Secret is
  never replaced by a stale env value.
- `home-ha`: the authenticated client does not follow redirects (the bearer
  never goes to another host; 3xx is an error) and does not read the body of a
  failed response. `recognize` names the matching intents and runs nothing;
  `converse` runs the command, so a timeout or 5xx there is an unknown outcome.
  It panics with "No provider set" when no crypto provider is
  installed; use `home-tls`.
- `home-tls`: an explicit `SSL_CERT_FILE` is never replaced by the default; a
  typo in a deploy must be an error.
- `home-worker`: an unknown wire value of action is not treated as FIRE; the
  handler decides. The loop never returns an error; queue failures retry with
  backoff and are logged once per change of state.
- `home-worker`: a `Retry` and the unhandled rest of a batch are released, not
  left to the lease. `Handler::concurrent` runs an event beside the loop (long
  scenario runs); the rest is sequential. `Heartbeat` is a file the loop touches,
  so a probe can tell a dead worker from an unreachable queue.
- `home-runtime`: servers spawn one task per connection, so finished handles
  do not accumulate.
- `release-provenance`: the caller names repository, reference, signer and
  release workflows; an empty or partial identity is an error, not a wider
  match. The crypto provider is a `ring` adapter instead of aws-lc, so zig
  cross-builds need no C dependencies. It refuses prehashed signatures; DSSE,
  Rekor and the X.509 chain sign raw data. The Sigstore root is embedded, so a
  key rotation there means updating `sigstore-verify`.
- `forced-ssh`: stderr is discarded; errors carry no keys, command name or
  payload; SSH certificates are not accepted.
- `voice-contract`: an unknown `Route` is kept as `Route::Unknown` and the
  proxy must not forward it.
- `wakegrant-protocol`: server responses are parsed leniently (a new field must
  not lock the machine; the MAC decides). A MAC with another purpose is
  rejected.
