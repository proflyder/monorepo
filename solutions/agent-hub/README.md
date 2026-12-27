# agent-hub

Remote access to programs on own machines, such as a coding agent or a web
terminal, through an own relay. A node opens no inbound port, the relay cannot
read the traffic, and nothing reaches a program without a grant that the node
checks itself. A grant of a person has a time limit. Only the task app of an
assistant can stay open until it is revoked.

State: guard, relay, connectors for Windows and Android and the T3 Code adapter
exist and are tested against each other. The relay and the first node run at home;
no client is enrolled yet (`docs/PENDING.md`).

## Architecture

```text
stock app client ─ loopback ─► connector ══ TLS 1.3, both keys pinned ══► guard ─ loopback ─► app
                                   └───────────► relay ◄── tunnel ────────┘
```

- **Node**: a machine that runs apps behind a guard. **Client**: a phone or PC.
- **Guard**: dials the relay, authenticates clients, owns enrolment, grants,
  policy and the audit log of its node.
- **Relay**: picks the node by the server name in the ClientHello and copies
  bytes. It also passes signals on to a push service.
- **Connector**: listens on loopback for one stock app, holds the client keys
  and speaks to the guard.
- **Adapter**: talks to one app on the node. It turns app events into signals
  and carries out task calls of the assistant role.

A relay stream carries one inner TLS connection. The first frame decides its
use: after `OpenApp` and `Opened` it is raw app bytes, otherwise it stays a
request and response channel. The relay cannot tell the two apart by name.

## Trust boundaries

| Party | Trusted with | Not trusted with |
|---|---|---|
| Relay and its host | availability, timing and sizes, signals | content, app names, identities of clients, grants |
| Client device | its own two keys | anything without a grant; a compromised client can use an open grant |
| Guard account | node key, policy, client list, audit log | nothing further |
| App account and agents | app data | guard keys, policy, log and control socket |
| Assistant | tasks in the targets the node lists for it | other targets, tasks of others, answers to questions and approvals |
| Node administrator | everything on the node | other nodes |

On a [Mac](../../projects/home/node/MAC.md) or a
[Windows PC](../../projects/home/node/WINDOWS.md) the last three accounts are one: guard,
adapter and agents run as the owner, and the assistant works in the same T3 Code
as the owner. The guard and the adapter still limit the assistant, but an agent
it starts has the rights of the owner.

Task text of the assistant role is visible to the service that sends it. That is
the one exception to end-to-end confidentiality.

## Module map

| Path | Holds |
|---|---|
| `packages/proto/hub/` | schemas: `common`, `tunnel` (guard and relay), `channel` (client and guard), `adapter` (guard and adapter) |
| `crates/hub-protocol` | generated messages, constants, codec, version choice, identifiers, statements, enrolment values; `port` has `Clock` and `SignalSink`. No I/O |
| `crates/hub-transport` | `Tunnel` (guard side), `RelayDialer` (connector side). Takes its key as a `Signer` and answers the join challenge of the relay with `join::prove`, so it never holds a private key |
| `crates/hub-identity` | `Signer`, `ApprovalSigner`, `KeyStore`; verification of approvals and node joins |
| `crates/hub-policy` | `Policy`, `GrantStore`, `AuditSink` |
| `crates/hub-guard` | `AppDialer` |
| `crates/hub-relay` | check and acknowledgement of a signal |
| `crates/hub-connector` | `OwnerCheck` for loopback connections |
| `crates/hub-connector-windows` | owner check by user and program; `ProcessLookup` is the system part |
| `crates/hub-testing` | in-memory fakes and the generator of the golden fixtures; test only |
| `adapters/t3-adapter` | the only place that knows T3 Code |
| `kotlin/` | the same messages and contract functions for Android |
| `testdata/contract/` | golden fixtures read by the Rust and Kotlin tests |

Transport, policy, identity and app access do not depend on each other; only the
guard and the connector combine them.

## Protocol rules

### Frames and versions

- A frame is a 4-byte big-endian length and one protobuf message, 1 to 16384
  bytes. A longer or empty length is refused before the body arrives.
- A schema changes by adding fields and enum values. Numbers are never reused.
  An unknown enum value or an unset `oneof` is an unsupported request, never a
  default action.
- Each side states a version range and the highest common version applies.
  Without one the peer gets `VERSION_UNSUPPORTED` with the supported range. The
  first `ClientFrame` carries the range and a request in one round trip, so the
  request must be valid in every version of the range.
- The channel and the adapter protocol speak version 2, the tunnel version 1.
- The fixture file of a released version stays as it is. A new version gets a
  new file next to it.
- `GrantStatement` and `JoinStatement` are the exception: they are frozen. A new
  field needs a new payload type, because an older client would sign something it
  cannot show. `until_revoked` was added without one: it is absent from every
  statement of the old kind, and strict decoding makes an older client refuse the rest.

