# agent-host: instance deployment

Service code: [`solutions/agent-host`](../../../../solutions/agent-host/README.md).
This directory holds the chart, the Flux base and the instance overlays: `work`
(cli-stream, Telegram) and `personal` (cli-rpc, MCP to HA, Music Assistant and
infra, the personal Telegram bot, the speaker voice and the app's Personal
tab).

| What | Where |
|---|---|
| Chart | [`chart/`](chart): every name derives from `instance` (`agent-host-<instance>`) |
| Base | [`flux/base/`](flux/base): namespace `agent-host-${AGENT_HOST_INSTANCE}`, `SecretStore`, `ExternalSecret` (`telegram`, `api`, `bb-ssh`), `HelmRelease` |
| Overlay `work` | [`work/`](work): chart values and the instance config `work/instance/{agent.yaml,persona.md}` as a ConfigMap |
| Overlay `personal` | [`personal/`](personal): config, persona, context, channel prompts and skills; `configItems` places them in directories; `ExternalSecret` for MCP tokens |
| Flux | `app-agent-host-work` and `app-agent-host-personal` in `flux/cluster/apps.yaml`, `AGENT_HOST_INSTANCE=<instance>` |
| Image | `ghcr.io/proflyder/agent-host`, Bazel `//solutions/agent-host:agent-host_image`, pin `AGENT_HOST_IMAGE` |
| Secrets | `secret/k8s/agent-host-<instance>/*`, readable only by role `agent-host-<instance>-eso`; `work`: `{telegram,api,workspace,mcp-env,bb-ssh}`, `personal`: `{telegram,api,mcp,bb-ssh}` |
| Data | PVC `agent-host-<instance>-data` (`local-retain`, `helm.sh/resource-policy: keep`) |
| Backup | nightly vzdump of the K3s VM, like the other `local-retain` volumes |

## The pod

- One container `agent-host serve --config /etc/agent-host/agent.yaml`, UID
  65532, read-only root, no ServiceAccount token, Pod Security `restricted`.
- `/data` is the PVC: the instance `state_dir`, the sessions SQLite, `HOME` and
  the CLI config directory (`/data/home`, `/data/cli-config`) that the
  guarantees validator requires.
- CLI credentials: the CLI's own login, once, interactively in the pod
  (`agent-host login`). The CLI stores and refreshes them in
  `/data/cli-config/.credentials.json` on the PVC; agent-host never reads them
  or passes anything to the CLI. The process runs with `umask 077`, the config
  directory is 0700, and the login survives pod restarts. Token refresh takes
  a lock file in the config directory (retried when busy), so concurrent CLI
  processes of one instance do not corrupt the file.
- Login state: `GET /health` returns `"login": "ok" | "required"` and
  `"auth": {"cli": ..., "mcp": {"<server>": "connected" | "needs_auth" |
  "failed"}}`. `required` means no credentials file, or a turn failed with a
  login error after the file last changed. The first login error and the first
  `needs_auth` of an MCP server reach the owner's bot as one message; the app's
  assistant panel shows the same under Voice, Login.
- Network: default deny, DNS to kube-dns and TCP 443 to public addresses
  (private ranges excluded). A CONNECT proxy inside agent-host on
  `127.0.0.1:3128` restricts domains: the CLI and the Telegram client go
  through it, and only `egress.allow_hosts` from `work/instance/agent.yaml` are
  allowed (the CLI API, login and token refresh hosts from the official docs,
  and `api.telegram.org`). Optional CLI traffic is off via `process.env`.
- The workspace overlay declares the watches. `work/instance/agent.yaml` sets
  the mechanics: `account_connectors` (watch channels with `connectors` run
  without the strict MCP config, same allowlist) and `cli_config_files` (the
  workspace is trusted for the non-interactive CLI). Details:
  [`WATCHES.md`](../../../../solutions/agent-host/WATCHES.md).
