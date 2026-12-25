# hub-connector-windows

[hub-connector](../hub-connector/README.md) for a Windows 11 PC, as a client only.
Two programs share one directory, `%LOCALAPPDATA%\AgentHub`:

- `hub-connector-tray.exe` keeps the local addresses open and shows nodes, open
  access and refusals. It opens, extends and closes access and locks a node.
- `hub-connector.exe` is the command line for the same actions and for enrolment.

## First use

```powershell
hub-connector allow "C:\Program Files\<app>\<app>.exe"
hub-connector enrol --alias desk
hub-connector open desk <application> 4h
hub-connector status --json
```

`enrol` reads the invite from standard input and prints a code to compare at the
node. The first enrolment creates the approval key, so Windows Hello asks for it.
No program is allowed at the start, not even a browser. `run` does the work of the
tray in a console.

## Keys

- **Channel key**: P-256 in the TPM (Platform Crypto Provider), not exportable.
  There is no software fallback.
- **Approval key**: one Windows Hello credential for all nodes, ES256, this device
  only, with user verification. After `new-key`, run `replace-key` for each node.

`hub.channel` accepts ES256 only. Windows Hello has it from Windows 11 22H2 when
its keys are in the TPM. If Hello was set up without the TPM it offers RS256, and
`enrol` stops with "Windows did not create an ES256 key". Then remove the passkeys,
turn Windows Hello off and on, and try again.

## Owner check

The local end of a connection is looked up in the TCP table of Windows. The
process must have the SID of the user of the connector and its program must be in
`programs.json`. The table is read again after the lookup, because a process
number can be reused. No row, two rows, a process that cannot be opened or a
damaged list refuse the connection.

What this does not stop: a program of the same user can change `programs.json` or
inject code into an allowed program. It gets the access that is open at that
moment; it cannot approve new access without Windows Hello.

An allowed browser is allowed as a whole, with all its pages and extensions.

## Build

`run-tests.sh` runs rustfmt and clippy for Windows. `build.sh` cross-compiles both
programs into `out/` with `SHA256SUMS`. CI does the same in the native unit
`hub-connector-windows` and publishes nothing. The unit tests of the neutral
modules run on any host.

## Code notes

- `unsafe` is only in `src/system/`. Everything that decides is outside it, behind
  `ProcessLookup`, `Authenticator` and `Ui`.
- Listeners use `SO_EXCLUSIVEADDRUSE`. Without it another program could bind the
  same address and take over connections.
- Every approval is verified on the PC before it is sent, so a wrong form of the
  signature shows up here and not as a refusal of the node.
- A credential that Windows can sync to other devices is refused.
- The log `connector.log` moves to `connector.old.log` at the start when it is over
  1 MiB. It has node names and reasons, no content.
