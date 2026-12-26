# A Windows PC as an agent node

`owner-node` makes a PC with Windows 10 or 11 (x64) a node of the
[agent hub](../../../solutions/agent-hub/README.md): a phone controls Claude Code and
Codex on it from the stock T3 app. It is an ordinary program of the owner in one folder,
`%USERPROFILE%\AgentHub`. It needs no administrator rights, adds no account, service or
autostart entry, and changes no setting of Windows or of the agents. It runs only
between `start` and `stop`; after a restart of the PC it stays off.

State: installed on the owner's PC on 2026-12-27 (0.1.66); two agents created files there and
approvals from the phone work. CI runs the whole life of a node with the real T3, fake
agents and a local relay. What is not checked yet is in `docs/PENDING.md`.

## Before the first install

- Smart App Control must be off (Windows Security, "App & browser control"). Our programs
  have no code signature, and Smart App Control has no exception for one program.
- Claude Code or Codex is installed and signed in under the same account.
- The PC reaches the node port of the relay.

## Install

1. On the workstation: `mise run hub:windows-command`. It checks digests and signed
   provenance of the newest release and prints one line. It installs nothing there. The
   line has no secret.
2. On the PC: paste the line into an ordinary PowerShell window, not as administrator and
   not over SSH. It downloads our program into a temporary folder and starts it only when
   its SHA-256 is the one in the line. The program then downloads the bundle, checks its
   signed provenance, and downloads T3 Code by its pinned digest.
3. When it asks for the invitation, run `mise run hub:windows-invite` on the workstation.
   It needs `mise run secrets:pull` and the home network. The invitation holds the relay
   settings and a token that works once within 10 minutes. The PC does not show what you
   paste and writes the token to no file but the one the guard deletes after joining.
   Clear the clipboard afterwards, also its history (`Win+V`).
4. Read the plan and answer `y`. The program installs, joins the relay, starts the node,
   runs the self-check and shows the QR code for the phone.

If a variable such as `ANTHROPIC_API_KEY`, `CODEX_HOME` or `HTTPS_PROXY` is set, the
program names it and asks first: the agents of the hub do not get it.

The same steps update a node, start it, or finish an install that stopped half-way. A
node that has joined asks for no invitation. `--node NAME` of `hub:windows-command` names
the PC in the hub and counts only for the first install.

## Connect T3 Code on the phone

As on the [Mac](MAC.md#connect-t3-code-on-the-phone): the address comes from Home, and only
the code from `%USERPROFILE%\AgentHub\hub.cmd pair`. T3 does not offer a machine without a
project. Add the first one in PowerShell, with the installed version in the path:

```powershell
& "$HOME\AgentHub\versions\VERSION\t3\t3.exe" project add FOLDER --base-dir "$HOME\AgentHub\t3"
```

## Commands

`%USERPROFILE%\AgentHub\hub.cmd` followed by a command. They are the ones of the
[Mac](MAC.md#commands), with the same refusals. `start` needs a terminal that lets its
programs outlive it; it says so when the window does not.

`hub.cmd assistant …` works as on the [Mac](MAC.md#the-assistant), with a Windows path after
`--folder`.

## Configuration

`node.json` ([example](windows-node.example.json)) works as on the [Mac](MAC.md#configuration).
Two things differ:

- T3 adds the `PATH` of the registry and known folders of the agents to `path`.
- The terminal in T3 is PowerShell with the profile of the owner.

## When Windows gets in the way

- **Defender** may hold back a program or put it into quarantine. `start` then names the
  part, stops the others and ends. Nothing tries to get around it.
- **A question of the firewall** is not expected, because everything listens on loopback only.
  If one appears, refuse it.
- **`remove` leaves the folder** when a program in it is still open. It says so; delete
  the folder by hand.

## What remains open

The list of the [Mac](MAC.md#what-remains-open) applies: an agent has all rights of the
owner, one that an assistant started included, and the guard is not protected from other
programs of the owner. In addition:

- An administrator of the PC can read the files of the node.
- A process that an agent starts through WMI is outside of the job of the node and stays
  after `stop`.
