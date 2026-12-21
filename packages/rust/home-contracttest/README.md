# home-contracttest

Shared golden fixture runner for external HTTP contracts. The format below is
normative; the only implementation is this crate, so the format and the crate
change together.

Fixtures pin wire behaviour (methods, paths, statuses, significant headers,
bodies), not internals, so they survive a service rewrite.

## Files

`<package>/testdata/contract/<scenario>.json` next to the package under test,
one file per scenario:

```json
{
  "name": "create_schedule_idempotency",
  "description": "why the scenario matters and which placeholders it uses",
  "steps": [
    {
      "request": {
        "method": "POST",
        "path": "/home.v1.SchedulerService/CreateSchedule",
        "headers": {"Authorization": "Bearer fake-token", "Content-Type": "application/json"},
        "body": {"label": "wake", "idempotencyKey": "k1"}
      },
      "capture": {"scheduleId": "schedule.id"},
      "captureHeaders": {"session": "Mcp-Session-Id"},
      "response": {
        "status": 200,
        "headers": {"Content-Type": "application/json"},
        "body": {"schedule": {"id": "{{scheduleId}}", "revision": "1"}}
      }
    }
  ]
}
```

Step fields:

| Field | Required | Meaning |
|---|---|---|
| `request.method` | yes | HTTP method |
| `request.path` | yes | path; `{{name}}` is substituted |
| `request.headers` | no | request headers verbatim (after substitution) |
| `request.body` | no | JSON value or string |
| `response.status` | yes | expected HTTP status |
| `response.format` | no | `sse`: the body is an SSE frame `event: message\ndata: <json>\n\n`; framing is checked byte for byte, `body` is compared with the JSON payload |
| `response.headers` | no | significant headers only; others are ignored |
| `response.body` | no | JSON value (structural compare) or string (byte compare) |
| `compare` | no | body compare mode: `exact` (default) or `semantic`; set per file, override per step |
| `capture` | no | name to JSON path in the response (`schedule.id`, `events[0].id`) |
| `captureHeaders` | no | name to response header name |

## Comparison

- A JSON object, array or number in `response.body` is compared structurally:
  key order does not matter, extra and missing keys fail.
- A string in `response.body` is compared byte for byte (SSE, `ok\n`, text).
- Numbers compare by decimal representation: both sides decode into
  `serde_json::Number`, so `1`, `1.0` and `1e0` differ as they do in the source
  JSON.

### Semantic mode (`compare: semantic`)

For frames produced by the MCP SDK: another SDK or protocol version may add
optional fields without changing the contract's meaning. In semantic mode:

- objects compare as subsets: every expected key must be present and match,
  extra actual keys are allowed;
- arrays stay exact (length and order matter): the list of tools, alerts or
  services is part of the contract;
- scalars, numbers and placeholders compare as in `exact`.

This pins tool names, descriptions, `inputSchema` properties, the
`readOnlyHint`/`destructiveHint` annotations and `speech`/`details`, while
SDK-specific `ttlMs`, `cacheScope` or `idempotentHint: false` can be omitted.

### SSE (`response.format: "sse"`)

Framing is checked byte for byte: the body must start with exactly
`event: message\ndata: ` and end with `\n\n`. The payload between them is
decoded as JSON and compared under `compare`. The fixture does not store the
framing; it is normative and the runner checks it.

## Substitution and placeholders

- `{{name}}` in the request `path`, `headers`, `body` and in the expected `body`
  is replaced with a value from `capture`/`captureHeaders`. A missing name fails
  the test.
- `<uuid>` in the expected body matches any canonical UUID.
- `<base64-32>` matches base64 of any 32 bytes (a nonce).
- `<any>` matches any non-empty value, numbers included.

## Nondeterminism

The service removes nondeterminism by injection (fake clock, fixed keys).
Without a seam the service passes a normaliser: it receives the body with
`{{name}}` already substituted and replaces its random values with
`<uuid>`/`<base64-32>`/`<any>`; the reason and placeholder go in `description`.
A before-step hook receives the scenario name and step number, so it can move
the fake clock or run an engine tick between steps of a given scenario.

## Running

The runner finds the directory both from the package directory (`cargo test`)
and from the runfiles root (Bazel). `dir` is a repository-relative path; a
suffix from `testdata/` is tried as well.

The server factory runs once per scenario and returns an `axum::Router` with
fake dependencies. It can seed state there (for example a nonce and grant test
vector) because the scenario name is available.

The runner only checks committed fixtures; there is no update mode. Recording a
new response is a manual edit of the fixture's `response` half; requests and
descriptions stay as they are.