- Tracks: `tracks` in `work/instance/agent.yaml` (MCP `tracks` on
  `127.0.0.1:8651`, pinned session «Треки» ("Tracks"), `/sync` in the bot,
  SQLite `/data/tracks.sqlite`). The `write_tools` policy and connector tool
  names live only in the workspace overlay, which declares:
  - `write_tools.deny`: every account connector tool that sends, schedules,
    creates drafts, canvases or reactions, and the task tracker's write tools
    (exact names or server patterns);
  - `write_tools.allow_in.action:reply`: the send-message tool (the Send button
    of a suggested reply);
  - `write_tools.allow_in.watch:<id>.poll`: only for a watch whose poll needs
    to write;
  - `tracks.connectors`: connector patterns for track turns and for sending a
    reply from a track card;
  - the track update watch (no need for `tools: ["mcp__tracks__*"]`, every
    channel has it; `connectors` are the sources) with a prompt that reconciles
    open tracks and, optionally, `reply` in watch items.
- The API (`:8642`) accepts traffic from this release's smoke pods, mcp-gateway
  and the node address (voice-proxy is `hostNetwork`): `networkPolicy.apiClients`.
- Smoke: a Helm `post-install,post-upgrade` Job from the same image runs
  `agent-host smoke`: `GET /health`, then a short chat completion with the
  bearer key. With `login: required` the turn is skipped and the smoke passes
  with a warning, so the first deploy before login is not rolled back. A
  provider usage or rate limit also passes, with event `smoke_degraded`
  (`reason: provider_quota`) and no completion retries. Any other smoke
  failure rolls the `HelmRelease` back (`upgrade.remediation.strategy:
  rollback`).

## Owner steps

Before the first merge (the pod does not start without them):

1. **Telegram bot.** In @BotFather: `/newbot`, name and username, keep the
   token. `/setjoingroups` Disable, `/setprivacy` Enable. Get your numeric id
   from @userinfobot.
2. **API key.** `openssl rand -hex 32`.
3. **Write secrets** to OpenBao through `operator-kv` (GET, merge, POST with
   `options.cas`, see `docs/SECRETS.md`):
   `secret/k8s/agent-host-work/telegram` (`token`, `owner_id`) and
   `secret/k8s/agent-host-work/api` (`key`). Then `mise run vault:sync`.
4. **OpenBao policies.** `projects/home/kubernetes/openbao/configure.py`
   creates role `agent-host-work-eso`, its policy and the `deny` in `k8s-read`
   and secrets-gateway. A human runs it with an admin token
   ([`openbao/README.md`](../openbao/README.md)); the secrets-gateway policy
   follows [`secrets-gateway/README.md`](../secrets-gateway/README.md).
5. Merge. CI builds the image, a commit to `deploy/home-apps` sets
   `AGENT_HOST_IMAGE`, Flux applies `app-agent-host-work`. The smoke passes
   with a `login required` warning.

After the first deploy, log the CLI in once:

6. `mise run kubectl -- -n agent-host-work exec -it deploy/agent-host-work -- agent-host login --config /etc/agent-host/agent.yaml`
7. The CLI prints a link. Open it in a browser on your machine, log in with the
   work account, copy the code and paste it after `Paste code here`. The
   command ends with `{"login":"ok"}`.
8. Check: `/health` shows `"login": "ok"` and the bot answers in Telegram.

Re-login (account change, revoked session, `login: required` in health, a bot
notice or "login needed" in the app), any of:

- **Telegram:** `/login` in the bot. It sends the link and device code; a
  confirmation code, if the CLI asks for one, goes back as a reply. The bot
  ends with success or failure. `/login <server>` logs an MCP server in if it
  has a non-interactive login (`login.args` in `mcp_servers`); otherwise the
  bot suggests the next option.
- **`mise run assistant:login <instance>`** from the workstation: steps 6 and 7
  without manual `kubectl` (`work` or `personal`).
- **`mise run assistant:cli <instance>`**: an interactive CLI in the pod with
  the same environment as turns (config directory and `HOME` on the PVC,
  egress proxy, workspace as working directory, MCP of the sessions channel;
  another channel with `--channel <name>`). Use it for MCP servers that only
  log in through a browser redirect to localhost: run the CLI's login command
  inside the session. There is no permission bypass mode.

Both mise tasks reach the cluster through `mise run kubectl` (home kubeconfig
from OpenBao plus tunnel), never the current `kubectl` context. A new login
overwrites the credentials in place; no logout needed. A warm CLI process may
keep the old session until it idles; `/new` in Telegram starts a new process
right away.

