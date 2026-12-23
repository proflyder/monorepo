# DOC1. Documentation and shared packages

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

## DOC1-01. The documented app rollback is undone by image automation within about 10 minutes

- P2, docs, size M
- Where: `docs/OPERATIONS.md:201`, `docs/KUBERNETES-OPERATIONS.md:97`, `docs/GIT.md:128`, `docs/STATE.md:103`, `docs/DECISIONS.md:59`, `docs/DECISIONS.md:241`, `platform/ci/units.mjs:211`, `platform/mise-tasks/lib/ops.mjs:356`
- Problem: These places tell the operator to revert the pins commit in `deploy/home-apps`, some with a suspend and resume of the app Kustomization. `ImageUpdateAutomation/home-app-pins` scans that branch every 10 minutes and writes the newest tag back, so the broken image returns (at once after `resume` if the scan already ran). `mise run rollback <unit>` prints the same incomplete plan during an incident.
- Fix: Make "revert commit in `develop`" the only normal rollback. Describe the emergency path once, in `flux/README.md`, with the automation suspended first; link to it from the docs and correct the text in `units.mjs` and `ops.mjs`. M.
- Also reported as: INF1-16

## DOC1-02. The emergency freeze commands do not exist: `kubectl suspend` and `kubectl resume`

- P2, docs, size S
- Where: `docs/KUBERNETES-OPERATIONS.md:44`, `docs/KUBERNETES-OPERATIONS.md:45`, `projects/home/kubernetes/flux/README.md:189`, `projects/home/kubernetes/flux/README.md:190`, `projects/home/kubernetes/mcp-gateway/README.md:104`
- Problem: kubectl has no `suspend` or `resume` command, so the documented freeze fails when it is needed. The alternative in the other docs, `flux suspend`, needs the `flux` CLI, which `mise.toml` does not install.
- Fix: Add the `flux` CLI to `mise.toml` with a task that uses the same kubeconfig and tunnel as `mise run kubectl`, or document `kubectl patch ... --type=merge -p '{"spec":{"suspend":true}}'`. S.
- Also reported as: INF1-17

## DOC1-03. `home-config` prefers the direct variable, while its documentation promises that the file wins

- P2, bug, size M
- Where: `packages/rust/home-config/src/lib.rs:21`, `packages/rust/README.md:44`, `solutions/scheduler/crates/scheduler/src/config.rs:260`, `solutions/intercom/crates/intercom/src/config.rs:280`, `solutions/ha-bridge/crates/ha-bridge/src/config.rs:243`
- Problem: The README says a set `NAME_FILE` is authoritative, so a stale env value never replaces a mounted Secret. `secret_from_env` does the opposite: with both `NAME` and `NAME_FILE` set it returns `NAME` and never reads the file. Precedence also differs between services: wakegrant, scheduler and intercom use the env value first, ha-bridge the file first.
- Fix: Make file-first the only behaviour of `secret_from_env`, delete `SecretPriority` and the two extra functions, and move the hand-written loaders of scheduler, intercom and ha-bridge to it. M.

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

## DOC1-08. The version manifest that STATE.md points to is partly unused and out of date

- P3, dead-code, size S
- Where: `projects/home/kubernetes/versions.sh:1`, `docs/STATE.md:42`, `docs/STATE.md:66`
- Problem: `versions.sh` says Music Assistant `2.10.8` and Matter `9.2.0`; STATE.md says `2.10.9` and `9.3.0`. Nothing reads `K3S_VERSION`, `HAOS_VERSION`, `PVE_VERSION`, `MATTER_ADDON_VERSION`, `MUSIC_ASSISTANT_ADDON_VERSION` or the `VOICE_PROXY_IMAGE` digest from this file, so no check notices the drift. A second `HAOS_VERSION` is in `projects/home/proxmox/versions.sh`.
- Fix: Delete the six variables from the Kubernetes file and keep these versions only in STATE.md. S.