### Keys and identifiers

- All keys are P-256 and travel as uncompressed SubjectPublicKeyInfo; another
  encoding of the same key is refused.
- A node or client identifier is the lower-case base32 form of the first 160
  bits of SHA-256 over that encoding. The server name is `<node-id>.hub.internal`
  and is never resolved through DNS.
- Certificates are self-signed containers. Both sides compare the public key with
  the enrolled one and still verify the handshake signature. Dates and names in
  the certificate have no meaning. No 0-RTT and no resumption.
- The channel key of a phone has a second certificate, the leaf of its key
  attestation. That one is not self-signed: the Android key hardware issues it and
  its chain ends at a root of Google. It travels in `Enrol` and is checked once; the
  TLS certificate of the same key is self-signed like all others.
- Key exchange: prefer X25519MLKEM768, then X25519, then P-256. The classical
  groups must stay enabled, since Android offers the hybrid group only from API
  37. Put X25519 before P-384 to save a round trip.

### Enrolment

1. A node administrator starts it locally. The node prints an invite: node key
   digest, relay address and a 128-bit secret for one use.
2. The client checks the node key, creates its keys and sends `PrepareEnrolment`
   with a commitment to the node, channel and approval keys. The channel key is the
   one of the TLS connection.
3. The guard answers `EnrolmentPrepared` with 32 fresh random bytes. The client
   computes the 8-digit code over the commitment, this answer and all three keys and
   shows it.
4. Only now the client sends `Enrol` with the secret and the approval key. The guard
   accepts exactly the keys of the commitment. A key attestation uses
   `attestation_challenge(secret)`.
5. The node shows the same code, and the administrator confirms it there. The answer
   is `Enrolled`.

One connection prepares one enrolment. `Enrol` without a prepared one is a protocol
violation.

An assistant sends no approval key, because it must not approve anything. The
guard refuses every other role without one, and the connector library gives up if
a node answers with another role.

`ReplaceApprovalKey` repeats these steps for an enrolled client whose approval
key is gone, for example after a new fingerprint was added. It needs a new
invite from the local administrator. Existing grants of the client close.

An unknown client key may send only `PrepareEnrolment` and `Enrol`. All refusals of
an enrolment look the same: `ENROLMENT_REFUSED`. A wrong secret never closes an
invite; the invite ends when it is used, cancelled or expired.

A key attestation must name the application of the node configuration, package and
signing certificate, and no certificate of its chain may be on the revocation list
of Google. A list that is missing or older than 24 hours refuses the enrolment.

### Grants

1. `ChallengeRequest` names action, target client, app and duration or
   `until_revoked`.
2. The guard answers with the exact statement bytes. They contain a nonce for one
   use and the exporter value of this TLS connection.
3. The client decodes them strictly, compares them with its request
   (`check_answer`, `requireAnswer`), shows node, app, role and duration, and
   signs the DSSE v1 encoding.
4. The guard removes the nonce, verifies, asks the policy, writes the audit record
   and only then opens the grant.

- `client_id` is the approving client, `target_client_id` the one the grant is
  for. They differ when an owner opens access for the assistant role or closes
  the grant of another client. `channel_key_sha256` is the key of the target.
- `CloseGrant` (the own grant) and `Lock` need only the channel key, because they
  only take access away. Closing a grant of another client and revoking a client
  need a signature. Unlocking is local to the node and has no message.
- A grant keeps the client that approved it; a renewal makes the last approver that
  client. Revoking a client or replacing its approval key closes every grant it
  approved, with its streams.
- A deadline is a `BootTime`, which counts suspend. Wall time is for logs only.
  Grants with a deadline live in memory, so a guard restart closes them.
- `until_revoked` is the only way to say that a grant has no end. It comes with a
  duration of 0, never with a deadline, so a peer that does not know the field reads a
  grant that is over. The statement format allows it only for the role `assistant` and
  only for opening; there is nothing to renew.
- The guard stores such a grant as the signed approval and checks it again at each
  start: signature, node, approver, channel key, role and app must still fit. It ends with a
  revoke, a lock, the removal of the client or of its approver, a new approval key of
  the approver, or when the app leaves the configuration. It does not come back; the owner
  opens it again.
- Policy decides the maximum duration; `MAX_GRANT_SECONDS` is the outer limit of
  the format.
- A WebAuthn assertion must be made for `hub.internal`, with user presence and
  verification set and without the backup flags.

### Signals and tasks

- A signal has a kind, the node, two random 16-byte values and a time. There is
  no field for text, and other lengths are refused. `signal_id` removes
  duplicates; `ref` means something only on the node.
