# secrets-gateway

Owner-only server API for viewing and changing secrets from the app's
`home-app-auth` module `secrets`. It stores no values: OpenBao KV v2
(`secret/`) is the source of truth, reached with Kubernetes auth role
`secrets-gateway`, never an operator token. The phone holds an app token, and
`secrets` is an owner-only module, so only the owner gets answers.

```
app token ──▶ secrets-gateway ──Kubernetes auth──▶ OpenBao KV v2
                   │  list / meta / reveal / update / rollback / delete
                   │  device enroll / step-up challenge
                   ├──▶ scheduler  GET /v1/access/snapshot (service token)
                   ├──▶ phone-push POST /v1/push/notify  module=secrets
                   └──▶ structured audit log (no values)
```

## Contract

Bearer is an app token from the scheduler snapshot with module `secrets`.
Without the module: `403 {"error":"module_forbidden","module":"secrets"}`;
without a token: `401`. Paths are logical (no `secret/`): `k8s/test`,
`k8s/home-assistant/phone-push`. `secret/data/<path>`,
`secret/metadata/<path>` and `secret/<path>` are accepted too; `..`, empty
segments, non-ASCII and over-long paths are rejected.

| Method | Purpose |
|---|---|
| `GET /v1/secrets` | catalog: `manifests/catalog.json` (`purpose`/`consumer`) plus the live KV listing; core paths and device state hidden; has `truncated` |
| `GET /v1/secrets/meta/{path}` | metadata: versions and the key names of the current version, **no values** |
| `POST /v1/secrets/reveal/{path}` `{key,version}` | one key of one version; needs a step-up session |
| `POST /v1/secrets/update/{path}` `{key,value,cas}` | CAS write of one key into a new version (other keys kept); a soft-deleted current version gives `409 version_unavailable`; needs an operation signature |
| `POST /v1/secrets/rollback/{path}` `{version,cas}` | reads an old version and writes it as a new one (CAS); needs an operation signature |
| `DELETE /v1/secrets/{path}?cas=N&version=N` | soft delete of the latest version; `cas`/`version` must match the current one, metadata is reread first; needs an operation signature; **no destroy, metadata delete or undelete** |
| `GET /v1/device` | `{enrolled, deviceId, enrolledAt}` |
| `POST /v1/device/challenge` | one-time nonce for key attestation, 15 minutes |
| `POST /v1/device/enroll` `{code,publicKey,attestationChallenge,attestationChain}` | one-time enroll code plus a P-256 public key; the old key stops working |
| `POST /v1/step-up/challenge` `{action,path?,key?,version?,cas?,valueHash?}` | nonce bound to the token id, action, path/key/version and a 60 s expiry; `valueHash` (SHA-256 of the new value) is required for `update` |
| `POST /v1/step-up` `{challenge,signature}` | checks an `action=session` signature and opens a 5-minute session; `Cache-Control: no-store` |
| `GET /healthz`, `GET /readyz` | probes without a token; `readyz` checks snapshot freshness and OpenBao |

`cas` is the expected current version. A mismatch gives `409
{"error":"conflict","currentVersion":N}`, as does a `check-and-set` race inside
OpenBao. `key` is up to 128 ASCII chars, a value up to 32 KiB. Reveal answers
with `Cache-Control: no-store`; values never reach logs, audit pushes or error
texts. Request timeout 15 s, body limit 128 KiB; the live listing stops at 200
entries, 64 directories and 5 levels.

## Step-up with a phone-bound key

The app creates a non-exportable EC P-256 key in Android Keystore (StrongBox
when present) that needs authentication on every use (`timeout 0`,
`BIOMETRIC_STRONG | DEVICE_CREDENTIAL` on Android 11+), and signs server
challenges through `BiometricPrompt.CryptoObject`. The public key and device
id live in OpenBao `k8s/home-assistant/secrets-gateway-device`. Only a code
check hides that path from the HTTP API (reserved path): `deny.json` cannot
list it because `policy.hcl` is generated from the same file and the pod needs
access. ESO does not sync it.

