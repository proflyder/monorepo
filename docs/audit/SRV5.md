# SRV5. Secrets, access, Windows logon, push

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Path prefixes used below: `SG` = `solutions/secrets-gateway/crates/secrets-gateway/src`, `WG` = `solutions/wakegrant/crates/wakegrant/src`, `PP` = `solutions/phone-push/crates/phone-push/src`, `LP` = `solutions/windows-logon-provider`.

## SRV5-01. Eight abandoned step-up challenges block reveal, update, rollback and delete until the pod restarts

- P1, bug, size S
- Where: `SG/stepup.rs:184`, `SG/stepup.rs:190`, `SG/stepup.rs:342`, `projects/mobile/android/features/secrets/impl/src/main/kotlin/dev/proflyder/home/feature/secrets/presentation/SecretPathViewModel.kt:277`
- Problem: `issue` prunes expired `consumed` nonces but never expired `entries`; an entry leaves only when it is used. The app requests a challenge before it shows the biometric prompt, so every cancelled prompt leaves one behind. After 8 for one token (64 in total) every new challenge gets 429 with `retryAfter: 60`, and waiting does not help.
- Fix: S. Add `challenges.entries.retain(|_, item| item.expires_at > now)` before the count and keep the test.

## SRV5-02. A timeout or disconnect after the OpenBao write loses the audit line and the push

- P2, bug, size M
- Where: `SG/app.rs:75`, `SG/api/secret.rs:140-147`, `SG/api/secret.rs:194-199`, `SG/api/secret.rs:247-250`, `SG/device.rs:156`, `SG/api/guard.rs:28`, `packages/rust/home-http/src/lib.rs:29`
- Problem: the handler runs under a `TimeoutLayer` and is dropped on timeout or client disconnect. One mutation makes several OpenBao calls with a 10 s limit each, while the request limit is 15 s. If the drop lands after OpenBao accepted the change but before `scope.record`, the secret has changed with no audit line and no push, and the app sees an error. A revocation has the same gap: the marker is cleared before the event is recorded.
- Fix: M. Run "write, then record" in a spawned task that the handler awaits, so dropping the handler does not cancel it. Clear the revocation marker after recording.

## SRV5-03. An abandoned unlock long-poll can consume the grant meant for the current provider

- P2, bug, size M
- Where: `LP/crates/provider/src/worker.rs:381`, `WG/api.rs:134-172`, `WG/domain/waiter.rs:8`, `WG/domain/waiter.rs:54`
- Problem: when the provider stops (`UnAdvise` or a scenario change), the worker stops listening but its claim request stays open for up to 25 s. If a new provider instance starts a claim and an unlock grant is issued in that window, `broadcast` wakes both waiters and either may take the grant. If the old one wins, the grant is spent and the PC stays locked with no error. Old requests also hold the 2 waiter slots per machine, so another claim gets 429 and backs off from 5 s.
- Fix: M. Send a provider instance id with the claim and let a newer claim for the same machine and purpose replace the older waiter. This changes the contract in `packages/contracts/wakegrant/PROTOCOL.md`.

## SRV5-04. A new enrollment code disables the current phone at once, contrary to the README

- P3, bug, size S
- Where: `projects/home/kubernetes/secrets-gateway/device_enroll.py:65-81`, `projects/home/kubernetes/secrets-gateway/README.md:69`
- Problem: the README says the old key stops working "as soon as it succeeds". `plan()` removes the device key when the code is created, so if the code expires unused the owner has no enrolled phone. It also drops a pending revoke marker, so that push is never sent. `device_security_level` and `device_verified_boot`, written at `SG/device.rs:293-296`, are missing from `DEVICE_FIELDS` and survive a revoke.
- Fix: S. Keep the device fields and the marker when issuing a code (enrollment already overwrites the key), add the two missing fields, and update the test.

## SRV5-05. The "phone revoked" push waits for the next app request, not 30 seconds

- P3, docs, size S
- Where: `solutions/secrets-gateway/README.md:98`, `projects/home/kubernetes/secrets-gateway/README.md:78`, `SG/api/guard.rs:28`
- Problem: both READMEs say the service polls OpenBao at most every 30 s. `poll_revocation` has one caller, the request guard, so with no app traffic the push never arrives. Access itself stops at once.
- Fix: S. Add a background tick, or correct both READMEs.