## Workspace and agent threads (`work`)

The `work` instance's content (instructions, MCP servers, tool policy, prompts,
skills, egress domains, default bb project) is not in this repository: it
lives in a separate workspace git repository and in secrets. Mechanics and the
overlay contract: [`solutions/agent-host/README.md`](../../../../solutions/agent-host/README.md).

| What | In the pod | Source |
|---|---|---|
| Workspace URL, read-only token and branch | env `AGENT_HOST_WORKSPACE_URL`/`_TOKEN`/`_BRANCH` (agent-host only, never the CLI) | `k8s/agent-host-work/workspace#url,token,branch` to `agent-host-workspace` |
| MCP header values | files `/run/secrets/agent-host/mcp-env/<KEY>` into the CLI environment | all of `k8s/agent-host-work/mcp-env` (`dataFrom.extract`) to `agent-host-mcp-env` |
| bb bridge key | `/run/secrets/agent-host/bb-ssh/{id_ed25519,known_hosts}` | `k8s/agent-host-<instance>/bb-ssh` to `agent-host-bb-ssh` (both instances) |
| Bridge address | env `BB_SSH_ADDR=${BB_CT_IP}:22` | `flux-app-settings` |

The clone is `/data/workspace` on the PVC. git goes direct (NetworkPolicy
opens public 443), the CLI goes through the egress proxy, which passes MCP
domains from the overlay's `egress_hosts`. SSH to CT 103 is a separate
NetworkPolicy rule `${BB_CT_IP}/32:22` on both instances. The built-in MCP `agents`
listens on `127.0.0.1:8650`; the CLI bypasses the proxy for it (`NO_PROXY`).

A changed overlay is applied by restarting the process when no turns are
active (container restart; PVC and CLI login stay). State:
`GET /health`, `instance.workspace` and `instance.overlay`.

### Owner steps before merge

1. **Workspace repository.** A read-only token for that repository's contents.
   The root holds `CLAUDE.md`/`AGENTS.md` and the overlay
   `.agent-host/instance.yaml` (format in the agent-host README).
2. **OpenBao** through `operator-kv`:
   - `secret/k8s/agent-host-work/workspace`: `url` (HTTPS without
     credentials), `token`;
   - `secret/k8s/agent-host-work/mcp-env`: one key per variable the overlay
     references (`${KEY}`), names `[A-Z_][A-Z0-9_]*`;
   - `secret/k8s/agent-host-work/bb-ssh` and
     `secret/k8s/agent-host-personal/bb-ssh`: `id_ed25519` (a new
     `ssh-keygen -t ed25519 -N ''` key per instance) and `known_hosts`
     (`ssh-keyscan -t ed25519 <CT 103>`, check the fingerprint).
   Then `mise run vault:sync`.
3. **CT 103** (as `bb`, `umask 077`), for each instance `<i>` of `work`,
   `personal`:
   - client secret `openssl rand -hex 32` into
     `/home/bb/.config/home-dispatcher/clients/agent-host-<i>.hmac`;
   - `install-bb.sh --dispatch-pubkey <i>.pub --dispatch-from <k3s-node>
     --dispatch-client agent-host-<i>` (an `authorized_keys` line with
     `command="/usr/local/bin/bb-dispatch --client agent-host-<i>"`);
   - update the `home-dispatcher` plugin and set the clients in one JSON:
     `bb plugin config home-dispatcher set clients
     '{"agent-host-work":{"secret":"…","profiles":["work"]},"agent-host-personal":{"secret":"…","profiles":["personal"]}}'`;
   - update `/usr/local/bin/bb-dispatch` from `projects/home/proxmox/bb`.
   The `work` profile must allow only the Mac as a machine
   (`bb profiles machines`), otherwise threads can land on another machine.
4. Merge. Without the step 2 secrets the `ExternalSecret` is not ready and the
   instance's Flux Kustomization fails its health check.

## Agent hub

