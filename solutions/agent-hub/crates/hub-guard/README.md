# hub-guard

The service on a node that authenticates clients, keeps grants and the audit log
and connects granted streams to local programs. Protocol rules and trust
boundaries are in the [solution README](../../README.md).

## Install and start

Run `init` once as the guard account. The state directory must exist and belong
to that account.

```bash
sudo -u node-guard hub-guard init --state-dir /var/lib/node-guard
hub-relay token create
sudo -u node-guard hub-guard join --state-dir /var/lib/node-guard
hub-guard check-config /etc/node/guard/guard.json
hub-guard serve --config /etc/node/guard/guard.json
```

`init` creates `node.key`, `tunnel.key` and `audit/`, and prints the node
identifier. It refuses to replace an existing node key. `hub-relay token create`
runs at the relay. `join` reads its token from standard input; the guard uses it
at the next start and deletes it once the relay has accepted the node.

| Flag of `serve` | Variable | Default |
|---|---|---|
| `--config` | `HUB_GUARD_CONFIG` | required |
| `--state-dir` | `HUB_GUARD_STATE_DIR` | `/var/lib/node-guard` |
| `--control-socket` | `HUB_GUARD_CONTROL_SOCKET` | `/run/node-guard/control.sock` |
| `--adapters-dir` | `HUB_GUARD_ADAPTERS_DIR` | `/run/hub-guard/adapters` |
| `--revocations` | `HUB_GUARD_REVOCATIONS` | `/var/lib/hub-guard-attestation/revocations.json` |
| `--metrics-listen` | `HUB_GUARD_METRICS_LISTEN` | none; loopback only; `/healthz`, `/readyz`, `/metrics` |

`RUST_LOG` sets the log level. Logs are JSON on standard output.

With `NOTIFY_SOCKET` set the guard sends `READY=1` after it has read the
configuration, checked the audit log and bound the control and adapter sockets.
READY does not mean that the relay is connected: that is the metric
`hub_guard_relay_connected`. An adapter socket that cannot be bound stops the
start. `/readyz` answers 200 while the configuration is valid and the audit log
accepts records.

## Configuration

One YAML or JSON file. Root owns the file and its directory, and no other account
may write to them. The guard account needs read access, for example `root:node-guard`
0640.

```json
{
  "node_name": "node-a",
  "relay_address": "192.0.2.10:7443",
  "relay_key": "abababababababababababababababababababababababababababababababab",
  "client_relay_address": "relay.example.com:7444",
  "android_app": {
    "package": "com.example.app",
    "signing_certificate_sha256": "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd"
  },
  "apps": {
    "t3-owner": {
      "connect": "unix:/run/node/apps/t3-owner.sock",
      "adapter": { "uid": 991, "gid": 991, "modes": ["signals"] },
      "max_duration_s": { "owner": 28800, "viewer": 3600 }
    },
    "t3-assistant": {
      "adapter": { "uid": 992, "gid": 992, "modes": ["tasks"] },
      "assistant": "until_revoked"
    }
  }
}
```

| Key | Meaning |
|---|---|
| `relay_address` | IP address and port for guards; a name is refused, the guard has no DNS |
| `relay_key` | output of `hub-relay key show` |
| `client_relay_address` | address that goes into invites |
| `android_app` | the only application whose key attestation is accepted; without it an enrolment needs `--allow-unattested` |
| `connect` | `tcp:<loopback>:<port>` or `unix:<absolute path>`; needed for `owner` and `viewer` |
| `adapter` | account of the app and its sockets; `tasks` goes with the `assistant` role and only with it |
| `max_duration_s` | longest grant of `owner` and `viewer`, at most 30 days; a role that is not listed gets no access |
| `assistant` | `until_revoked` is the only value: the role `assistant` gets access without an end. It needs `adapter` with the mode `tasks`. An `assistant` under `max_duration_s` is an error |

At most 32 apps, and one app for the assistant. Unknown keys are errors.

