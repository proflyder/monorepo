# solutions

Horizontal reusable solutions. Each one is a standalone component with its own
API or binary and **no tie to a specific project, database or instance**.

| Solution | Language | Purpose |
|---|---|---|
| `scheduler/` | Rust (`crates/scheduler`) | durable scheduler: alarms, reminders and timers as conveniences, SQLite outbox and queues, leases/ack, Connect unary + gRPC-Web over HTTP/1.1 (no gRPC/h2c) |
| `ha-bridge/` | Rust (`crates/ha-bridge`: `ha-bridge`, `ha-control`, `ha-scenario`) | executor adapter: leases `queue=home`, runs HA audio scripts, acks events; `ha-control` serves the Home catalog and queue `control`; `ha-scenario` runs queue `scenario` |
| `currency-bot/` | Rust | kurs.kz rates into SQLite, Telegram alerts (outbound only) and API |
| `mcp-gateway/` | Rust | MCP Streamable HTTP gateway: groups `infra.read`, `infra.fix`, `infra.report`, `agents.read`/`agents.act` and the voice route `/v1/voice/*`; service catalog from env |
| `voice-proxy/` | Rust | OpenAI-compatible proxy between HA and the LLM: routing by voice profile, cancel guard, answers shaped for Piper TTS, late announcement queue, chat relay |
| `wakegrant/` | Rust | one-time logon grants for a PC woken by HA (`packages/contracts/wakegrant`) |
| `intercom/` | Rust | WebRTC call signalling phone to speaker: endpoint registration, call state, SDP/ICE relay, `Watch` |
| `ha-config-sync/` | Rust | delivers Home Assistant YAML to the HAOS host, periodic sync and automatic rollback |
| `agent-host/` | Rust | assistant shell over an unmodified CLI agent: executors `cli-stream`, `cli-rpc`, `fake`, neutral instance config |
| `phone-push/` | Rust | phone delivery through FCM HTTP v1: find my phone and notifications |
| `secrets-gateway/` | Rust | owner-only secrets API over OpenBao KV v2: catalog, metadata, reveal/update/rollback/soft delete, device-key step-up and audit pushes |
| `agent-hub/` | Rust, Kotlin (`kotlin/`) | remote access to programs on own machines: blind relay, guard with time-limited grants, connector; contracts and interfaces so far |
| `code-index/` | Rust (`crates/code-index`, `crates/code-index-core`) | command-line code search over registered git projects: project registry, one index per working copy, freshness by fingerprints, BM25; published to GHCR, installed per user with `install.sh` |
| `heartbeat/` | JS | Cloudflare Worker: external dead man's switch for the Alertmanager `Watchdog` |
| `bb-home-dispatcher/` | TS | bb plugin: deterministic executor of voice commands from `mcp-gateway` |
| `bb-profiles/` | TS | bb plugin: isolated profiles (logins, configs, providers, machines) |
| `bulb/` | Rust (C ABI at the root), Kotlin (`android/`), JS (`web/`) | Bulb music visualisation: PCM analysis, motion scene, shaders, Android library with JNI from source, browser player, Windows host |
| `windows-logon-provider/` | Rust (`windows-bindgen`/`windows-core`, Bazel + zig) | Windows Credential Provider: a logon tile only with a `wakegrant` grant; config comes at install; published to GHCR as an OCI artifact |

## Rules

- A solution knows nothing about `projects/home`.
- One `scheduler` binary runs in different projects with different
  SQLite files, ports, tokens and timezones.
- Alarm, reminder and timer are conveniences over durable scheduling and
  queues, not separate schedulers.
- Generic `EnqueueTask` is a real one-shot queue; `SCHEDULE_KIND_TASK` schedules
  feed the same queue on a recurrence. Event-trigger rules are future work.
- An executor leases only its own queues: HA bridge `home`, `ha-control`
  `control`, `ha-scenario` `scenario`, voice-proxy
  `voice-work`/`voice-personal`, generic workers `tasks`.
- Shared contracts live in `packages/proto`, shared code in `packages/rust`.
- Secrets, endpoints and DB paths come from the project's env or config.
- `solutions/` never imports `projects/` and holds no project-specific
  compose or env.
- MCP is not deployed per project; new tool groups go into the one
  `mcp-gateway`.

The project describes concrete instances, endpoints, DB paths and secrets
(`projects/home/kubernetes/`, `projects/home/proxmox/`). Never run two
executors on the same live schedules.
