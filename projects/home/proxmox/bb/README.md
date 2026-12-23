# bb server on Proxmox (CT 103)

An unprivileged Debian 13 LXC `bb` for the bb server: static address and a
fixed MAC (DHCP reservation on the router), starts after HAOS and K3s
(`order=3`), data on the Proxmox local disk. The Mac is a bb machine and runs
the threads. Examples use `192.0.2.0/24`; real addresses, MAC and data
directory are in `secrets/NETWORK.md`.

| File | Purpose |
|---|---|
| `create-lxc.sh` | creates CT 103 (2 vCPU / 2048 MiB / 1024 swap / 16 GiB, `nesting=1`, host timezone, `onboot=1`); `--dry-run` prints `pct create`; leaves an existing CT alone |
| `install-bb.sh` | inside the CT: packages, Node.js checked by SHA-256, user `bb`, linger, user bus check, backup timer, optional offsite and dispatch keys; does not enroll |
| `bb-dispatch` | forced command of the SSH bridge to the `home-dispatcher` plugin |
| `authorized-key.sh` | one restricted `authorized_keys` line per key, a new source or command replaces the line of the same key |
| `bb-db-backup.sh` | `sqlite3 .backup` + `integrity_check` and `bb server export` |
| `user-instructions.md` | copy of `<BB_DATA_DIR>/AGENTS.md`, see below |

Node and template versions: `projects/home/proxmox/versions.sh`.

## 1. Create the CT and install

```bash
ssh root@192.0.2.26 'mkdir -p /root/bb-setup'
scp -r projects/home/proxmox/bb projects/home/proxmox/versions.sh \
  root@192.0.2.26:/root/bb-setup/
ssh root@192.0.2.26 '/root/bb-setup/bb/create-lxc.sh \
  --ip 192.0.2.30 --gateway 192.0.2.1 --dns 192.0.2.1 --mac 02:00:00:00:00:30'
```

`install-bb.sh` looks for `../versions.sh`, so keep the same layout inside the
CT: `/root/bb-setup/versions.sh` and `/root/bb-setup/bb/*`. Copy files with
`pct push 103 <src> <dst> --perms 755` and run
`pct exec 103 -- bash /root/bb-setup/bb/install-bb.sh [options]`:

- `--data-dir PATH`;
- `--offsite-pubkey FILE --offsite-from <k3s-node>` adds a line to
  `/root/.ssh/authorized_keys` with the forced command
  `tar -C /var/backups/bb -cf - bb-server-export.tgz`;
- `--dispatch-pubkey FILE --dispatch-from <k3s-node>` adds a line to
  `/home/bb/.ssh/authorized_keys`
  (`from=…,command="/usr/local/bin/bb-dispatch",restrict`), installs
  `bb-dispatch` (must sit next to the script) and the `0700` directory
  `/home/bb/.config/home-dispatcher`.

The script is idempotent (bb data, `/etc/bb-backup/env` and existing keys stay)
and does not touch the sshd config. It sets `PATH` and `LC_ALL` itself because
`pct exec` trims `PATH`; the Node.js tarball needs `libatomic1`.

The user bus check is mandatory (the script retries it). If
`runuser -u bb -- systemctl --user show-environment` with
`XDG_RUNTIME_DIR=/run/user/<uid>` fails, do not enroll: bb would install only
a detached daemon that does not survive a reboot. Use "Fallback to a VM"
below instead.

## 2. Enrollment

The command from the bb UI (Settings, Machines, Add machine) is single-use and
is a credential: do not pass it as an argument, commit or log it.

1. Open a `bb` shell with `HOME=/home/bb`,
   `PATH=/home/bb/.local/bin:/usr/local/bin:/usr/bin:/bin`,
   `XDG_RUNTIME_DIR=/run/user/<uid>`,
   `DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/<uid>/bus`
   (`pct exec 103 -- bash -lc 'runuser -u bb -- env … bash'`).
2. Paste the command; a user unit `bb-host-daemon-*` appears
   (`systemctl --user list-units "bb-host-daemon-*"`).
3. Record the data directory from `bb machine show`:
   `umask 077; echo BB_DATA_DIR=<path> > /etc/bb-backup/env`.
4. `systemctl start bb-db-backup.service` and check `/var/backups/bb`.

## 3. The `bb-dispatch` SSH bridge

mcp-gateway on K3s calls agents without any CT 103 port open to the outside:

```text
mcp-gateway --ssh bb@CT103--> /usr/local/bin/bb-dispatch
  -> POST http://127.0.0.1:38886/api/v1/plugins/home-dispatcher/http/rpc
     (x-bb-plugin-token + HMAC-SHA256 over "<timestamp>\n<body>", ±30 s window)
```

The gateway holds only the SSH key (Secret `mcp-gateway-bb-ssh`); the plugin
token and HMAC exist only on the CT. Plugin contract:
`solutions/bb-home-dispatcher/README.md`.

The bridge reads one JSON of at most 16 KiB on stdin with `method` one of
`targets`, `status`, `validate_spawn`, `spawn`, `send`, `turn_result`, `stop`,
`compact`, and writes the plugin response or
`{"ok":false,"code":…,"speech":…}` to stdout. Exit codes: `0` the plugin
answered (even 4xx/5xx), `1` transport (`bridge_error`), `2` refused without
calling bb (`body_too_large`, `unknown_method`, `invalid_request`), `3` the
bridge is not configured. `SSH_ORIGINAL_COMMAND` is ignored; bodies and
secrets are never logged.

