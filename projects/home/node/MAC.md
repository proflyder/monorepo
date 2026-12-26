# A Mac as an agent node

`mac-node` makes a Mac a node of the [agent hub](../../../solutions/agent-hub/README.md):
a phone controls Claude Code and Codex on it from the stock T3 app. It is an ordinary
program of the owner in one folder, `~/AgentHub`. It needs no `sudo`, adds no account,
service or login item, and changes no setting of macOS or of the agents. It runs only
between `start` and `stop`; after a restart of the Mac it stays off.

State: installed on the owner's Mac on 2026-12-27 (0.1.64); an agent created files there.
What is not checked yet is in `docs/PENDING.md`.

## Install

```bash
mise run hub:mac-install
```

It needs `gh auth login`, `mise run secrets:pull` and the home network. It then

1. takes the newest `ghcr.io/proflyder/mac-node-bundle` and checks digests and signed
   provenance before a program from it starts;
2. reads the relay settings and `android_app` from `node.json` of the Linux node and
   compares `relay_key` with the relay itself. `--settings FILE` replaces the Linux node;
3. finds `claude` and `codex`, starts them only with `--version`, prints the plan and
   asks once. `-- --plan` stops here, and nothing is left behind;
4. downloads T3 Code and writes `~/AgentHub`;
5. pipes a one-time token from the relay to `hub join`, which also starts the node;
6. runs the self-check and shows the QR code, unless a device is already enrolled.

Run it again to go on after a stop half-way, to start the node or to update it. `--node`,
`--claude`, `--codex` and `--t3-port` count only for the first run.

## Connect T3 Code on the phone

1. Open access to the machine in Home and copy the address from its page, for example
   `http://127.0.0.2:42100`. The host differs for every machine.
2. Run `~/AgentHub/hub pair` on the Mac. Take only the code from its output: the address
   printed there is the one of T3 on the Mac and does not work on the phone.
3. Enter the address and the code in T3 Code.

T3 does not offer a machine without a project. Add the first one on the Mac:

```bash
~/AgentHub/current/t3/t3 project add FOLDER --base-dir ~/AgentHub/t3
```

## Commands

`~/AgentHub/hub` followed by:

| Command | What happens |
|---|---|
| `start` | starts everything in the background and waits until it is healthy; the terminal may be closed. Does nothing when it already runs |
| `stop` | ends everything, running agents included |
| `status`, `self-check` | shows the state; runs the acceptance checks |
| `enrol --name NAME` | shows the QR code for one more device and asks for a confirmation |
| `pair` | shows a code that pairs the T3 app with this Mac |
| `lock`, `unlock` | closes all grants and refuses new ones; allows them again |
| `rollback --discard-newer-history` | returns to the version and the T3 databases before the last update, once |
| `remove` | stops and deletes `~/AgentHub`. Then take the node off the relay and off the phone |

`remove` refuses while `t3/worktrees` has working copies, because they may hold unsaved
work; `--discard-worktrees` deletes them. `update`, `rollback` and `remove` refuse while
an agent runs; `--force` stops it. An update copies the T3 databases first and starts the
new version to check it. When the check fails the old version and its databases come
back. A node that was stopped is stopped again afterwards.

## Configuration

`~/AgentHub/node.json` ([example](mac-node.example.json)) has no secret. `start` applies
a changed file.

- `agents` maps `claude` and `codex` to the programs to use. An agent without an
  entry is switched off in T3 at every start. T3 may still ask a program in `path`
  for its version.
- `path` lists folders put before the system folders in `PATH`. Add one here when
  an agent needs more tools.
- `t3_port` must not be 3773, the port of a desktop T3.
- `relay_address` is the only place with the address of the relay.

At every start `mac-node` switches off the public preview tunnel and the update checks
in the T3 settings. A new installation asks before an agent acts; a later choice of the
owner stays. T3 data is in `~/AgentHub/t3`, apart from the `~/.t3` of a desktop T3.

To add a project, give the full path of its folder in the T3 app. macOS may then ask on
the screen for access to Documents, Desktop or Downloads; without an answer the agent
gets a permission error.

## What remains open

- **An agent has all rights of the owner.** Whoever has an open grant can read and
  change what the owner can, also outside of the project.
- **The guard is not protected from the owner's own processes.** Any program of the
  owner, an agent included, can read the node key, change the rules of the guard, open a
  grant, add a client and rewrite the audit log. This is the price of a node without an
  own account. The guard protects from outsiders and from the relay.
- Any process of the owner can talk to T3 on loopback, and can take its port while T3
  is down. `self-check` compares the listener with the processes of the node.
- A security program can stop a part. `start` then names the part, stops the others and
  ends. Nothing tries to get around it.
- While the Mac sleeps it is offline. The clock of the guard goes on, so a grant ends on
  time.
- A process that left its parent less than a second before T3 crashed and is a program
  of macOS itself, such as `/bin/sh`, can stay behind.

## Code notes

- One supervisor starts guard, T3, pairing, adapter and revocations, and starts a part
  that ended again after 1 s, then 2 s, up to a minute. It holds a lock on
  `state/supervisor.lock` with its PID inside. The kernel drops the lock with the
  process, so a PID from a held lock is always the right one.
- The supervisor notes every descendant with PID and start time in
  `state/processes.json` once a second, because agents leave the session of T3. Only a
  process with both values unchanged gets a signal.
- An agent that started within the last second is found by the `T3CODE_HOME` it inherited.
  macOS hides the variables of its own programs, which leaves the gap named above.
- `watch` waits on a pipe from the supervisor. When the supervisor is killed the pipe
  closes and `watch` ends the noted processes. If both were killed, the next `start` or
  `stop` does it.
- The guard and the adapter accept only root as their administrator. `--as-owner`, which
  exists only in builds for macOS and Windows, puts the own user in its place.
- T3 gets a fixed list of variables (`environment.rs`), so a token, a proxy or an SSH
  agent of a terminal does not reach the agents. T3 also reads the login shell for its
  `PATH`; `SHELL` points to a small script that answers this one question without the
  profile of the owner. The terminal in T3 is a normal zsh.
- Sockets are in `run/` directly below the folder, because macOS allows 103 bytes for the
  path of a socket.
- `join` takes the removal of `guard/state/join-token` as the sign that the relay has
  accepted the node.
- The Mac bundle is a package of its own, so a node downloads only programs for its
  platform. `components.json` has one list per platform.
- `projects/home/e2e/owner-node` runs the whole life of a node under `sandbox-exec`, which
  refuses every write outside of the node folder and the temporary folder and every
  connection beyond loopback. CI runs it on macOS with the programs of the bundle
  (`checks.tar.gz` of the build; it is not published).