`personal` starts agents on the hub (`agents.backend: hub`), `work` still in bb. The channel key and the
address of the node go to `/data/hub` on the PVC. Both instances reach
the relay by its Service (`agents.relay`), and the egress policy opens only the
relay pods on 7444. The NodePort in the invite does not work from a pod: the host
rule `home_agent_hub` drops every source outside the LAN. The ingress policy of
the relay admits exactly these two pods to 7444.
Steps:
[switch to the hub and back](../../../../solutions/agent-host/README.md#switch-to-the-hub-and-back).

The toolset of `work` keeps the name `bb-threads`: the private workspace overlay
refers to it.

Flux applies the config from `develop` before the image automation brings the new
image, and the gateway and the assistants do not update together. agent-host
restarts on a changed config, so for some minutes the old image runs with the new
config or meets a gateway of the other version. The toolsets therefore list the
old tool names (`mcp__bb__*`, `mcp__infra__bb_*`) next to the new ones; remove them
together with bb. The gateway groups keep the names `bb.read` and `bb.act`
because an unknown group stops the gateway at start.

## Full access inside the pod

Both instances run with `guarantees.full_access: true`: `personal` with
`approvalPolicy: never`, `sandbox: danger-full-access` and every built-in
tool; `work` with `--permission-mode bypassPermissions` and no `--tools`, in
every channel and watch. The pod is the security boundary: owner-only
Telegram, the egress allowlist and NetworkPolicy, its own namespace and PVC,
no ServiceAccount token or RBAC, and `work` config only from the workspace
overlay. The cost: the model can read everything mounted in the pod (MCP
tokens, CLI credentials, the bb key) and send it to allowlisted hosts. See
[`solutions/agent-host`](../../../../solutions/agent-host/README.md).

## Personal instance (`personal`)

- Executor `cli-rpc`, binary `/opt/agent-rpc-cli/bin/agent-rpc-cli`
  (`MODULE.bazel`, `agent_rpc_cli_linux_amd64`) plus its code-mode host
  (`agent_rpc_cli_code_mode_host_linux_amd64`, same release). The CLI enables
  `code_mode_host` by default, and without the file every MCP call fails;
  `process.feature_helpers` keeps the pod from starting without it. Login is
  the CLI's `login --device-auth`; credentials in `/data/cli-config/auth.json`
  on the PVC.
- Channels: `voice` (completions for the voice and the HA agent
  `conversation.assistant`, `effort: low`, pinned session «Колонка»
  ("Speaker")), `app` (app sessions and the pinned session «Алерты»
  ("Alerts")), `telegram` (personal bot with `quote_context`: replying with a
  quote to an alert brings the alert text into the turn; skills `alert` and
  `report`; command menu `/chats`, `/new`, `/cancel`, `/login` and CLI
  commands, see [`solutions/agent-host`](../../../../solutions/agent-host/README.md)).
- MCP: `home` (HA `/api/mcp`), `music` (MA `/mcp/v1`), `infra`
  (mcp-gateway). Flux fills in the HAOS address (`${HAOS_IP}` from
  `flux-app-settings`). HA is exposed whole except the time-writing scripts:
  the wrapper expands partial patterns into an exact list from the server's
  `tools/list`. infra tools are listed by exact name per mcp-gateway group.
- Network: API ingress from mcp-gateway and the node (voice-proxy runs in
  hostNetwork); egress to HAOS `:8123/:8095`, mcp-gateway `:8080`, public 443
  through the egress proxy.
- Agent threads: the built-in MCP `agents` (toolset `agent-threads` on channels `voice`,
  `app` and `telegram`) with client `agent-host-personal`; the plugin allows
  only profile `personal`, so work projects stay out of reach. Voice follows
  two turns. The first turn uses no tools: the assistant only asks. After a
  spoken "да" ("yes") it calls `agent_thread_start` with the project as heard and
  the owner's task; an unclear answer is asked again once. Defaults (Opus, low
  effort) are in `bb.defaults`. Names and the rules every worker gets
  (`prompt_rules`) come from
  [`bb-targets.yaml`](../mcp-gateway/manifests/bb-targets.yaml), which the
  overlay ships from the gateway directory so both services share one file.
  Voice cannot delete a thread.
- Skills are inlined into the prompt and `tool_hints` lists the callable MCP
  tools. When a Home Assistant script becomes part of a common request, add it
  to `tool_hints.servers.home`; unlisted ones still work, one step slower.
