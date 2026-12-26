# hub-transport

Pinned TLS, the guard's tunnel and the connector's dialer. The relay uses the
same TLS and link code from the other end. Protocol rules are in the
[solution README](../../README.md).

| Module | Use |
|---|---|
| `tls` | `TlsClient` and `TlsServer` for a `Profile` (`TUNNEL` or `CHANNEL`); `PeerCheck` decides about the peer key; `Secured` gives the peer key and the exporter value |
| `channel` | `ChannelAcceptor` for the guard, `ChannelConnector` for a client |
| `tunnel` | `RelayTunnel`, the `Tunnel` of the guard |
| `dialer` | `TcpRelayDialer`, the `RelayDialer` of the connector |
| `link` | one tunnel as HTTP/2: `RelayLink` opens streams, `NodeLink` accepts them. No other module knows `h2` |
| `framed` | length-prefixed messages on any stream; `into_parts` returns bytes that came after the last frame |
| `join_token` | text form of a join token |

## Rules for callers

- Call `shutdown` on a stream before dropping it. A dropped stream is a reset,
  and data that is still on its way may be lost.
- `TlsClient` finishes its handshake before the server has checked the client
  key. A refused client sees an error on its first read.
- A guard that lets unknown keys in for enrolment passes its own `PeerCheck` and
  looks at `Secured::peer_key` after the handshake.
- `ChannelConnector::connect` retries an unreachable relay and an offline node
  within the hold time. A wrong node key ends it at once.
- Call `RelayTunnel::network_changed` when the platform reports a new network.
  Sleep is noticed without help, by a jump of `Clock::boot_time`.
- `send_signal` returns after the acknowledgement or fails after 10 seconds. The
  tunnel does not store signals; the caller repeats them with the same
  `signal_id`.

## Behaviour of the tunnel

- Both ends ping every 5 seconds and give up after 3 more seconds of silence.
- The delay between attempts grows from 0.2 to 2 seconds, with jitter. After a
  refusal (`JOIN_REQUIRED`, `REPLACED`, another relay key and similar) it is 15
  to 30 seconds, so two guards with a copied key do not replace each other in a
  loop.
- The join token goes along until the relay answers `Ready` once.
- After `Drain` the guard dials again at once and keeps the old connection for
  its open streams until the grace time ends.
- A stream has a window of 128 KiB and a connection one of 8 MiB. 64 streams that
  nobody reads fill the connection window exactly, so 64 is the largest useful
  stream limit per node.

## Code notes

- `aws-lc-rs` is passed to `rustls` explicitly. The workspace also enables
  `ring`, so `rustls` has no default provider of its own and a program that uses
  `reqwest` still installs one.
- `rcgen` writes the certificate, because the key may live in hardware and only
  offers `sign_der`.
- `socket::prepare` sets `TCP_USER_TIMEOUT` on Linux besides keepalive. The kernel sends
  no probes while sent data is unacknowledged, so a stream to a phone that lost its VPN
  stayed open for minutes. The limit also ends a connection whose reader has taken nothing
  for 30 seconds.
- The tunnel sends no server name. The channel sends the node's, which the relay
  needs for routing.