- The guard stamps the node on a signal of an adapter, and the relay checks it
  against the tunnel. The acknowledgement follows delivery to the next hop.
- Task calls work only for the assistant role. The guard adds the client
  identifier, so the adapter can limit a client to its own targets and tasks.
- `TargetList.targets` names the agents, models and efforts a caller may choose for each
  target. `StartTask.agent` asks for one of them; an unset field takes the first listed
  value, and anything else is `AGENT_NOT_ALLOWED`. `StartTask.title` becomes the name of the thread.
- Task text is at most 12 KiB, a result at most 2000 characters. `start` and
  `send` carry an idempotency key: a repeat returns the first answer, the same key
  with other content gives `IDEMPOTENCY_CONFLICT`.
- The guard tells the tasks adapter which clients have access: right after the
  adapter connects and after each change. While a client has none, the adapter
  refuses `start` and `send` and stops its running tasks, whether access ended by
  `Lock`, a closed grant or a revoked client. An adapter that was away learns
  the state when it connects. What a stop does is in the
  [adapter README](adapters/t3-adapter/README.md#end-of-access).
- `turn` is 1 after `start` and grows by one with each accepted `send`.
  `GetTaskResult.after_turn` asks for a result later than that turn; until one
  exists the answer is `RUNNING` without text. `completed_turn` names the turn the
  result belongs to and is 0 while there is none.
- `ListTasks` returns the tasks of the calling client only, newest first, at most 64.

### Node state

- `clock_fault` names the clock that is wrong. `BOOT_TIME`: the clock since boot
  cannot be read, and all access is closed, because no deadline can be checked.
  `WALL_TIME`: the date is before 2026 or more than 5 minutes behind the newest
  audit record; access works, but times in the log are wrong.
- `at_unix_ms` is the date of the node at the answer. A client reports a difference
  of more than 5 minutes to its own date. An older guard sends 0, which means that
  nothing is compared.
- `assistant_apps` holds the app of the assistant role, with `until_revoked`. Only an
  owner receives it.
- `target_client_id` in a history entry is the client an action was for. It is empty
  when there was none and in records without one.
- The adapter listens nowhere. The guard has one socket per app and mode:
  `/run/hub-guard/adapters/<app-id>.<mode>.sock`, where the mode is `signals` or
  `tasks`.

### Where the drafts disagreed

- One draft had certificates with a checked lifetime, the other ignored dates.
  Dates are ignored: the pin decides, and a wrong clock cannot lock a node out.
- Closing appeared both as a signed action and as a plain button. Both exist,
  split by whose grant is closed.
- RS256 for Windows is left out. The contract has ES256 only; another algorithm is
  one more `ApprovalKeyKind` if hardware needs it.

## How to extend

- **App**: add it to the node policy and to the guard's app table. No code, as
  long as it accepts TCP on loopback. Signals or tasks need an adapter under
  `adapters/` that speaks `hub.adapter.v1` over a local socket.
- **Node**: create a join token at the relay, install the guard, start it with the
  token, then enrol clients on the node.
- **Client platform**: implement `KeyStore` and `OwnerCheck`. An owner that cannot
  be found is `Owner::Unknown`, which is a refusal.
- **Message**: change the schema, run `crates/hub-protocol/generate.sh`, add a case
  to `hub-testing/src/fixtures.rs` and write the fixture file again while the
  version is unreleased:

```bash
bazel run //solutions/agent-hub/crates/hub-testing:contract_fixtures > /tmp/hub-v2.json
mv /tmp/hub-v2.json solutions/agent-hub/testdata/contract/hub-v2.json
```

## Tests

```bash
mise run test agent-hub
mise run test agent-hub-kotlin
```

## Notes on the code

- `frame::split` returns the consumed length, so bytes that follow `OpenApp` in
  the same read are not lost.
- `decode_canonical` refuses unknown fields and compares the message with its own
  encoding. This also catches repeated fields and default values on the wire. The
  Kotlin lite runtime hides unknown fields, so `GrantStatements` rebuilds the
  message from the fields it knows and compares.
- The codec tests run 40,000 random and mutated frames with fixed seeds. The
  repository has no coverage-guided fuzzer.
- Exporter labels start with `EXPERIMENTAL`, the prefix RFC 5705 gives to labels
  without registration.
- The confirmation code compares the keys of both sides. Eight digits are enough
  because the client is bound to its keys before it learns the answer of the guard,
  so there is one try per connection.
- `Signer` is synchronous because `rustls` signs that way. `ApprovalSigner` is
  asynchronous because it waits for a person.
- `hub-testing` signs with fixed scalars and uses deterministic ECDSA, so the
  fixtures do not change between runs. Its keys protect nothing.
- `hub-protocol` holds the generated code. `generate.sh` formats it; clippy skips the module.