- Content (persona, context, prompts, skills) lives only
  in `personal/instance`; each file also needs a key in `kustomization.yaml`
  and a path in `configItems` (`chart/test_chart.py` checks skills). It is
  Russian on purpose: the assistant speaks and
  writes Russian.
- Digest: watch `digest` daily at 20:00 local time, session «Дайджест»
  ("Digest"), channel `news` without MCP servers (only the CLI web search,
  `web_search="live"` in the executor args). One item per run
  (`key: digest-<date and time>`): points in Russian grouped by topic, each with a
  link to its source; the card's `links` stays empty. Topics and their order are
  in the watch prompt. Source notes:
  [`personal/instance/digest-sources.md`](personal/instance/digest-sources.md).

### Personal instance setup

1. `openssl rand -hex 32`: the personal instance API key.
2. OpenBao through `operator-kv`:
   - `secret/k8s/agent-host-personal/api`: `key`;
   - `secret/k8s/agent-host-personal/telegram`: `token`, `owner_id` (personal
     bot token and owner id);
   - `secret/k8s/agent-host-personal/mcp`: `home_token` (new long-lived HA
     token), `music_token` (new MA token), `infra_token` (the value of
     `k8s/home-assistant/mcp-gateway-auth#token`);
   - `secret/k8s/home-assistant/assistant-keys`: `work` (equals
     `agent-host-work/api#key`), `personal` (the key from step 1).
   Then `mise run vault:sync`.
3. `configure.py` with an admin token: role `agent-host-personal-eso` and the
   deny in `k8s-read`/secrets-gateway (as for `work`).
4. Merge. Flux brings up `app-agent-host-personal`; the smoke passes with
   `login required`.
5. Login: `mise run kubectl -- -n agent-host-personal exec -it deploy/agent-host-personal -- agent-host login --config /etc/agent-host/agent.yaml`,
   open the link, enter the code. Check `/health` for `"login": "ok"`.

### Voice, HA and alerts

The `personal` route in `assistant-routes.yaml` and the `personal` entry in
`assistants.yaml` of the `runtime` release point at this instance (decision 75
in `docs/DECISIONS.md`). The personal bot's Telegram poller runs only here.
Flux ordering keeps one poller per token: `app-agent-host-personal` depends on
`app-voice-runtime`, which is ready only after voice-proxy holds host port
8643.

Secrets next to the instance (OpenBao, `operator-kv`, then
`mise run vault:sync`):

- `secret/k8s/home-assistant/assistant-telegram`: `token`, `owner_id`, a copy
  of `secret/k8s/agent-host-personal/telegram` (the alert and report sender);
- `secret/k8s/home-assistant/ha-service-token`: `token`, the HA token of the
  voice loop.

The HA conversation agent entity is `conversation.assistant`; the voice
pipeline and intent scripts use it.

Check after rollout: personal `/health`, the speaker voice in the personal
profile (the answer appears in the pinned «Колонка» session of the app), the
Personal tab, a Telegram bot reply and a quote reply to an alert.

## Rollback

A revert commit in `develop`; emergency path with a pin (`AGENT_HOST_IMAGE`):
[`../flux/README.md`](../flux/README.md#rollback). A failed smoke rolls the release back by itself.
The PVC with `resource-policy: keep` survives both a rollback and deleting the
release.

## Code notes

- `test_chart.py` renders the chart with `helm template` and checks the Flux
  base and overlays file by file; `//solutions/agent-host/crates/agent-host:runner_tests`
  validates `work/instance/agent.yaml`.
- Flux upgrades a release when the chart version, the image or the values
  change, not on every commit (`reconcileStrategy: ChartVersion`). A chart edit
  needs a new `version` and content hash in `chart/Chart.yaml`;
  `test_chart.py` fails without them and prints the hash. The
  `reconcile.fluxcd.io/watch` label makes Flux apply a values change at once.
- A new instance needs an overlay directory next to `work/`, a Flux
  Kustomization with `AGENT_HOST_INSTANCE=<name>`, the name in
  `ISOLATED_AGENT_HOST_INSTANCES` (`openbao/configure.py`), an exclusion in
  `ClusterSecretStore` and a `deny` in secrets-gateway.
