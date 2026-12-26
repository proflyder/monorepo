# A Mac as an agent node

`mac-node` makes a Mac a node of the [agent hub](../../../solutions/agent-hub/README.md).
A phone then controls Claude Code and Codex on it from the stock T3 app. The
[Linux node](README.md) locks its agents in; here they work as the owner, in the
owner's folders and with the logins they already have.

State: tested with temporary folders and fakes of the system commands, never installed
(`docs/PENDING.md`).

## Install

```bash
mise run hub:mac-install
```

Run it as the owner, without `sudo`, in your own terminal: it handles the relay token.
It needs `gh auth login`, `mise run secrets:pull` and the home network. It then

1. takes the newest `ghcr.io/proflyder/mac-node-bundle` and checks digests and signed
   provenance before a program from it starts;
2. reads the relay settings and `android_app` from `node.json` of the Linux node and
   compares `relay_key` with the relay itself. `--settings FILE` replaces the Linux node;
3. prints the plan and asks once. Until the answer nothing outside of a temporary folder
   changes; `-- --plan` stops here;
4. downloads T3 Code, asks for the `sudo` password, installs or updates;
5. pipes a one-time token from the relay to `mac-node join`;
6. runs the self-check and shows the QR code, unless a device is already enrolled.

Run it again after a stop, or to update. A healthy node of the newest version is left
alone; an unhealthy one is started anew, which ends running agents. `--node`, `--claude`,
`--codex` and `--t3-port` count only for the first run.

## Parts

| Service `local.agent-node.*` | Kind | Account | Does |
|---|---|---|---|
| `guard` | LaunchDaemon | `_agentnode` | dials the relay, checks grants |
| `pairing` | LaunchDaemon, started by its socket | owner | makes a pairing code for the adapter |
| `revocations` | LaunchDaemon, 04:10, 16:10 and at load | root | fetches the revoked phone keys |
| `t3` | LaunchAgent | owner | T3 Code on `127.0.0.1:3783` |
| `adapter` | LaunchAgent | owner | reports finished work as signals |

- T3 and the adapter live in the login session, because the login of an agent may
  be in the keychain. After a restart they start when the owner logs in on the
  screen; an SSH session is not enough.
- launchd listens on the pairing socket, so the adapter sees root as its peer, as on
  Linux. The socket has mode 0600 and belongs to the owner. launchd starts
  `t3 auth pairing create` as the owner, and no own code runs as root for this.
- launchd loads the two LaunchAgents for every user who logs in. For anyone but the
  owner they end at once with code 0.
- Everything is under `/Library/AgentNode`, plus five property lists in
  `/Library/LaunchDaemons` and `/Library/LaunchAgents`. `mac-node plan` prints each
  path with its owner and mode.
- `/Library/AgentNode/owner` belongs to the owner: T3 data, adapter state, logs
  and database copies. It is separate from the `~/.t3` of a desktop T3.

## Commands

All but `draft`, `plan`, `downloads`, `verify` and `leftovers` need `sudo`.

| Command | What happens |
|---|---|
| `draft` | finds `claude` and `codex`, starts them with `--version`, prints a `node.json`; run it as the owner |
| `plan --config FILE` | prints accounts, services, ports, addresses, folders and files; changes nothing |
| `install --config FILE --bundle … --attestation … --downloads …` | checks the signature, installs, starts, waits for health; safe to run again after a stop half-way |
| `join` | reads the one-time relay token from standard input and waits until the relay has accepted the node |
| `enrol --name NAME` | fetches the revoked keys, shows the QR code, asks for a confirmation |
| `lock`, `unlock` | closes all grants and refuses new ones; allows them again |
| `status`, `self-check` | shows the state; runs the acceptance checks |
| `apply` | applies a changed `/Library/AgentNode/node.json` and restarts the services |
| `update` | copies the T3 databases, switches, checks; on failure the old version and its databases come back |
| `rollback --discard-newer-history` | returns to the previous version once |
| `uninstall --yes` | removes services, account and folder. `--keep-history` leaves `owner/t3` |
| `leftovers` | lists what is left and fails when there is anything |

`uninstall` refuses while `owner/t3/worktrees` has working copies, because they may
hold unsaved work. `--discard-worktrees` deletes them.

By hand the token also goes only through a pipe, never into an argument or a file:
`… hub-relay token create | sudo /Library/AgentNode/current/bin/mac-node join`.

## Configuration

Start from `draft` or from [mac-node.example.json](mac-node.example.json). The file
has no secret and every account of the Mac may read it.

- `agents` maps `claude` and `codex` to the programs to use. An agent without an
  entry is switched off in T3 at every start. T3 may still ask a program in `path`
  for its version.
- `path` lists folders put before the system folders in `PATH`. Add one here when
  an agent needs more tools.
- `t3_port` must not be 3773, the port of a desktop T3.
- `relay_address` is the only place with the address of the relay.

T3 gets a fixed list of variables (`environment.rs`). A token, a proxy or an SSH
agent of a terminal does not reach the agents. T3 also reads the login shell for
its `PATH`; `SHELL` therefore points to a small script that answers this one
question without the profile of the owner. The terminal in T3 is a normal zsh.
Claude Code reads `~/.zshrc` itself when it runs a command.

At every start `mac-node` switches off the public preview tunnel and the update
checks in the T3 settings. A new installation asks before an agent acts; a later
choice of the owner stays. `mac-node` writes no T3 policy: its path is shared by the
whole machine and would limit a desktop T3 too. `plan` and `self-check` say when
such a policy exists.

## Add a project

The installer adds none and does not scan the disk. In the T3 app add a project on
this node and give the full path of its folder. macOS may then ask on the screen
for access to Documents, Desktop or Downloads; without an answer the agent gets a
permission error.

## What remains open

- **An agent has all rights of the owner.** Whoever has an open grant can read and
  change what the owner can, also outside of the project.
- Any process of the owner can talk to T3 on loopback, read its data and stop it.
  While T3 is down, another process can take its port and receive what the phone
  sends. `self-check` compares the listener with the process of the service.
- A process of the owner can forge signals of the adapter. It cannot read the node
  key, add a client, open a grant or change the audit log: they belong to
  `_agentnode` and the control socket answers only root.
- An agent that gets the sudo password has the whole Mac.
- A management profile or a security program can forbid a service. The command then
  names the service, stops the others and ends. Nothing tries to get around it.
- While the Mac sleeps it is offline. The clock of the guard goes on, so a grant
  ends on time. Power settings are not changed.

## Code notes

- The Mac bundle is a package of its own, so a node downloads only programs for its
  platform and `node-admin` and `mac-node` need not know each other's bundles.
- `mac-install.sh` copies `mac-node` to a folder of root and compares the digest there
  before root starts it. macOS keeps the caller's `PATH` under `sudo`, so the script
  gives root only absolute paths.
- `node-release` holds what both installers share: bundles, provenance, versions,
  database copies, revoked keys, the update with its return.
- `components.json` has one list per platform. A bundle carries only its own list, so
  an installed Linux `node-admin` reads the next bundle as before.
- Root runs a command with an empty environment and the system `PATH`. Homebrew
  belongs to the owner, and macOS keeps the caller's `PATH` under `sudo`.
- Before root starts a program or writes a definition, `trust.rs` checks owner, mode
  and access list of the path and all parents. A link may only stay in its folder.
- Root never opens a file in `owner/`: database copies run as the owner.
- A folder on macOS passes its group to new files. The adapters folder has the group
  of the owner, so the guard can give its socket that group without being a member.
- `join` takes the removal of `guard-state/join-token` as the sign that the relay has
  accepted the node.