## DOC1-09. The merge documentation still describes promotion of PR artifacts

- P3, docs, size S
- Where: `docs/GIT.md:65`, `docs/GIT.md:24`, `.claude/skills/merge/SKILL.md:3`
- Problem: GIT.md says `deploy-home` "fails closed" when the squash tree was never tested, and that `deploy-home` pins the digests. Decision 79 removed both: the workflow now rebuilds and publishes any merged tree, and Flux writes the pins. The real risk is the reverse of the text: an untested tree is released.
- Fix: Rewrite the reason as "an untested tree would be built and deployed", and correct the flow sentence and the skill description. S.

## DOC1-10. Two documents say the tunnel publishes only Nexus, but it also publishes the Flux Receiver

- P3, docs, size S
- Where: `docs/SECURITY.md:12`, `docs/ARCHITECTURE.md:15`, `docs/ARCHITECTURE.md:34`, `docs/ARCHITECTURE.md:229`
- Problem: SECURITY.md lists the public surface and ends with "nothing else"; ARCHITECTURE.md repeats it. The `/hook/<sha256>` route to the Flux Receiver is public too, so a security review based on these pages misses an entry point.
- Fix: Name both routes in SECURITY.md and link to the NETWORK.md list from ARCHITECTURE.md. S.

## DOC1-11. The intercom authentication description is from before app modules

- P3, docs, size S
- Where: `docs/GRPC.md:76`, `docs/SECRETS.md:93`
- Problem: GRPC.md says the phone uses one shared token, and SECRETS.md lists a phone bearer in `k8s/home-assistant/intercom`. The service has no phone token: it accepts any app token with the `intercom_call` module through the scheduler access snapshot. Someone who rotates the "phone bearer" by this table changes nothing.
- Fix: Correct both descriptions; the owner can then delete the unused field, if it exists, from OpenBao. S.

## DOC1-12. Decisions 22 and 23 describe a separate infrastructure bot that is not used

- P3, docs, size S
- Where: `docs/DECISIONS.md:83`, `docs/DECISIONS.md:86`, `docs/OPERATIONS.md:223`
- Problem: The decisions in force say reports and the dead-man switch use a separate bot. In the manifests mcp-gateway sends with the personal assistant's bot, and OPERATIONS.md requires all three senders to stay on one bot.
- Fix: Update both decisions to the one-bot design and its trade-off. S.

## DOC1-13. Smaller stale facts in the documents

- P3, docs, size S
- Where: `docs/STATE.md:25`, `docs/KUBERNETES-OPERATIONS.md:132`, `docs/WAKE-WORD.md:16`, `docs/SECURITY.md:93`, `docs/PENDING.md:86`, `artifacts/wakeword/ricardo-v1/README.md:4`, `solutions/README.md:10`, `projects/home/kubernetes/mcp-gateway/manifests/catalog.yaml:590`
- Problem: Each of these sends the reader to a wrong fact:
  - STATE.md gives VM 101 startup order 1; `set-startup-order.sh` sets 1 for HAOS and 2 for K3s.
  - "Rebuild and deploy services" in OPERATIONS.md and "One model instead of the ensemble" in WAKE-WORD.md are sections that do not exist.
  - "Recovery keys (5 of 3)" should be 3 of 5, as in REBUILD.md.
  - The `v0.5.1020` acceptance item offers `pulsar.prev` as its rollback, but the speaker has had later releases (`v0.6.71`), so `.prev` is no longer the build before that change.
  - The v1 model README says v28 is installed with 0.9/10; the active profile is v32 with 0.88/8.
  - solutions/README.md lists a Telegram webhook for currency-bot, which ignores webhook settings. The restart warning in the mcp-gateway catalogue says the same about `cloudflared`, so the owner is warned about the wrong service; the tunnel carries Nexus and the Flux hook.
- Fix: Correct each line. S.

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