- **Enroll**: `mise run admin:secrets-device-enroll` generates 16 bytes
  (base32, 26 chars), writes the SHA-256 hash and a 15-minute expiry to OpenBao
  and the code itself to a 0600 file (stdout prints the path). Single use,
  constant-time compare, backoff on errors; the nonce is spent only after the
  code checks out. `--revoke` deletes the key and the code.
- **Attestation**: the chain from `KeyStore.getCertificateChain` (leaf to
  root, 2 to 8 certificates, base64url or standard base64, padded or not) must
  end at the Google Hardware Attestation roots pinned in code (RSA and ECDSA).
  Pinning is by the DER of the top certificate or by its signature with a
  pinned root's key; validity is not checked on the anchor but is on the leaf
  and intermediates. `attestationChallenge` must equal the issued nonce,
  both `attestationSecurityLevel` and `keyMintSecurityLevel` must be TEE or
  StrongBox, and the leaf public key must be the key being enrolled. The
  hardware-enforced list must show a key generated on the device (`origin`)
  that needs user authentication (`userAuthType` present, no
  `noAuthRequired`). Verified boot is required (`VERIFIED`,
  `deviceLocked=true`). A rejection logs the reason (`length`, `parse`,
  `expired`, `link`, `authority`, `anchor`, `clock` and so on), the chain length and
  each certificate's subject, issuer and notAfter.
- **Challenge**: 32 random bytes; the `home-secrets-step-up/1` payload holds
  the id, `principal`, action, path, key, version, `cas`, the new value's hash
  (`valueSha256`, update only) and `expires`. The client signs the payload as
  is (`SHA256withECDSA`, DER); the server verifies ECDSA-P256 (`p256`) and
  matches the operation with the request. A signature cannot be reused for
  another path, action or version. Open challenges live only in memory and are
  removed on first use, so none is valid twice or after a restart.
  A token can hold 8 open challenges and the service 64; an unused one stops
  counting after 60 s.
- Reveal needs `X-Step-Up-Session` from exchanging an `action=session`
  signature at `POST /v1/step-up`. The session lives 5 minutes, is bound to
  `token_id` and the key fingerprint, and does not survive a restart.
- Update, rollback and delete need `X-Step-Up-Challenge` and
  `X-Step-Up-Signature`; the nonce is single-use and bound to the exact
  operation.
- 5 signature or code failures start an exponential lockout (60 s, 120 s,
  240 s, … up to an hour); 10 failures within 60 s lock every token for
  5 minutes. The answer is `429` with `Retry-After`.
- Errors: `step_up_required`, `step_up_invalid`, `step_up_expired`,
  `device_not_enrolled`, `device_unavailable`, `enrollment_invalid` (one answer
  for a bad or expired code, nonce or attestation; the exact reason is only in
  the audit log), `enrollment_conflict`, `rate_limited`.

The public key is read from OpenBao on every challenge and session check, so
`--revoke` takes effect at once. The service looks for a revocation
marker in OpenBao every 30 s, with or without requests, and sends one push.

## Denylist

The owner chose to expose **the whole** catalog to the phone except the core.
The service answers `403 {"error":"path_forbidden"}` before calling OpenBao
only for:

- `openbao/*`: operator token, unseal and OpenBao internals;
- `infra/vpn/client-ca`: the client CA private key;
- `k8s/flux-system/*`: the GitOps deploy key and Flux internals;
- `k8s/agent-host-work/*`, `k8s/agent-host-personal/*`: agent host credentials;
- `k8s/home-assistant/scheduler-auth`: app tokens and the service token;
- `k8s/home-assistant/secrets-gateway`: the old TOTP secret.

The code also hides and forbids its own state path
`k8s/home-assistant/secrets-gateway-device`, even if it shows up in a live
listing. `infra/*` and `ci/*` outside these prefixes are open (for example
`infra/backup/offsite`, `ci/test`). The list is
[`manifests/deny.json`](../../projects/home/kubernetes/secrets-gateway/manifests/deny.json),
mounted from a ConfigMap. `openbao/configure.py` generates `policy.hcl` from the
same file and a test compares them, so code and policy cannot drift. The policy
also forbids `sys/*`, `auth/*`, `identity/*` and the destroy, delete,
undelete and subkeys endpoints; metadata delete is not granted. `delete` exists
only on `secret/data/*`, which is a version soft delete, not destroy.