## SRV5-06. The step-up state file protects nothing, and its test cannot fail

- P3, design, size S
- Where: `SG/stepup.rs:130-136`, `SG/stepup.rs:212`, `SG/stepup.rs:348`, `SG/stepup.rs:556`
- Problem: only `consumed` is saved; `entries` is `#[serde(skip)]`. After a restart every old challenge is unknown and rejected anyway, so the file and its PVC add no replay protection, yet a failed write blocks step-up. `a_consumed_challenge_survives_a_restart` would pass with persistence removed.
- Fix: S. Remove the file, `with_state`, the PVC and the test.

## SRV5-07. phone-push reports a registry outage as success and drops transient failures

- P3, bug, size M
- Where: `PP/api.rs:191-200`, `PP/api.rs:208-227`
- Problem: if the scheduler is unavailable, `deliver` returns 200 with zero devices, the same answer as "no phone registered". FCM 429, 5xx and 401 are not retried, so one transient error loses the notification. A token that FCM rejects as unregistered is counted in neither `sent` nor `failed`. Sends run one after another with a timeout of up to 10 s each, longer than the 5 s the secrets-gateway push client waits, and a disconnected caller cancels the remaining sends and the history rows.
- Fix: M. Return 502 when the registry fails, retry once on 401, 429 and 5xx, send concurrently in a spawned task, and report unregistered tokens.

## SRV5-08. install.ps1 accepts account names that the provider rejects

- P3, bug, size S
- Where: `LP/install.ps1:43-48`, `LP/crates/provider/src/config.rs:627-646`
- Problem: the installer checks only for an empty or too long name. The provider also rejects whitespace, `\` and `"` in both fields, and `@` in the user name. An account such as `Jane Doe` installs without an error, and then the provider stays off with only a log line.
- Fix: S. Apply the same rules in `install.ps1`, or allow spaces in the provider, since Windows account names may contain them.

## SRV5-09. apply-staged.ps1 leaves a mismatching DLL installed when there was no previous one

- P3, bug, size S
- Where: `LP/apply-staged.ps1:158`, `LP/apply-staged.ps1:169-171`
- Problem: if no DLL was installed and the copied file fails its hash check, the rollback moves an `.old` file that does not exist. That throws, and the bad DLL stays at the registered path.
- Fix: S. Delete the bad copy first, then restore `.old` only if it exists.

## SRV5-10. The documented retries of the staged update probably never run

- P3, bug, size S
- Where: `LP/install.ps1:98`, `LP/apply-staged.ps1:179`, `LP/README.md:218`
- Problem: the README promises up to 6 retries 10 minutes apart. The script reports failure with `exit 1`, and Task Scheduler's restart-on-failure is generally for a task that could not start or was aborted, not for a non-zero exit code. A registry outage at boot would then delay the update to the next boot.
- Evidence: plausible. Missing: a run on Windows with a forced failure.
- Fix: S. Retry inside the script, or repeat the trigger.

## SRV5-11. fetch.sh runs `mise install` while building an error message

- P3, bug, size S
- Where: `LP/fetch.sh:25`
- Problem: the message has backticks inside double quotes, so when `oras` is missing the shell runs `mise install` and puts its output into the message.
- Fix: S. Use single quotes.

## SRV5-12. A grant without ttlSeconds fails when the operator maximum is below 180

- P3, bug, size S
- Where: `WG/domain/grant.rs:20-32`, `solutions/wakegrant/README.md:40`
- Problem: the README says the default of 180 is capped by `WAKE_GRANT_MAX_TTL_SECONDS`. The code rejects it instead, so with a maximum of 60 a request without a TTL gets 400.
- Fix: S. Use `DEFAULT_TTL.min(max)` when the field is absent.

## SRV5-13. A lost CAS race returns the stale version as currentVersion

- P3, bug, size S
- Where: `SG/api/secret.rs:143`, `SG/api/secret.rs:185`
- Problem: when another writer commits between the metadata read and the write, the 409 body carries the version read earlier, which equals the `cas` the client just sent. A client that retries with `currentVersion` conflicts again.
- Fix: S. Read the metadata again before building the conflict reply.

## SRV5-14. load_or_create replaces a secret on any read error

