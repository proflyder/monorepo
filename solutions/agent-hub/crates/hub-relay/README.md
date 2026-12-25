# hub-relay

Passes connections of clients to nodes and signals of nodes to a push service. It
holds no key and no credential that a node accepts. Protocol rules are in the
[solution README](../../README.md).

## Commands

```bash
hub-relay serve
hub-relay healthcheck
hub-relay token create
hub-relay node list
hub-relay node remove <node-id>
hub-relay key show
```

The administration commands work on the state file, so run them next to the
service. `token create` prints a token for one node and 10 minutes. `node remove`
closes a live tunnel within 5 seconds. `key show` prints the SHA-256 of the relay
key, which a guard pins.

## Settings

| Variable | Default | Meaning |
|---|---|---|
| `HUB_RELAY_KEY_FILE` | required | P-256 key, PKCS#8 PEM |
| `HUB_RELAY_STATE` | `/data/relay.db` | node registry |
| `HUB_RELAY_NODE_LISTEN` | `0.0.0.0:7443` | port for guards |
| `HUB_RELAY_CLIENT_LISTEN` | `0.0.0.0:7444` | port for clients |
| `HUB_RELAY_HTTP_LISTEN` | `0.0.0.0:8080` | `/healthz`, `/readyz`, `/metrics`; keep it internal |
| `HUB_RELAY_PUSH_URL` | none | full URL of the push service; without it no signal is acknowledged |
| `HUB_RELAY_PUSH_TOKEN_FILE` | none | bearer token, required with a URL |
| `HUB_RELAY_DRAIN_SECONDS` | 3 | time for open streams at shutdown |
| `HUB_RELAY_MAX_NODES` | 64 | registered nodes |
| `HUB_RELAY_MAX_STREAMS` | 256 | client streams in total |
| `HUB_RELAY_MAX_STREAMS_PER_NODE` | 64 | client streams per node, at most 64 |

A new key can be made with
`openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256`. After a change
of the key every guard needs the new digest; clients need nothing.

A longer drain delays recovery, because a stream of a terminal or a web client
does not end by itself.

## Push request

`POST` with a bearer token; any 2xx answer counts as delivered, a redirect does
not. The service removes duplicates by `signal_id`.

```json
{"signal_id": "<32 hex>", "kind": "needs_approval", "node_id": "<node id>", "ref": "<32 hex>", "occurred_at_unix_ms": 1767225600000}
```

Kinds: `finished`, `failed`, `needs_approval`, `needs_answer`, `resolved`.

## State

The registry holds node identifiers, digests of tunnel keys, two times per node
and the hashes of open join tokens. If it is lost, each node needs a new token and
clients need nothing. A valid proof with a new token also replaces the tunnel key
of a known node, for example after a new installation.

## Limits

| What | Limit |
|---|---|
| Tunnel handshakes that are not finished | 32, of which 8 per address, 5 seconds each |
| Failed tunnel handshakes | 5 per minute and address, then 1 minute without service |
| Clients that did not send a complete ClientHello | 64, of which 32 per address, 5 seconds each |
| ClientHello | 16 KiB |
| Signals | 60 per minute and node |

An IPv6 /64 network counts as one address. If the platform hides source
addresses, all guards share one limit and one failure count.

## Metrics

All names start with `hub_relay_`: `nodes_online`, `nodes_registered`,
`streams_active`, `connections_refused_total{port,reason}`,
`tunnels_total{result}`, `tunnels_replaced_total`,
`client_streams_total{result}`, `signals_total{result}`. There are no node names
in them; the log has the node identifiers.

Alert on repeated growth of `tunnels_replaced_total`: a node that changes its
network adds one now and then, a copied tunnel key adds one every 15 to 30
seconds. `tunnels_total{result="version"}` means that guard and relay have no
common version.

## Code notes

- When the node gives up a stream, the client gets 15 seconds to read what is left, and
  then the relay closes its side. A client cannot keep a place that the node has left.
- `rustls` parses the ClientHello (`Acceptor`); the relay only collects bytes and
  replays them. The tests feed it 40,000 damaged and random inputs.
- An unknown or offline name is answered with the TLS alert `unrecognized_name`,
  so a connector can tell it from a broken relay. The alert is not authenticated
  and is only a hint to try again.
- A client connection holds permits and its stream, not the session. Otherwise it
  would keep a replaced tunnel alive.
- The registry is compared with the live tunnels every 5 seconds, because
  `node remove` runs in another process. The list of tunnels is read first, so a
  node that joins in between is not closed.
