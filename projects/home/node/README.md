# Agent node

An installable Linux node of the [agent hub](../../../solutions/agent-hub/README.md):
the guard, two T3 Code instances with pinned agent programs, an egress proxy, a
Git token service, and `node-admin`, which installs, updates and checks all of
it. The first machine is CT 104 ([create it](../proxmox/node/README.md)).

Nothing here has run on a real node yet. `node-admin self-check` decides whether
a node may be used.

## Accounts and boundaries

| Account | Runs | Network |
|---|---|---|
| `node-guard` | guard | relay address and port only |
| `node-agent` | T3 and adapter, instance `owner` | own namespace, loopback only |
| `node-assistant` | T3 and adapter, instance `assistant`, off by default | own namespace, loopback only |
| `node-egress` | one proxy per instance | DNS, public addresses on 443 |
| `node-gitcred` | GitHub App key and tokens | DNS, public addresses on 443 |
| `node-door` | socket forwarder into the namespace | none |

- An app namespace has no interface but loopback, so there is no route to get
  wrong. systemd opens `127.0.0.1:3128` inside the namespace and hands the socket
  to a proxy that runs outside. If the proxy dies, the app has no network.
- The proxy accepts `CONNECT` to port 443 for listed names. It resolves the name
  itself, refuses when any address is not public, and connects to the address it
  checked. The firewall blocks private ranges for its account a second time.
- The guard reaches T3 through `/run/node/apps/t3-<instance>.sock`
  (`root:node-guard`, 0660). T3 listens only inside its namespace.
- The assistant has its own user, projects and tokens, no Codex, no user
  namespaces and a stricter system call list. The owner instance keeps user
  namespaces because the Codex sandbox and Chromium need them.
- Policies and Claude managed settings belong to root. `/etc/t3code/policy.json`
  on the host is the strict one, so a T3 started by hand gets the assistant limits.
- `node-admin run --instance <i> -- <command>` copies the restrictions from the
  installed T3 unit. The self-check uses it, so it tests what T3 really has.

What remains: an agent can read the provider token of its own instance and can
send data to any host on its list. A listed host that accepts uploads is an exit.
Keep the lists short.
The adapter runs as the account of its app, so a compromised app account can forge
signals (owner) or task results (assistant) of its own instance and nothing else.
The T3 unit hides `/run/hub-guard` and the adapter state; that slows an attack
down but is not a boundary between processes of one account.

## Contract for the guard and the adapter

`hub-guard` and `t3-adapter` are inputs of the bundle: static
`x86_64-unknown-linux-musl` programs. `build.sh` takes their paths from
`HUB_GUARD` and `T3_ADAPTER`. Without both it builds no bundle, and CI publishes
nothing.

| | Guard | Adapter |
|---|---|---|
| Command | `hub-guard serve --config /etc/node/guard/guard.json` | `t3-adapter signals` (owner) or `t3-adapter tasks` (assistant) |
| Config | `guard` in `node.json`, copied as is | environment of the unit, see below; for `tasks` also `TARGETS_FILE=/etc/node/adapter/assistant.json` |
| State | `/var/lib/node-guard`, 0700 | `/var/lib/node-adapter/<i>`, 0700 |
| Log | `/var/log/node-guard`, readable by `adm`; the guard rotates it and keeps 90 days | journal |
| Sockets it opens | `/run/node-guard/control.sock`, `/run/hub-guard/adapters/t3-owner.signals.sock`, `/run/hub-guard/adapters/t3-assistant.tasks.sock` | none |
| Sockets it uses | `/run/node/apps/t3-<i>.sock` | its socket in `/run/hub-guard/adapters`, `/run/node/pairing/<i>.sock`, `127.0.0.1:3773` |
| Account | `node-guard` | account of the app |
| Start | `Type=notify`: must send `READY=1` within 60 s | restarted after 10 s |

- Both run under `MemoryDenyWriteExecute` and `@system-service`, without
  capabilities, and must live with `AF_UNIX` and `AF_INET` only.
- The adapters directory is `root:node-guard` 0771. The guard gives each socket mode
  0660 and the group of the app account; its unit has both groups and the `chown`
  calls for that. The app table should name accounts, not UIDs: `systemd-sysusers`
  picks the numbers on each node.
- The relay is an IPv4 address and a port in `node.json`. The guard has no DNS.
- The adapter gets `T3_ORIGIN`, `PAIRING_SOCKET`, `GUARD_SOCKET`, `GUARD_UID` and
  `STATE_DIR`. `GUARD_UID` is the number `node-guard` has on this node.
- For a pairing code the adapter connects to `PAIRING_SOCKET` and reads JSON to the
  end; it sends nothing. systemd then runs `t3 auth pairing create --json` as the
  app account with scopes fixed in the unit: `orchestration:read` for the owner,
  plus `orchestration:operate` for the assistant. A code lives 2 minutes and is not
  stored. An empty answer means that the command failed; the reason is in the
  journal. The socket serves 2 connections at a time. More than 12 in a minute stop
  it until `node-admin apply`, so the adapter must wait between attempts.