The guard reads the file every 2 seconds. A change closes the grants of apps
whose `connect` or `adapter` changed or whose new limit is shorter than the time
left, and makes open challenges invalid. A file that is missing, damaged or
writable for others closes all access until it is repaired. Changes of
`relay_address` and `relay_key` need a restart.

## Administration

The commands talk to the control socket (mode 0600). The guard answers root only,
on Windows SYSTEM only. `--as-owner` of `serve` and `check-config`, only in builds for macOS
and Windows, puts the user of the process in the place of root here, for the configuration
file and for the revocation list.

```bash
hub-guard status
hub-guard clients
hub-guard grants
hub-guard enrol --name phone --role owner --app t3-owner
hub-guard replace-approval-key <client-id>
hub-guard close-grant <client-id> <app>
hub-guard revoke <client-id>
hub-guard revoke --all
hub-guard lock
hub-guard unlock
hub-guard verify-log
```

`enrol` prints an invite as a QR code and as text. It is valid for 5 minutes and
one device. A wrong secret is refused and leaves the invite open. Compare the 8
digits with the device, then type the word `yes` or `y`. `no` or an empty answer refuses,
anything else asks again. Both sides show the digits only after the
device has committed to its keys. Without `--allow-unattested` the device must prove that its keys are
in Android key hardware and that the approval key asks for a biometric check on
each use, that they belong to `android_app`, and that no certificate of the chain is
revoked. The guard reads the revocation list from `--revocations`: root owns the file
and its directory, and the file is not older than 24 hours. The guard has no way to
fetch it; on a node `node-admin revocations` does. The attestation certificate of the channel key is therefore not
self-signed: its chain ends at a pinned Google root. Only the certificate of the TLS
connection is. Only an assistant may enrol without an approval key.

Only an owner approves grants, also those of viewers and the assistant. A grant ends
with its approver: `revoke` and `replace-approval-key` close every grant the client
approved. `lock`
closes everything and survives a restart; only the local `unlock` ends it.
Locking, closing and revoking work even if the disk is full. The guard then
repeats the write every second, and the client sees `INTERNAL`.

## Adapter sockets

The guard listens on `<adapters-dir>/<app>.<mode>.sock`, where the mode is
`signals` or `tasks`. The adapter connects and reconnects.

- The directory belongs to root or the guard account. Its group may write only if
  it is the guard's own group; world write access is refused. On a node:
  `root:node-guard` 0771.
- A socket has mode 0660 and the group from `gid`, so the guard account must be a
  member of that group. The guard also checks the UID of the peer.
- One connection per socket. A second one is closed while the first lives.
  An adapter sees its connection close slightly before the guard has let go of it, so the
  guard waits 250 ms for the first to end before it refuses the second.
- The first frame must carry `versions`. A task answer on a signals socket or a
  signal on a tasks socket ends the connection.
- A signal is acknowledged after the relay has delivered it. Without an
  acknowledgement within 10 seconds the adapter sends it again.
- A task call waits 30 seconds for its answer.
- On a tasks socket the guard first sends `TaskAccess` with the clients that have
  access, and again after every change. Task calls follow.
- When the configuration takes the tasks socket away or can no longer be read, the
  adapter gets an empty `TaskAccess` before the connection closes. A closed connection
  alone means nothing to an adapter: its tasks go on. The guard waits 5 seconds for an
  adapter that does not read, then cuts the connection. Open calls fail at once.

## Access until revoked

`grants.json` in the state directory holds the grants of the role `assistant`: the signed
approval and the time of opening. They survive a restart of the guard and of the machine.
All other grants are gone after a restart.

- The guard signs nothing itself. At the start it verifies each stored approval against
  the client list and the configuration, and drops what no longer fits.
- A file that is missing, damaged, readable for others or of another owner opens nothing.
- A grant is written before it opens. If that fails, it stays closed.
- An end is written at once. If that fails, access still ends, the guard deletes the
  file or repeats the write every second, and a lock stays until it succeeds.
