# Contract fixtures (frozen)

HTTP golden fixtures replayed against the gateway by
`crates/mcp-gateway/tests/contract.rs` and `tests/voice.rs` through
[`packages/rust/home-contracttest`](../../../../packages/rust/home-contracttest/README.md).

| Directory | Contents | Runner |
|---|---|---|
| `server/` | MCP transport and bearer auth (`/mcp`, `/healthz`, `/readyz`, `/metrics`) | `server_contract_fixtures` |
| `tools/` | every MCP tool group and the `infra://catalog` resource | `tool_contract_fixtures` |
| `voice/` | `/v1/voice/*` routes behind the separate voice token | `voice_contract_fixtures` |

These files are data, not tests: there is no generator. A behaviour change is a
deliberate fixture edit with the reason recorded in the PR. The byte-level
reference snapshot of `tools/list` is `../reference/mcp_tools_list_go_snapshot.json`.

MCP frames are compared semantically (`compare: semantic`): `ttlMs`,
`cacheScope`, `structuredContent` and `idempotentHint:false` are optional.
Auth (`auth_rejection`), `/healthz`, `/readyz`, `/metrics` and SSE framing
stay byte-exact; `format: sse` keeps `event: message\ndata: …\n\n` framing
byte-exact while the JSON payload uses `compare`.

In `tools/` one file is one live scenario: steps share an MCP session and the
test's `with_before_step` hook mutates the fake world between calls (alerts,
signals, errors, agent mode, clock).

`voice/` runs with a fake bb dispatcher and a deterministic clock. Bodies are
compared structurally (`exact`): the voice API is the project's own JSON, not
MCP SDK frames. `speech` texts and `completedSeq` are part of the contract;
`completedSeq` is the voice-proxy reply queue idempotency key.
