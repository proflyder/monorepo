# home-deploy

The `home-deploy` deploy CLI (Rust). `platform/deploy/resolve.sh`, the image and
the in-cluster Jobs all use `//platform/deploy-rs:home-deploy`. Subcommands —
[`platform/deploy/README.md`](../deploy/README.md).

## Assist smoke

`home-deploy assist-smoke` is the client of the post-upgrade smoke Job of the
`runtime` release: one HA `/api/conversation/process` turn to
`conversation.assistant` (`--agent`), retried within `--retry-window`. It prints
one JSON line (`ok`, `speech` or the error) and exits non-zero on failure.
voice-proxy recognises the default `SMOKE_TEXT` and sends that turn to
agent-host as a probe, so it runs in a throwaway session and not in the
owner's speaker history; keep it equal to `SMOKE_PHRASE` in
`solutions/voice-proxy`.

## Frozen contract fixtures

`testdata/frozen/manifest.json` lists every case (argv, exit code,
stdout/stderr, output files). The `parity` test runs the binary on each case in
a temporary copy and compares bytes, including OCI archives; fake
`kubectl`/`helm` record argv and payloads under the case's `trace/`, preflight
cases get a local HTTP server from `http.json`. There is no generator: a changed
expected file is a deliberate contract change and is reviewed like code. Some
emitters (`yaml.rs`, `gojson.rs`, `oci.rs`, single-dash
flags in `cli.rs`) exist only to keep these bytes stable.

## Checks

```bash
cargo fmt --all --check
cargo clippy -p home-deploy --all-targets -- -D warnings
cargo test -p home-deploy
bazel test //platform/deploy-rs/...   # unit_tests, clippy, rustfmt, parity
```

## Заметки к коду

- `state record` is fail-closed: only a NotFound answer from the API server
  means the Deployment does not exist.
