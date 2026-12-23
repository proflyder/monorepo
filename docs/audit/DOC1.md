# DOC1. Documentation and shared packages

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

## DOC1-03. `home-config` prefers the direct variable, while its documentation promises that the file wins

- P2, bug, size S
- Where: `solutions/scheduler/crates/scheduler/src/config.rs:260`, `solutions/intercom/crates/intercom/src/config.rs:280`, `solutions/ha-bridge/crates/ha-bridge/src/config.rs:243`, `solutions/wakegrant/README.md:62`
- Problem: `secret_from_env` now reads `NAME_FILE` first, so the crate and its README agree. Scheduler and intercom still have their own loaders that take the env value first, ha-bridge has its own file-first copy, and the wakegrant README still says that the direct value wins.
- Fix: Move the three loaders to `secret_from_env` and correct the wakegrant README. S.

## DOC1-04. The wake word guide builds Pulsar with the version `v0.6`, which the updater treats as unknown

- P2, docs, size S
- Where: `docs/WAKE-WORD.md:212`, `projects/station/pulsar/installer/src/deploy.rs:104`
- Problem: Since decision 60 `VERSION` holds only `major.minor`, but the guide passes that file as `pulsar_version`. The binary reports `v0.6`, `station-updater` cannot parse it and decides `install`, so a hand-installed test build is replaced by the latest release. The local build path of `pulsar-install` reads the same file and has the same result.
- Fix: Use `version.mjs` in the guide (or link to `RICARDO.md`) and in the installer build. S.
- Also reported as: STA3-07

## DOC1-05. `home-deploy` has its own Go duration parser that accepts negative values and panics on large ones

- P3, bug, size S
- Where: `platform/deploy-rs/src/cli.rs:305`, `packages/rust/home-config/src/lib.rs:101`
- Problem: `parse_go_duration` exists twice. The copy in `home-deploy` drops a leading minus (`-5m` becomes 5 minutes) and panics on an overflow instead of returning an error. The shared version rejects both.
- Fix: Delete the copy and call `home_config::parse_go_duration`. S.

## DOC1-06. The container healthcheck is copied across the services

- P3, design, size M
- Where: `solutions/scheduler/crates/scheduler/src/config.rs:243`, `solutions/intercom/crates/intercom/src/config.rs:217`, `solutions/currency-bot/crates/currency-bot/src/config.rs:180`, `solutions/ha-bridge/crates/ha-bridge/src/control_health.rs:33`, `solutions/phone-push/crates/phone-push/src/config.rs:90`, `solutions/secrets-gateway/crates/secrets-gateway/src/config.rs:135`, `solutions/mcp-gateway/crates/mcp-gateway/src/config.rs:254`, `solutions/wakegrant/crates/wakegrant/src/config.rs:109`
- Problem: Eight places turn a listen address into a loopback URL. Three of them (scheduler, intercom, currency-bot) are identical line by line. Next to them, phone-push, intercom, currency-bot, secrets-gateway and mcp-gateway repeat the same "GET, 4 s timeout, expect 200" client and the same error-to-exit-code wrapper.
- Fix: Add `loopback_url(listen)` and `probe(url, timeout)` to a shared crate and delete the copies. Keep the scheduler and ha-control checks that need a token as thin callers. M.

## DOC1-07. Bearer comparison is written by hand in mcp-gateway and twice in agent-host

- P3, design, size S
- Where: `solutions/mcp-gateway/crates/mcp-gateway/src/server.rs:301`, `solutions/agent-host/crates/agent-host/src/api/mod.rs:136`, `solutions/agent-host/crates/agent-host/src/bb_tools.rs:707`
- Problem: Three hand-written constant-time comparisons duplicate `home_secret::Token::ct_eq`, which uses `subtle`. These services keep the expected token as a plain string or bytes at that point, so they also lose the redacted `Debug` and the zeroing on drop. A change to token checks has to be made in four places.
- Fix: Store the tokens as `home_secret::Token` and compare with `ct_eq`. Keep each service's own 401 body. S.

## DOC1-13. The wake word guide refers to a section that does not exist

- P3, docs, size S
- Where: `docs/WAKE-WORD.md:12`
- Problem: "One model instead of the ensemble" is not a section of the guide. The other facts of this finding are corrected.
- Fix: Point to "What works and why", or add the section. S.

## DOC1-14. `home-clients` is in the shared packages with one consumer

- P3, design, size M
- Where: `packages/rust/home-clients/Cargo.toml`, `packages/rust/README.md:3`, `packages/README.md:13`
- Problem: The rule says a shared crate needs a real second consumer. Only mcp-gateway uses `home-clients`, so its private Prometheus, Alertmanager and Loki clients are treated as a shared contract.
- Fix: Move `home-clients` into the mcp-gateway workspace directory, or record the exception in the README. M.

## DOC1-15. `home-telemetry` declares a test dependency it does not use

- P3, dead-code, size S
- Where: `packages/rust/home-telemetry/Cargo.toml`, `packages/rust/home-telemetry/BUILD.bazel`
- Problem: Both files give the unit tests `tokio`, but no test uses it. It adds a needless build edge and a place to update.
- Fix: Remove the dependency from both files. S.