- The adapter gets its first `TaskAccess` after the file is read, so a restart does not
  stop tasks.
- Whoever can write as the guard account can put back an older copy of the file with a
  revoked grant. The guard cannot tell it from the current one.

Remaining risk: the adapter runs as the account of its app. A compromised app
account can forge signals or task answers of its own instance, but not of another
one, and it can open no grant.

## Audit log

`audit/audit-<first sequence>.jsonl` holds one record per line with the hash of
its predecessor. A segment has 4 MiB and the newest 32 are kept, so the retention
is a size and not a number of days. The log has names, identifiers, durations,
byte counts and signed approvals, but no content and no secrets.

- No grant, enrolment, stream or task start happens without a written record.
- `lock` writes a record when the state changes. Equal repeated requests and refusals
  of one client become one record with `repeated`; the time they are collected for
  starts at 1 minute and grows to 1 hour.
- One client has a budget of 128 records, and one more every 5 minutes. Without budget
  an approval that opens or renews a grant and the start of a task get `RATE_LIMITED`.
  Locking, closing and stopping always work and are collected instead.
- The guard checks the whole chain at the start and does not run with a broken
  one. A last line without its end is a write that never finished and is removed.
- A line that another program adds or edits stops writing, and with it new access.

After damage, move `audit/` away for analysis, create an empty one with mode 0700
for the guard account and start again. The chain does not protect against an
administrator who cuts off its end or replaces all of it.

## Limits

| What | Limit |
|---|---|
| Challenges | 60 seconds, one use, 8 per client, 64 in total |
| Wrong approvals | 5, then a pause of 1 minute that doubles up to 1 hour |
| Requests per client | burst of 200, then 20 per second |
| Connections per client | 32 without a stream, 64 streams |
| Streams | 256 in total; the relay allows 64 per node |
| Unknown keys | 16 own places; a new one replaces the oldest |
| Answers to `PrepareEnrolment` | burst of 16, then 1 per second, per client; unknown keys share one |
| Unfinished handshakes | 32 of the 64 places at the relay, 10 seconds; a new one replaces the oldest |

Live streams close within 1 second after expiry, at once after a lock, close or
revoke, and within 2 seconds after a change of the file.

## Code notes

- A stream registers first and looks for its grant second, and whoever ends a grant
  removes it first and cancels streams second. In either order the stream closes.
- `Gated` in `session/pump.rs` checks the grant for each read and write to the app.
  After a suspend no byte passes, even before the next enforcement tick.
- The app is dialled before the log record of the stream is written. If the log
  fails, the app sees a connection that closes without a byte.
- The state of an app in `NodeStatus` comes from the last real connection. The
  guard never probes an app, because that would be traffic without a grant.
- A boot clock that cannot be read returns `BootTime::UNKNOWN`. It is later than any
  deadline, so every grant and challenge counts as expired.
- On macOS the boot clock is `CLOCK_MONOTONIC_RAW`, which goes on while the Mac
  sleeps. `CLOCK_UPTIME_RAW` stops then and would prolong a grant.
- After a jump of the date the state reports `WALL_TIME` only until the next record:
  then the wrong date is the newest one in the log.
- A task list is not written to the audit log. It starts nothing, and a client may ask
  for it often.
- `session/places.rs` keeps places free for new sessions. A handshake can lose its place
  before it ends, and the connector tries again within its hold time.
- `Access` serialises everything that opens or ends a grant with one mutex.
- `clients.json` has a format number, and an unknown field is an error. A new field
  needs a new number, and a rollback needs a version that reads it.
- `platform/` holds the clock, local sockets and the notify message. What Windows needs for
  them is in `packages/rust/windows-owner`. There a socket path is a private file with the
  random name of a pipe, and an adapter is always the user of the guard: its configuration
  has no `uid` and `gid`.
