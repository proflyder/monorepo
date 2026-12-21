# packages

Shared libraries and contracts that no single solution owns.

```text
packages/proto/      protobuf/gRPC contracts
packages/contracts/  cross-language protocols (wakegrant)
packages/rust/       shared Rust crates
packages/kotlin/     shared Kotlin code (Android)
```

Code that only one solution needs lives in that solution's own crate or
package. Only code used by several solutions or projects moves here.

## Code notes: `packages/kotlin/core`

- `endpoint/ServerEndpoint.kt`: base address of the server's Connect listener.
  Only `http(s)://host[:port][/prefix]` is accepted (IPv4, bracketed IPv6, DNS
  name). A bare host is rejected so the transport is never guessed. Credentials,
  query and fragment are rejected: the bearer token is a separate secret.
- `nav/PendingTransitions.kt`: queues navigation commands that arrive while the
  FragmentManager cannot commit safely (state saved or host not resumed).
  `TabRouteStack.push` skips a route that is already current, so no second
  transaction is created.
- `operation/SuspendRunCatching.kt`: `runCatching` for suspend blocks that
  rethrows `CancellationException`; otherwise work would continue after its
  scope died.
- `text/SpeakText.kt`: local validation of speaker text (the Speak button and
  the scenario builder). The server validates again.
