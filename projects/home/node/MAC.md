# A Mac as an agent node

`mac-node` makes a Mac a node of the [agent hub](../../../solutions/agent-hub/README.md):
a phone controls Claude Code and Codex on it from the stock T3 app. It is an ordinary
program of the owner in one folder, `~/AgentHub`. It needs no `sudo`, adds no account
and changes no setting of macOS or of the agents. After an installation it runs only
between `start` and `stop`. With [autostart](#autostart), which the owner switches on, it
also starts at login.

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
| `autostart on`, `autostart off` | starts the node at login, see [below](#autostart) |
| `status`, `self-check` | shows the state; runs the acceptance checks |
| `enrol --name NAME` | shows the QR code for one more device and asks for a confirmation |
| `pair` | shows a code that pairs the T3 app with this Mac |
| `lock`, `unlock` | closes all grants and refuses new ones; allows them again |
| `rollback --discard-newer-history` | returns to the version and the T3 databases before the last update, once |
| `assistant …` | lets an assistant start agents here, see [below](#the-assistant) |
| `backup …` | sends encrypted copies of chosen T3 threads to the home server, see [THREAD-BACKUP.md](THREAD-BACKUP.md) |
| `remove` | stops and deletes `~/AgentHub` and the autostart file. Then take the node off the relay and off the phone |

`remove` refuses while `t3/worktrees` has working copies, because they may hold unsaved
work; `--discard-worktrees` deletes them. `update`, `rollback` and `remove` refuse while
an agent runs; `--force` stops it. An update copies the T3 databases first and starts the
new version to check it. When the check fails the old version and its databases come
back. A node that was stopped is stopped again afterwards.

## Autostart

Off after an installation; the installer and an update never switch it on.

```bash
~/AgentHub/hub autostart on
```

This writes `~/Library/LaunchAgents/dev.proflyder.home.agent-hub.plist` and the program
`~/AgentHub/Agent Hub`, which launchd starts when you log in on the screen. A node that runs
is restarted, because launchd can only keep what it started itself. That ends the agents, so
the command refuses while one works; `--force` stops it. If launchd does not take the node,
autostart is off again and the node runs as before. A stopped node stays stopped until
`start` or the next login.

- `stop` holds until `start` or the next login. After a crash launchd starts the node again,
  at most every 30 s.
- `autostart off` ends no agent. The node runs on until `stop` or until you log out, but no
  longer comes back after a crash.
- Logging out ends the node and its agents. launchd waits up to 60 s for them; macOS may
  allow less when it shuts down.
- `autostart on`, `start`, `update` and `rollback` need the owner to be logged in on the
  screen, also when they are called over `ssh`.
- Before a `rollback` to a version without this command, run `autostart off`: the older
  `remove` would leave the file in `LaunchAgents` behind.

### What macOS asks

1. A notification says that `Agent Hub` can run in the background. Nothing has to be
   clicked. The switch is in System Settings > General > Login Items & Extensions; when it
   is off there, the node does not start.
2. A window asks whether `Agent Hub` may access Desktop, Documents or Downloads when a
   project is in that folder. T3 opens its projects right at start, so the window can come
   before any agent runs. Click **Allow** on the screen of the Mac. Until you answer, all of
   T3 hangs: its port is open, but neither the phone nor `self-check` gets an answer. macOS
   asks once for each folder and remembers the answer through updates of the node.

   `autostart on` with a running node, `start` and `update` wait about a minute for T3.
   Without an answer by then, `autostart on` switches autostart off again, `start` stops the
   node and `update` returns to the old version. At login the node waits as long as it takes.
3. After "Don't Allow", change it in System Settings > Privacy & Security > Files & Folders >
   `Agent Hub`, then run `stop` and `start`.

The permission is for `Agent Hub` and everything below it: every agent of the node can then
read this folder. Full Disk Access is not needed.

### The launcher

macOS gives folder access to the program that launchd starts, not to its children. For a
program without a developer certificate it ties the answer to the exact bytes. `mac-node`
changes with each version, so launchd starts `Agent Hub`
(`crates/node-launcher`) instead: it runs `current/bin/mac-node supervise` as a child, passes
SIGTERM and SIGINT on and returns the exit code of the child. It has no dependencies, version
or date, and an installed copy is never replaced by an update.

`crates/owner-node/templates/launchers.sha256` lists every launcher that is still good.
The build of the bundle and a unit test fail when the built bytes are not in the list, and
`self-check` compares the installed copy with it. `mac-node` carries the list, and the bundle
with `mac-node` is signed. When the build fails:

- A new compiler or linker changed the bytes: add the new hash and keep the old ones.
  Installed copies stay, and macOS does not ask again.
- The launcher itself had to change: add the new hash and remove those that must go. Then
  `self-check` fails on a Mac with an old copy and names `autostart on --replace-launcher`.
  After that macOS asks for every folder again; tell the owner before the release.

## The assistant

An assistant is a program on another machine, for example a chat or voice service. It starts and
follows agents in the projects the owner names for it. It works in the same T3 as the
owner, so its threads are in the T3 app under the title the assistant gave them. The part is off
after an installation. T3 and running agents go on through all of these commands.

```bash
~/AgentHub/hub assistant on
~/AgentHub/hub assistant invite --name work
~/AgentHub/hub assistant target add --client work --folder ~/src/app --agent claude:MODEL:low,high
~/AgentHub/hub assistant clients
```

`invite` prints a text for the assistant and asks to compare the code. Then open the
access once in Home: machine, "Clients", the assistant, "Allow assistant tasks". It stays
open through restarts of the Mac until it is revoked.

| `assistant` … | What happens |
|---|---|
| `on` | starts the part; tasks need an open access and a target |
| `off` | closes the access of all assistants, stops their tasks and ends the part. Clients and targets stay, but after `on` the access has to be opened again |
| `clients` | lists the assistants with limits and targets |
| `target add` | names a project by its folder; the folder must be a project of T3. The same name replaces the target |
| `target remove --client NAME TARGET` | takes it away; its running tasks go on without new messages |
| `limits NAME` | changes `--running` (2), `--starts-per-day` (20) and `--hours-per-task` (2) |
| `revoke NAME` | closes the access and stops the tasks; the client and its targets stay |
| `remove NAME` | also removes the client and its targets |

Options of `target add`:

- `--agent AGENT:MODEL[:EFFORT,…]`, repeatable. The assistant can choose only among these; the
  first with its first effort is the default.
- `--mode` is `approval-required` when not given: the owner answers every question in the T3
  app, the assistant cannot. `auto-accept-edits` and `auto` ask less. There is no full access.
- `--workspace worktree`, the default, gives each task a new working copy; `project` lets
  it work in the folder itself.
- `--name` is what the assistant calls the target, by default the name of the folder.

The access also ends with `revoke` or "Stop all access" in Home and with `hub lock`. All of
this works without the relay and holds after a restart. Before a `rollback` to a version
without this part, run `assistant off`: the older guard would leave the stored access
behind, and it would be open again after the next update.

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
the screen for access to Documents, Desktop or Downloads; with autostart on, T3 hangs
until you [answer](#what-macos-asks).

## What remains open

- **An agent has all rights of the owner.** Whoever has an open grant can read and
  change what the owner can, also outside of the project.
- **The guard is not protected from the owner's own processes.** Any program of the
  owner, an agent included, can read the node key, change the rules of the guard, open a
  grant, add a client and rewrite the audit log. This is the price of a node without an
  own account. The guard protects from outsiders and from the relay.
- **A task of an assistant is an agent of the owner.** A target chooses the project and mode
  it starts in and does not lock it into the folder. The
  assistant, its host and whoever may talk to it can give orders to this agent. A
  mode other than `approval-required` lets them run commands on the Mac without a question.
- Any process of the owner can talk to T3 on loopback, and can take its port while T3
  is down. `self-check` compares the listener with the processes of the node.
- A security program can stop a part. `start` then names the part, stops the others and
  ends. Nothing tries to get around it.
- While the Mac sleeps it is offline. The clock of the guard goes on, so a grant ends on
  time.
- A process that left its parent less than a second before T3 crashed and is a program
  of macOS itself, such as `/bin/sh`, can stay behind.

## Code notes

- With autostart on, `start` and `stop` load and unload the job in `gui/<uid>`
  (`bootstrap`, `bootout`), and `update`, `rollback` and `join` go through the same two steps.
  An unloaded job cannot come back before the next login. With autostart off `launchctl` is
  never called.
- The job has `ProcessType` `Interactive`: any other type lets macOS throttle CPU and disk of
  the node and of all agents below it. launchd restarts it only after an exit code other
  than 0, and a supervisor that was asked to stop returns 0.
- The launcher sets `AGENT_HUB_LAUNCHER`. A supervisor with this variable ends when its parent
  is gone, because launchd then starts a second launcher. It fails when another
  supervisor holds the lock, so launchd tries again later. It ends with 0 when the autostart
  file is gone. Before it starts the parts it ends what a killed supervisor left
  behind. An older `mac-node` ignores the variable and still runs below the launcher.
- `AGENT_HUB_LAUNCHCTL` replaces `/bin/launchctl` in the tests. Their sandbox forbids the
  real one.
- One supervisor starts guard, T3, pairing, adapter and revocations, with the assistant
  also a second pairing and adapter with an own token, and starts a part
  that ended again after 1 s, then 2 s, up to a minute. It holds a lock on
  `state/supervisor.lock` with its PID inside. The kernel drops the lock with the
  process, so a PID from a held lock is always the right one.
- The supervisor notes every descendant with PID and start time in
  `state/processes.json` once a second, because agents leave the session of T3. Only a
  process with both values unchanged gets a signal.
- An agent that started within the last second is found by the `T3CODE_HOME` it inherited.
  macOS hides the variables of its own programs, which leaves the gap named above.
- The supervisor creates missing folders itself, because an update is run by the old
  program, which does not know the folders of the new version.
- A supervisor can outlive the login session it was started in. macOS then no longer
  answers it who the owner is: `ssh` ends with "No user exists for uid …" and the agents
  lose their logins. Once a minute the supervisor asks `/usr/bin/id` for the name of its
  account; a bare number instead of a name means the session is gone. `status` and
  `self-check` show it. Nothing restarts by itself, since that would end running agents.
- Once a minute the supervisor looks at the free disk space and shows a macOS notification
  below 20, 10 and 5 GB, once per level; a level can warn again after 5 GB above it were
  freed. With a full disk the supervisor cannot write its state and ends; launchd starts it
  again until there is space.
- `watch` waits on a pipe from the supervisor. When the supervisor is killed the pipe
  closes and `watch` ends the noted processes. If both were killed, the next `start` or
  `stop` does it.
- `thread-backup/on` is the switch of the copies. The supervisor follows it in the same way.
- `assistant/` holds the switch, the allow list and the state of the second adapter. The
  supervisor reads the switch twice a second. A damaged switch counts as "off is not finished":
  the guard offers nothing, and `assistant off` completes it.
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
