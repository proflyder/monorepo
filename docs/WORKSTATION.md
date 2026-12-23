# Workstation in one command

Tools and secret access are defined in the repository: `mise.toml` (versions
and tasks) and `platform/workstation/` (CLI, secret catalogue). Nothing is
copied from another computer.

## New computer

```bash
brew install mise
git clone https://github.com/<owner>/<repo>.git && cd <repo>
mise trust && mise run setup
```

`setup` runs:

1. `mise install`: every tool in `mise.toml`, checksums from `mise.lock`, the
   same Python/Node versions as CI. `bazel` is a shim in
   `platform/workstation/bin`.
2. `mise run secrets:login`: OpenBao address, the human's login, password and
   TOTP. The script issues an orphan periodic token for this machine (policy
   `operator-kv`, period 30 days, name `workstation-<host>`), then revokes the
   human session and the machine's previous token. Files:
   `secrets/openbao/{addr,operator.token,username}` (0600, git-ignored). Needs
   LAN or VPN (VPN login is in Bitwarden).
3. `mise run secrets:pull`: `~/.ssh/home-lab/` (keys, known_hosts, a `config`
   with aliases `pve`/`k3s`/`haos`) and the private notes `secrets/NETWORK.md`.
4. `mise run doctor`: tools, token, SSH to the nodes, `gh`.

`gh auth login` is separate (browser).

## Secrets for scripts: one entry point

Deploy and maintenance scripts run only as `mise run admin:*` (`mise tasks |
grep admin:` lists them). Each task picks a fnox profile (`fnox.toml` holds
only OpenBao references). fnox reads the values with the machine token
(`workstation.py token`, which also renews it), writes file secrets to
temporary 0600 files, passes their paths in the variables the script already
reads (`INGRESS_PRIVATE_ENV`, `KUBECONFIG`, `OFFSITE_ENV_FILE`, ...) and deletes
them when the command ends. A script gets only the values its profile lists;
the shell stays clean. Tasks that need the cluster run inside
`with-kube-tunnel.sh` (a tunnel per call to the node). fnox calls the `vault`
CLI, which is a shim over `bao`.

A one-off command: `mise run secrets:exec -- -P <profile> exec -- <cmd>`. The
manual fallback for a file (for example the VPN CA for `vpncerts.py`) is
`mise run secrets:file <file>`, then `mise run secrets:clean <file>`.

## Daily

| Task | Command |
|---|---|
| compare the catalogue with OpenBao | `mise run secrets:check` |
| copy to Vaultwarden | `export BW_SESSION=$(bw unlock --raw)`, then `mise run vault:sync` |
| check everything | `mise run doctor` |
| new tool version | edit `mise.toml`, then `mise lock --platform linux-x64,macos-arm64` |

mise sets `BAO_ADDR`, so `bao kv get secret/infra/...` works directly with
`BAO_TOKEN=$(cat secrets/openbao/operator.token)` for that one command. In a
linked worktree the token comes from the main checkout; restored files go to
the current checkout's `secrets/`.

Revoking a machine: an admin in the OpenBao UI, Access, Tokens (or
`bao token revoke -accessor`). Tokens are named `workstation-<host>`.

## CI

CI takes versions from the same `mise.toml` through `.github/actions/mise` (each job
installs only its tools via `install_args`), checksums from `mise.lock`. Bazel
comes from `bazel-contrib/setup-bazel` (own cache); Java, Android and Zig come
from their official actions.
