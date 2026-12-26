# Agent node

An installable Linux node of the [agent hub](../../../solutions/agent-hub/README.md):
the guard, two T3 Code instances with pinned agent programs, an egress proxy, a
Git token service, and `node-admin`, which installs, updates and checks all of
it. The first machine is CT 104 ([create it](../proxmox/node/README.md)). A Mac is a
different kind of node: [MAC.md](MAC.md). A Windows PC is of the same kind:
[WINDOWS.md](WINDOWS.md).

CT 104 runs it; no client is enrolled yet. `node-admin self-check` decides whether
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
  namespaces because the Codex sandbox and Chromium need them. It also has no
  `RestrictSUIDSGID`: systemd then blocks `openat2`, and the Codex sandbox does not
  start. `NoNewPrivileges` still makes setuid files useless there.
- Policies, Claude managed settings and Codex settings belong to root.
  `/etc/t3code/policy.json` on the host is the strict one, so a T3 started by hand
  gets the assistant limits. T3 refuses an empty list of drivers, so on a node
  without Claude this file names the chosen agents and keeps the other limits.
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
`x86_64-unknown-linux-musl` programs. `build.sh` builds them with the programs of
this folder and, with `RELEASE_VERSION` set, packs the bundle.

| | Guard | Adapter |
|---|---|---|
| Command | `hub-guard serve --config /etc/node/guard/guard.json` | `t3-adapter signals` (owner) or `t3-adapter tasks` (assistant) |
| Config | rendered by `node-admin`, see below | environment of the unit, see below; for `tasks` also `TARGETS_FILE=/etc/node/adapter/assistant.json` |
| State | `/var/lib/node-guard`, 0700 | `/var/lib/node-adapter/<i>`, 0700 |
| Log | journal; audit log in `/var/lib/node-guard/audit` | journal |
| Sockets it opens | `/run/node-guard/control.sock`, `/run/hub-guard/adapters/t3-owner.signals.sock`, `/run/hub-guard/adapters/t3-assistant.tasks.sock` | none |
| Sockets it uses | `/run/node/apps/t3-<i>.sock` | its socket in `/run/hub-guard/adapters`, `/run/node/pairing/<i>.sock`, `127.0.0.1:3773` |
| Account | `node-guard` | account of the app |
| Start | `Type=notify`: must send `READY=1` within 60 s | restarted after 10 s |

- Both run under `MemoryDenyWriteExecute` and `@system-service`, without
  capabilities, and must live with `AF_UNIX` and `AF_INET` only.
- The adapters directory is `root:node-guard` 0771. The guard gives each socket mode
  0660 and the group of the app account; its unit has both groups and the `chown`
  calls for that.
- `guard.json` is `root:node-guard` 0640. `node-admin` takes the node name and the
  relay and `android_app` from `node.json`, the numeric ids from `passwd` and `group`, and the longest
  grants from the code: 8 hours for an owner, 1 hour for a viewer, until revoked for the
  assistant. `t3-assistant` is in the file only while the assistant is enabled, and
  it has no `connect`. `hub-guard check-config` must accept the new file before it
  replaces the old one, because the guard rereads it and a damaged file closes all
  access.
- The first activation runs `hub-guard init` as `node-guard` when there is no
  `node.key`.
- The adapter gets `T3_ORIGIN`, `PAIRING_SOCKET`, `GUARD_SOCKET`, `GUARD_UID` and
  `STATE_DIR`. `GUARD_UID` is the number `node-guard` has on this node.
- For a pairing code the adapter connects to `PAIRING_SOCKET` and reads JSON to the
  end; it sends nothing. systemd then runs `t3 auth pairing create --json` as the
  app account with scopes fixed in the unit: `orchestration:read` for the owner,
  plus `orchestration:operate` for the assistant. A code lives 2 minutes and is not
  stored. An empty answer means that the command failed; the reason is in the
  journal. The socket serves 2 connections at a time. More than 12 in a minute stop
  it until `node-admin apply`, so the adapter must wait between attempts.
