# hub-connector

The part on the client: gives every application of every node a local address and
carries its connections to the guard. It has no code for one platform; keys, the
consent dialog and the owner check are interfaces, implemented for the PC in
[hub-connector-windows](../hub-connector-windows/README.md). Protocol rules are in
the [solution README](../../README.md).

## Addresses

Every node has its own loopback host, `127.0.0.2` and up, and every application
its own port, 41000 and up. `status` prints them. The connector never listens on
`127.0.0.1`, on a wildcard or on a LAN address, and a registry file that asks for
one is refused as a whole.

The port does not move by itself. If another program holds it, the application is
shown with that problem and the connector tries again every 2 seconds; `port`
chooses another one.

While the connector runs it holds the address of every application of every enrolled
node, also without a grant, and resets the connections. This keeps other programs of
the computer off an address that a stock app trusts. It ends where the process ends:

- Before the connector starts, after it stops and before the first enrolment, any
  local program can take the port. The connector then shows the problem, but it
  cannot warn the stock app.
- `forget` frees the port of the node.

## What a local connection goes through

1. The owner check runs right after accept, before a byte is read or the relay is
   dialled. Anything it cannot determine is a refusal.
2. A stream to the guard is opened with both keys pinned. If the relay or the node
   is away, the connector tries again for up to 10 seconds while the local socket
   stays open.
3. Without a live grant the connection is reset at once and the `Observer` gets the
   reason. A browser shows a connection error; there is no error page, because the
   connector does not speak HTTP.

A stream that is already open is never moved to a new connection. The guard ends
it when the grant expires.

## State

The directory of the connector holds `nodes.json`: node keys, relay addresses,
names, hosts and ports, no secrets. Commands and the running agent share it; the
agent reads changes every 2 seconds. With a damaged file the addresses stay held and
every connection is reset; at the start nothing is known to hold. A second agent for the same directory does not start.

`history <node>` prints the audit log of a node, newest first, with the client an
action was for; `--before <number>` continues. `status` names the app of the assistant
and that its access lasts until it is revoked, and a clock problem with its source: the node's clock since
boot, the node's date, or a difference of more than 5 minutes to this device.

`forget` removes a node from this device only. The node knows the client until
another client runs `revoke`.

## Limits

| What | Limit |
|---|---|
| Nodes | 64 |
| Connections per application | 64 |
| Dialling the relay once | 3 seconds |
| Answer of the guard | 10 seconds |
| Confirmation of the code at the node | 6 minutes |

## Code notes

- `<alias>.localhost` was rejected as the address. Browsers ignore the port for
  cookies, so a page of one node could open the name of another node with its own
  port and receive the cookies of that node. With one address per node, that
  request goes to a listener of the other node.
- For the same reason, the host of a removed node is never given to a new node.
- Pages of an application that link to `localhost:<port>` on the node do not work
  through the connector.
- An attempt cut off by the end of the hold time says only that the relay is
  unreachable. It does not replace an earlier, clearer answer such as an offline node.
- A grant belongs to the client key, not to a process, so a command can open access
  that the agent then uses. They do not talk to each other.
- The tests run the real relay and transport with a scripted guard. macOS has only
  `127.0.0.1`, so the cookie test with two nodes is built for Linux and Windows.