## Audit

Every request to a secret, every enrollment and every step-up session or failure
logs `event=secrets.access` (`action`, `principal`, `path`,
`key`, `version`, `outcome`) without values; enrollment is
`action=device_enroll`, revocation `action=device_revoke` with principal
`service`. Reading the device status and issuing a challenge leave no record. The push body type
is built only from action and path, so a value cannot leak into it.

Pushes to `phone-push` (`module=secrets`, owner devices only) are not sent for
every request: `list` and `metadata` are only logged. Reveal, update,
rollback, delete, enroll, revoke, a failed or forbidden step-up and rate
limiting push. Each push carries `data {entity:"secrets", path?}` and
`deepLink home://secrets/path/<path with %2F for />` (`home://secrets`
without a path, `home://secrets/device` for enrollment), so the app opens the
right screen on tap. The text has the action and path, never the value. Pushes
are async and never fail the request; the app shows `module=secrets` with
`VISIBILITY_SECRET`, so paths stay off the lock screen.

## Environment

Required: `SECRETS_GATEWAY_SCHEDULER_URL`, `SECRETS_GATEWAY_SERVICE_TOKEN_FILE`,
`SECRETS_GATEWAY_CATALOG_FILE`, `SECRETS_GATEWAY_DENY_FILE`,
`SECRETS_GATEWAY_PHONE_PUSH_URL`. Defaults worth knowing: OpenBao
`http://openbao.openbao.svc:8200`, role `secrets-gateway`, SA token
`/var/run/secrets/tokens/token` (projected with audience `secrets-gateway`),
device path
`k8s/home-assistant/secrets-gateway-device`, listen `0.0.0.0:8096`.

## Code notes

- The OpenBao token from Kubernetes auth is cached until
  `lease_duration - 60s`. The projected SA JWT file is reread on every login,
  so kubelet rotation does not break it. A `403` clears the cache and retries
  login once. The mutex is held during login so parallel requests do not open
  several sessions.
- `deny.json` and `catalog.json` come from the ConfigMap, so the solution
  embeds no project paths.
- Handlers return `Result<Response, Rejection>` with `Rejection` holding a
  `Box<Response>`, so `?` works without `clippy::result_large_err`.
  `AuditScope` records action, principal, path and key once per request, and
  every refusal goes through `scope.reject(...)`, so audit and response always
  agree.
- A change to OpenBao and its audit record run in a separate task that the
  handler waits for (`scope.commit`, `detached`). A request timeout or a client
  that leaves drops only the handler, so a change is never left unrecorded.
- A lost `check-and-set` race rereads the metadata, so `currentVersion` in the
  `409` is the version to retry with.
- The attestation fixtures come from `packages/rust/android-attestation/testdata/generate.py`.
- A revocation is recorded first and its marker cleared after. If clearing fails,
  the next poll tries again without a second push.

## Build and tests

```bash
cargo test -p secrets-gateway
bazel test //solutions/secrets-gateway/...
bazel build //solutions/secrets-gateway:secrets-gateway_image
```

Hermetic: a fake OpenBao (auth login, list, metadata, data, CAS, soft delete,
device state) and a fake phone-push. The fake OpenBao checks capabilities
against `policy.hcl` on every request, so a missing `delete`/`read`/`list`
fails a test. Covered: the denylist, hidden device path, owner-only on every
route, session expiry, challenge bound to the operation, replay, a foreign
signature, key revocation, enroll code single use, expiry and limits, CAS
conflicts, soft-deleted update, no destroy, traversal and percent encoding, and
audit pushes without values.

Deployment, OpenBao role, policy and phone enrollment:
[`projects/home/kubernetes/secrets-gateway/README.md`](../../projects/home/kubernetes/secrets-gateway/README.md).
