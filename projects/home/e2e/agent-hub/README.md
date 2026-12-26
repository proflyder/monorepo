# Agent hub attack and compatibility tests

These tests attack the hub from `solutions/agent-hub` the way an outsider
would: on loopback, against the real relay, guard, transport, connector and T3
adapter. They never touch the cluster or another machine. `hub-testing` supplies
only clocks, keys and the owner check of the connector.

```bash
bazel test //projects/home/e2e/agent-hub/...
```

## Parts

| Part | How it runs |
|---|---|
| relay | the `hub-relay` program as a child process, so a test can freeze or kill it and read its log, state, memory and descriptors |
| hostile relay | in the test; it holds the genuine relay key and changes, records and redirects TLS records |
| guard | in the test with its own runtime, so it can stop cleanly or crash; the program itself answers only root |
| connector, adapter | the libraries, with stand-ins for the app and for T3 |

## Requirements

S and O are the security and operation requirements of the hub.

| Item | Test |
|---|---|
| S1 relay cannot read, change, replay, swap, enrol or downgrade | `relay_attacker` |
| S1 app traffic is absent from relay log, state, HTTP answers and memory | `relay_attacker`; memory on Linux only |
| S2 no grant, no byte | `grants` |
| S3 grant and approval bound to key, connection, node and app; foreign local program | `grants` |
| S5 expiry, close, revoke and lock within 5 s behind a frozen relay; nothing passes after a clock jump | `closing` |
| S5 access of an assistant outlives the guard and ends for good at a revoke | `adapter` |
| S6 decisions logged without content or secrets | `compat`, `adapter` |
| S7 file modes, control socket and app sockets refuse another user | `compat`, `adapter` |
| S11 damaged state or configuration, changed wall clock | `compat`, `grants` |
| O1 relay under 64 MB, added round trip under 10 ms, floods | `limits` |
| O1 places stay free for new sessions while many others begin | `limits` |
| O2 restart of relay, guard, app and connector, back within 10 s | `restarts` |
| O4 parsers and ports under damaged input, fixed seeds | `fuzz` |
| versions, unknown fields and requests | `compat` |

The rest needs a real machine or a person:

| Item | Why |
|---|---|
| S3 which program owns a local connection | the lookup belongs to Windows and Android; here its answer is given |
| S4 hardware-bound keys | needs a TPM, a security key and an Android key store |
| S5 real sleep | a test clock jumps instead of the machine |
| S7 separate accounts, reach of the agent account into the LAN | needs the accounts, units and firewall of an installed node |
| S8 signed updates and rollback | needs an installed node and a published bundle |
| S9 telemetry and egress of the app | needs the stock app and a capture on the node |
| S10 residual risks | a document, not a behaviour |
| O1 guard under 40 MB, delay on the LAN, typing from outside | the guard shares the test process; the network is loopback |
| O2 network change, the stock client | needs a phone and a PC that change networks |
| O3 deployment, alerts, rebuild | needs the cluster |
| O5 old path kept during the rollout, lost-phone and rollback drills | done by the owner |

## Code notes

- `HUB_RELAY_BIN` names the relay program; Bazel sets it.
- `limits` runs one test at a time because it counts descriptors of its own
  process.
- A test that moves the clock by hand moves it by at most 4 s while a tunnel must
  stay up. The transport takes a jump of 6 s for a wake-up and dials again.
- The guard pauses a client after five wrong approvals, so the statement test
  takes a new node for every four fields.
- A relay started by a parallel test holds a copy of the guard's lock file between
  fork and exec, so the harness repeats a start that finds the state in use.
- TLS 1.3 does not authenticate the outer type and version of a record. The
  altered-record test starts at the length field for that reason.
- A new weakness goes to the owner first and gets its test together with the fix.