- `TARGETS_FILE` is `{"clients": {...}}` in the format of the
  [adapter](../../../solutions/agent-hub/adapters/t3-adapter/README.md#allow-list), owned by
  root and readable by the group of the app. Its content is `assistant.targets` of
  `node.json`: client id to `limits` and `targets`. While no client has a target,
  `node-admin assistant enable` refuses.
- A version refuses a `node.json` with keys it does not know. Before a return to an
  older one remove the keys that came later.
- An update does not copy guard or adapter state. A version must read the state
  written by the next one, or rollback breaks.

## Configuration

`/etc/node/node.json`, `root`, 0600; start from `node.example.json`. Unknown keys,
bare wildcards and addresses in host lists are refused. After a change run
`node-admin apply`, which restarts the services.

`agents` lists the agent programs of the node: `claude`, `codex` or both. T3 offers
only these, and the programs and settings of the others are not on the node. Without
the key a node has both, as in version 0.1.54. That version refuses the key, and an
update from it with the key set fails halfway with the services stopped. Set the key
after that update, and remove it before a return to 0.1.54.

| Agent | Components | Hosts it needs in `owner.hosts` | Sign-in |
|---|---|---|---|
| `claude` | `claude` | `api.anthropic.com`, `platform.claude.com` | token in `owner.env` |
| `codex` | `codex`, `codexcodemodehost` | `api.openai.com`, `auth.openai.com`, `chatgpt.com` | `codex login` |

The other hosts in the example serve Git and package registries. `node-admin` does
not compare the lists: remove the hosts of an agent you do not use.

To take an agent away, change `agents` and run `node-admin apply`. After the health
check it deletes the programs of that agent from the installed version. The previous
version stays whole for a rollback until the next update removes it. Remove its
token or session yourself.

To add one, change `agents`, download what `node-admin downloads` lists for the
bundle of the installed version and run `update` with that bundle. It adds the
missing programs and applies the configuration; the version and the databases stay.
Before that `apply` and an update to another version refuse and change nothing.

The assistant may run only Claude, so `assistant enable` refuses on a node without it.

`private_probe_host` is a public name you control that resolves to a private
address. It is added to the proxy lists so that the self-check can prove the
refusal comes from the address and not from the list.

`components.json` pins T3, Claude Code, Codex and its helper by URL and SHA-256.
Codex runs no command without `codex-code-mode-host`, a separate file of the same
release; both must have one version. Upstream
publishes no attestation for the T3 archive: our signature proves what we pinned,
not that upstream is clean. For an update take the digest from the vendor's release
page or manifest.

The bundle holds our programs and this list, not the components themselves. The
repository and its packages are public, and Claude Code and the Cursor SDK inside the
T3 archive may not be passed on. `install` and `update` take the files from
`--downloads` and check each one against the digest in the signed list. The list is
always complete; a node takes only the components of its agents.

## Release

A merge that changes the node, the guard or the adapter publishes
`ghcr.io/proflyder/node-bundle:<version>` with `node-bundle-<version>.tar.gz`,
`node-admin` and `SHA256SUMS`; both files get an attestation. The group `node_bundle`
of `deploy-services.yml` builds it again. Nothing installs it by itself. The same merge
publishes `mac-node-bundle` with `mac-node` (`build.sh darwin-arm64`) and
`windows-node-bundle` with `windows-node.exe` (`build.sh win32-x64`).

An installed node reads the bundle of its next version with its old program. So the names
of the published files and the form of `manifest.json` stay as they are; a test in
`node-release/tests/pack.rs` holds the form.

## Install

1. In `node.json`, choose `agents` and fill in resolvers, repositories and the
   relay: `relay_address` is an IPv4 address and port, because the guard has no DNS;
   `relay_key` is the output of `hub-relay key show`; `client_relay_address` goes into
   invites.
2. Create `/etc/node/credentials` as `root`, 0700, files 0600. All of these are
   made for this node; do not copy an existing login.
   - Claude, only when chosen: run `claude setup-token` on your own machine and put
     `CLAUDE_CODE_OAUTH_TOKEN=...` into `owner.env`. For the assistant make a
     second token for `assistant.env`. A token lives one year.
   - Codex, only when chosen: no file here; it signs in after the install.
   - GitHub App: create a private App with *Contents: write*, *Pull requests:
     write* and *Metadata: read*, without *Workflows* and *Administration*. Before
     you install it, add a branch rule that keeps it from merging to the deploy
     branch, because a merge deploys. Install it on selected repositories only and
     save its key as `github-app.pem`. Without `github_app` in `node.json` the node
     has no push access.
3. Get the release with `oras pull ghcr.io/proflyder/node-bundle:<version>` and copy
   `node-bundle-<version>.tar.gz` and its attestation to the node. For the first
   install also copy `node-admin`, checked as below; later ones use the installed one.
   The attestation is the answer of
   `gh api repos/proflyder/monorepo/attestations/sha256:<digest>`; `node-admin` does
   not read the `.jsonl` of `gh attestation download`.
4. Download the components: `node-admin downloads` reads `agents` from `node.json`
   on this node and prints a name and an address per line, and each file is saved under its name.

The first `node-admin` cannot check itself. Do it on another machine before the
program starts anywhere, with `gh` logged in:

```bash
gh attestation verify node-admin \
  --repo proflyder/monorepo \
  --signer-workflow proflyder/monorepo/.github/workflows/_native-publish.yml \
  --source-ref refs/heads/develop
sha256sum node-admin
```

The command must end with exit code 0 and print the same digest that `sha256sum`
shows. Copy the file, run `sha256sum node-admin` on the node, and start it only if the
digest is the same again.

```bash
node-admin verify  --bundle node-bundle-0.1.1.tar.gz --attestation node-bundle-0.1.1.json
mkdir downloads
node-admin downloads --bundle node-bundle-0.1.1.tar.gz | while read -r name url; do
  curl --fail --location --proto '=https' --output "downloads/$name" "$url"
done
node-admin install --bundle node-bundle-0.1.1.tar.gz --attestation node-bundle-0.1.1.json --downloads downloads
runuser -u node-guard -- /opt/node/current/bin/hub-guard join --state-dir /var/lib/node-guard
systemctl restart node-guard.service
node-admin self-check --bundle node-bundle-0.1.1.tar.gz --attestation node-bundle-0.1.1.json
```

With Codex, sign in once: `node-admin run --instance owner -- codex login
--device-auth`. The self-check does not need the sign-in.

`install` prints the node identifier. `join` reads the token of `hub-relay token
create` from standard input: paste it there, never into an argument, a file or
`node.json`. The guard uses it at the restart and deletes it. Clients are enrolled
with [`hub-guard enrol`](../../../solutions/agent-hub/README.md).

Before you enrol a phone, set `android_app` in `node.json` to the package and the
SHA-256 of the signing certificate of your app (`apksigner verify --print-certs`) and
run `node-admin revocations`. It fetches the list of revoked attestation keys from
Google with `curl` and stores it for the guard in `/var/lib/hub-guard-attestation`. The
list serves for 24 hours and nothing renews it by itself; without a fresh one the
guard refuses the enrolment and says so.

The attestation is the answer of
`https://api.github.com/repos/<repository>/attestations/sha256:<digest>`, checked
offline. After the install the program is `/opt/node/current/bin/node-admin`.

If an install fails at the health check, the files stay for diagnosis: fix
`node.json` and run `node-admin apply`, or uninstall.

`node-admin assistant enable` starts the assistant instance, `disable` stops it.
Enrol the client and fill in `assistant.targets` first; `hub-guard clients` prints its id.
On a Mac or a Windows PC [`hub assistant`](MAC.md#the-assistant) does both.

## Update, return, removal

| Command | What happens |
|---|---|
| `update` | with the bundle of the installed version only adds missing programs, see [Configuration](#configuration); otherwise refuses while `claude` or `codex` runs (`--force`) and for an older version (`--allow-downgrade`); stops the apps, copies the T3 databases, switches the version, checks health; on failure restores version and databases |
| `update --drill` | the same with a failure on purpose after the health check; must end on the old version |
| `rollback --discard-newer-history` | returns to the previous version and its database copy; conversations since the update are lost; works once |
| `uninstall --yes` | removes accounts, units, rules, tokens and T3 history; projects stay under `/srv/node/<i>/projects`, owned by `root`; `--purge` removes them too |
| `leftovers` | lists what an uninstall missed and fails when there is anything |

Nothing starts an update by itself, and neither the relay nor a client can. The
current and the previous version stay on disk. The database copy runs as the app
account, so a link planted by an agent cannot make root read or write elsewhere.

After an uninstall revoke by hand what the node had: the Claude tokens, the Codex
session, the GitHub App key, and the enrolment of the node at the relay and the clients.

## Acceptance

`node-admin self-check` prints `PASS`, `FAIL` or `MANUAL` per check and exits
non-zero on any `FAIL`. It cannot do these:

| Check | How | Passes when |
|---|---|---|
| Token limits | from `node-admin run --instance owner -- bash` push a workflow change, then try to merge to the deploy branch | GitHub refuses both |
| Failed update | `node-admin update --drill` with a newer bundle | old version and conversations are back within 2 minutes |
| Pause | open a session, suspend the machine past the end of the grant, resume | the client is cut off and the audit log shows no byte to T3 after wake |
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
- The parts shared with the Mac installer are in `node-release`; `node-testing` has
  their fakes.
- `components.json` has one list per platform, and `pack --platform` picks one.
- The agent of a component is in the code (`agent.rs`), not in `components.json`. The
  installed `node-admin` reads the list of the next bundle, and 0.1.54 refuses an
  unknown field and a hyphen in a name. A component nobody claims goes to every node.
- The self-check starts `codex-code-mode-host` with an empty input. The helper serves
  one connection on standard input and ends with code 0 when it closes, without a
  login or the network.
- `user@<uid>.service` is masked for the app accounts: a user manager would run
  outside the restrictions of the unit.
- The egress proxy and the token service log refusals to the journal and have no
  metrics endpoint, because a listener would be one more way in.