Config (`0600 bb:bb` in `/home/bb/.config/home-dispatcher/`): `token`
(`bb plugin token home-dispatcher`), `hmac` (equals the plugin's `hmacSecret`
setting), optional `env` with `BB_DISPATCH_URL` (default
`http://127.0.0.1:38886`, loopback only, no credentials) and
`BB_DISPATCH_TIMEOUT` (1 to 120 s, default 15).

Assistant instance clients (`agent-host-work`, `agent-host-personal`) use the
forced command `/usr/local/bin/bb-dispatch --client <id>` (`install-bb.sh
--dispatch-client <id>` together with `--dispatch-pubkey`/`--dispatch-from`).
The bridge then signs with `clients/<id>.hmac` from the same directory
(`0600`), adds the `x-bb-dispatch-client` header and never uses the shared
`hmac`. Other arguments or a missing file give exit `3`. The same secret and
the client's profiles go into the plugin's `clients` setting.

Rollout:

1. On the K3s node: `ssh-keygen -t ed25519 -N '' -C bb-dispatch@gw -f
   /etc/mcp-gateway/bb_dispatch_key`.
2. `install-bb.sh --dispatch-pubkey … --dispatch-from <k3s-node>`.
3. Install the plugin from a path as `bb`: archive `solutions/bb-home-dispatcher`
   to `/home/bb/plugins/bb-home-dispatcher` (`chown bb:bb`), then
   `bb plugin install path:/home/bb/plugins/bb-home-dispatcher`.
4. In the `bb` shell with `umask 077`: `bb plugin token home-dispatcher > …/token`;
   `bb plugin config home-dispatcher set hmacSecret '<random>'` and the same
   value into `…/hmac`. Do not print the values.
5. `bb plugin config home-dispatcher set permissionMode auto` (`auto` or
   `accept-edits`; `full` is rejected) and `workerLimit`. Providers and
   machines come from the `profiles` plugin (`bb profiles providers …`,
   `bb profiles machines …`).
6. Check from the K3s node:
   `printf '%s' '{"method":"targets","params":{}}' | ssh -i /etc/mcp-gateway/bb_dispatch_key -o BatchMode=yes bb@192.0.2.30`.
   Any other command with this key also runs the bridge (empty stdin gives
   exit 2).

Rotation: `bb plugin token home-dispatcher --rotate` and rewrite `token`; set a
new `hmacSecret` together with `hmac` (otherwise 401). Removal: the key line,
`/usr/local/bin/bb-dispatch`, the config directory,
`bb plugin remove home-dispatcher`.

## User instructions and GitHub access

bb adds `<BB_DATA_DIR>/AGENTS.md` to the system prompt of every thread, on all
machines and providers, when a provider session starts. The file is installed
by hand: after editing `user-instructions.md`, copy it there as user `bb`. It
makes the agent name a thread by the meaning of the first message, because the
title service (`bb settings ai-services`) is off: bb cloud would receive the
first prompt of every thread.

GitHub CLI comes from the official apt repository and is signed in as user `bb`
(`gh auth login`, then `gh auth setup-git`). The token lacks the `workflow`
scope, so pushes that change `.github/workflows` are refused until
`gh auth refresh -s workflow`.

## 4. Backup and restore

A timer inside the CT (daily 03:30) writes `/var/backups/bb/bb.db` (`.backup` +
`integrity_check`) and `/var/backups/bb/bb-server-export.tgz`
(`bb server export`, checked with `gzip -t` and for `files/bb.db`). The export
is the restorable artifact (`bb server import`: database, auth secret, plugin
data, attachments); the sqlite copy alone is not enough. If the export fails,
the sqlite copy stays and the service exits with an error. Without
`BB_DATA_DIR` or a database it succeeds with a warning.

CT 103 is in the vzdump job `nightly` (`pvesh set /cluster/backup/nightly
--vmid 100,101,102,103`). Offsite pulls only the export archive:
`projects/home/backup/offsite/README.md`. Restore (vzdump and offsite):
`docs/REBUILD.md`, section "4a. BB server (CT 103)".

## 5. Moving the server, fallback to a VM

Plugins installed from `path:` (`profiles`, `home-dispatcher`) do not move:
put their sources on the target at the same path first. Enable `serverMove` in
Settings, Experiments, run `bb server move --to <host> --check`, resolve the
warnings, compare the data directory with `/etc/bb-backup/env`, and only after
the owner confirms run `bb server move --to <host>` (no `--yes`). The target
timezone must match the host.

If LXC does not work (user bus, reboot, bb updates), use a Debian 13 VM with
the same resources, `install-bb.sh` inside, and the same enrollment and
`server move`. Delete CT 103 only after a successful switch and a separate
confirmation.

## Checks

```bash
shellcheck projects/home/proxmox/bb/*.sh
python3 -m unittest projects/home/proxmox/test_bb.py projects/home/proxmox/test_bb_dispatch.py
```

The tests are hermetic: dry-run, backup, bridge signing (including the vector
from `solutions/bb-home-dispatcher/lib/hmac.js`), limits, no secrets in
output, `authorized_keys` idempotency against a local HTTP double.