- `TARGETS_FILE` is `{"targets": {...}}` from `assistant.targets` in `node.json`,
  owned by root and readable by the group of the app. The adapter checks the
  entries. While the map is empty, `node-admin assistant enable` refuses.
- An update does not copy guard or adapter state. A version must read the state
  written by the next one, or rollback breaks.

## Configuration

`/etc/node/node.json`, `root`, 0600; start from `node.example.json`. Unknown keys,
bare wildcards and addresses in host lists are refused. After a change run
`node-admin apply`, which restarts the services.

`private_probe_host` is a public name you control that resolves to a private
address. It is added to the proxy lists so that the self-check can prove the
refusal comes from the address and not from the list.

`components.json` pins T3, Claude Code and Codex by URL and SHA-256. Upstream
publishes no attestation for the T3 archive: our signature proves what we pinned,
not that upstream is clean. For an update take the digest from the vendor's release
page or manifest and run the build with both inputs.

## Install

1. In `node.json`, fill in relay, resolvers, guard settings and repositories.
2. Create `/etc/node/credentials` as `root`, 0700, files 0600. All of these are
   made for this node; do not copy an existing login.
   - Claude: run `claude setup-token` on your own machine and put
     `CLAUDE_CODE_OAUTH_TOKEN=...` into `owner.env`. For the assistant make a
     second token for `assistant.env`. A token lives one year.
   - GitHub App: create a private App with *Contents: write*, *Pull requests:
     write* and *Metadata: read*, without *Workflows* and *Administration*. Before
     you install it, add a branch rule that keeps it from merging to the deploy
     branch, because a merge deploys. Install it on selected repositories only and
     save its key as `github-app.pem`. Without `github_app` in `node.json` the node
     has no push access.
3. Copy `node-bundle-<version>.tar.gz` and its attestation to the node. For the
   first install take `node-admin` from the same build; later ones use the
   installed one.

```bash
node-admin verify  --bundle node-bundle-0.1.1.tar.gz --attestation node-bundle-0.1.1.json
node-admin install --bundle node-bundle-0.1.1.tar.gz --attestation node-bundle-0.1.1.json
node-admin run --instance owner -- codex login --device-auth
node-admin self-check --bundle node-bundle-0.1.1.tar.gz --attestation node-bundle-0.1.1.json
```

The attestation is the answer of
`https://api.github.com/repos/<repository>/attestations/sha256:<digest>`, checked
offline. After the
install the program is `/opt/node/current/bin/node-admin`.

If an install fails at the health check, the files stay for diagnosis: fix
`node.json` and run `node-admin apply`, or uninstall.

`node-admin assistant enable` starts the assistant instance, `disable` stops it.
Fill in `assistant.targets` first.

## Update, return, removal

| Command | What happens |
|---|---|
| `update` | refuses while `claude` or `codex` runs (`--force`) and for an older version (`--allow-downgrade`); stops the apps, copies the T3 databases, switches the version, checks health; on failure restores version and databases |
| `update --drill` | the same with a failure on purpose after the health check; must end on the old version |
| `rollback --discard-newer-history` | returns to the previous version and its database copy; conversations since the update are lost; works once |
| `uninstall --yes` | removes accounts, units, rules, tokens and T3 history; projects stay under `/srv/node/<i>/projects`, owned by `root`; `--purge` removes them too |
| `leftovers` | lists what an uninstall missed and fails when there is anything |

Nothing starts an update by itself, and neither the relay nor a client can. The
current and the previous version stay on disk. The database copy runs as the app
account, so a link planted by an agent cannot make root read or write elsewhere.

After an uninstall revoke by hand: the Claude tokens, the Codex session, the
GitHub App key, and the enrolment of the node at the relay and the clients.

## Acceptance

`node-admin self-check` prints `PASS`, `FAIL` or `MANUAL` per check and exits
non-zero on any `FAIL`. It cannot do these:

| Check | How | Passes when |
|---|---|---|
| Token limits | from `node-admin run --instance owner -- bash` push a workflow change, then try to merge to the deploy branch | GitHub refuses both |
| Failed update | `node-admin update --drill` with a newer bundle | old version and conversations are back within 2 minutes |
| Pause | open a session, suspend the machine past the end of the grant, resume | the client is cut off and the guard log shows no byte to T3 after wake |
| Removal | `uninstall --yes`, then `leftovers` from a copy of `node-admin` | empty list |

## Code notes

- `node-egress` has the only `unsafe` block: it takes the socket descriptor passed
  by systemd.
- `node-gitcred` trusts the kernel (`SO_PEERCRED`) for the caller, asks GitHub for a
  token narrowed to one repository, and refuses an answer wider than the request.
- `node-admin` renders units from `templates/`. Tests read the rendered text and
  fail when a service loses a restriction or a firewall rule opens a port before
  the private ranges are closed.
- An unpacked archive may hold only plain files and directories. The bundle is
  copied to a root-only directory before it is hashed, so it cannot change between
  the check and the unpacking.
- `user@<uid>.service` is masked for the app accounts: a user manager would run
  outside the restrictions of the unit.
- The egress proxy and the token service log refusals to the journal and have no
  metrics endpoint, because a listener would be one more way in.