- P3, bug, size S
- Where: `packages/rust/home-secret/src/lib.rs:108-120`, `packages/rust/home-secret/src/lib.rs:151`
- Problem: every read failure, not only "file not found", leads to a new secret written over the old one. The write truncates in place, so a power cut can leave an empty file, which the next start replaces as well. For the BLE gateway this would invalidate a paired credential.
- Evidence: plausible. The code path is confirmed; a read error followed by a successful write was not reproduced.
- Fix: S. Generate only on `NotFound`, return other errors, and write through a temporary file and rename.

## SRV5-15. Unused code in five modules

- P3, dead-code, size S
- Where: `SG/api/mod.rs:75`, `SG/audit.rs:58`, `SG/audit.rs:170-175`, `SG/device.rs:19`, `SG/device.rs:427`, `SG/deny.rs:56`, `SG/catalog.rs:57-71`, `WG/domain/grant.rs:17`, `packages/rust/wakegrant-protocol/src/request.rs:35`, `packages/rust/wakegrant-protocol/src/response.rs:79`, `packages/rust/forced-ssh/src/lib.rs:114`, `PP/api.rs:514`
- Problem: no production caller exists for `route_summary`, `Auditor::disabled`, `decode_base64`, `Deny::prefixes`, `Catalog::{get,len,is_empty}`, `TtlError::AboveOperatorMaximum`, `claim_request_json`, `verify_claim_response` and phone-push `summary`. `DEVICE_PATH` duplicates `DEFAULT_DEVICE_PATH`. Five `outcome_label` arms are unreachable because those values are passed as `detail`. In forced-ssh every caller passes `max_stderr_bytes: None`, and the collected stderr is dropped unread.
- Fix: S. Delete them with their tests. For forced-ssh, log a bounded stderr on failure or stop collecting it.

## SRV5-16. The health check client and the wakegrant Purpose type are duplicated

- P3, design, size M
- Where: `PP/health.rs:23`, `SG/health.rs:59`, `solutions/mcp-gateway/crates/mcp-gateway/src/health.rs:8`, `solutions/scheduler/crates/scheduler/src/health.rs:10`, `solutions/intercom/crates/intercom/src/health.rs:8`, `solutions/currency-bot/crates/currency-bot/src/health.rs:8`, `solutions/ha-bridge/crates/ha-bridge/src/health.rs:33`, `WG/domain/purpose.rs:4`, `packages/rust/wakegrant-protocol/src/purpose.rs:2`
- Problem: at least seven services define their own `run_healthcheck`, and four repeat the wildcard-to-loopback `healthcheck_url`. Decision 41 names the health check as shared core. wakegrant also defines its own `Purpose` and converts it to the identical protocol enum.
- Fix: M. Move the client and URL helper into a shared `packages/rust` crate and use the protocol `Purpose` in wakegrant.

## SRV5-17. The service READMEs disagree with the code in several places

- P3, docs, size S
- Where: `solutions/secrets-gateway/README.md:38`, `solutions/secrets-gateway/README.md:101-112`, `solutions/secrets-gateway/README.md:126`, `solutions/phone-push/README.md:39`, `solutions/phone-push/README.md:76`, `projects/home/kubernetes/phone-push/README.md:6`, `projects/home/kubernetes/phone-push/README.md:61`, `LP/README.md:255`, `projects/home/kubernetes/wakegrant/README.md:93`
- Problem: secrets-gateway: the denylist omits `k8s/agent-host-work` and `k8s/agent-host-personal`, the challenge body omits `valueHash` (required for update), and "every request logs" is false for device status and issued challenges. phone-push: `/v1/push/sync` is missing from the solution README, "every message" is high priority although sync is `normal`, the reserved key `module` and the entity `access` are not listed, and secrets-gateway is missing from the callers. The logon provider log example shows `status=success`; the code writes a hex status. The wakegrant tests do not use a stub `kubectl`; they only read manifests.
- Fix: S. Correct the lines.

## SRV5-18. A phone-push test depends on fixed sleeps

- P3, tests, size S
- Where: `PP/api.rs:562`, `PP/api.rs:567`
- Problem: `history_writes_do_not_block_the_caller` proves ordering with real sleeps of 1.2 s and 0.5 s. It adds that time to each run and can fail on a loaded CI runner.
- Evidence: plausible. The sleeps are confirmed; a failure was not observed.
- Fix: S. Hold the mock history response on a channel and assert that `remember_later` returns before it is released.
