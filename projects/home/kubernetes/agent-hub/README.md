# agent-hub relay (home deployment)

K3s deployment of
[`hub-relay`](../../../../solutions/agent-hub/crates/hub-relay/README.md) in its
own namespace. The protocol and the trust model are in the
[solution README](../../../../solutions/agent-hub/README.md).

**Switched off.** `Kustomization/app-agent-hub` in `../flux/cluster/apps.yaml` has
`suspend: true`. The namespace, ports, alerts and policies are all in its path, so
Flux creates none of them until that value is `false`. CI already publishes the
image.

```text
Deployment hub-relay        1 replica, Recreate (one SQLite writer)
PVC hub-relay-data          node registry, local-retain, never pruned
Service hub-relay           NodePort: guards 7443, clients 7444, source addresses kept
Service hub-relay-http      ClusterIP 8080: health and metrics
Secret hub-relay            ESO, two OpenBao paths
NetworkPolicy default-deny  whole namespace
NetworkPolicy hub-relay     in: LAN to the two ports, Prometheus and kubelet to 8080
                            out: phone-push and cluster DNS
NetworkPolicy phone-push-from-hub-relay   in home-assistant, admits the relay
```

It runs in K3s and not in an own container on Proxmox: the design already treats
root on the relay host as hostile, so another host would add a second way to
deploy and no confidentiality.

## Private values

| Where | Key | Content |
|---|---|---|
| `secret/k8s/agent-hub/relay-key` | `private_key_pem` | P-256 key, PKCS#8 PEM. A thief can stop the service and see metadata, but cannot open a node |
| `secret/k8s/agent-hub/relay-push` | `token` | random bearer for `POST /v1/push/agent-signal` of phone-push. Do not reuse the shared service token: it also opens the scheduler |
| `secret/k8s/flux-system/app-settings` | `HUB_GUARD_NODE_PORT` | NodePort for guards, for example `30143` |
| `secret/k8s/flux-system/app-settings` | `HUB_CLIENT_NODE_PORT` | NodePort for clients, for example `30144` |

Write them as in [`docs/SECRETS.md`](../../../../docs/SECRETS.md). Create the key in
a `0600` temporary file with the command from the relay README and delete the file.

## Switch on

1. Write the four values above.
2. Make the GHCR package `hub-relay` public; the first publication creates it
   private and only the owner can change that, in the web UI.
3. Add the image objects to `../flux/image-automation/policies/images.yaml` in a
   PR. They are left out until now because they stay not ready while the package
   is private. After the merge `ImagePolicy/hub-relay` must show a tag.

   ```yaml
   ---
   apiVersion: image.toolkit.fluxcd.io/v1
   kind: ImageRepository
   metadata:
     name: hub-relay
     namespace: flux-system
     labels:
       proflyder.dev/image-set: home-apps
   spec:
     image: ghcr.io/proflyder/hub-relay
     interval: 10m
     timeout: 1m
   ---
   apiVersion: image.toolkit.fluxcd.io/v1
   kind: ImagePolicy
   metadata:
     name: hub-relay
     namespace: flux-system
   spec:
     imageRepositoryRef:
       name: hub-relay
     filterTags:
       pattern: '^1\.0\.[0-9]+$'
     policy:
       semver:
         range: '>=1.0.0 <1.1.0'
     digestReflectionPolicy: Always
     interval: 10m
   ```

4. Add `HUB_RELAY_IMAGE` with its setter marker to `deploy/home-apps`
   ([`../flux/README.md`](../flux/README.md), "Setter markers").
5. Install the host firewall (next section).
6. In one PR set `suspend: false` and move the relay from `ignore_workloads` to
   `services` in `../mcp-gateway/manifests/catalog.yaml`. While it is off, a
   `services` entry would show it as broken in the cluster report.
7. Check:

```bash
mise run kubectl -- -n flux-system get kustomization app-agent-hub
mise run kubectl -- -n agent-hub get pods,svc,externalsecret
mise run kubectl -- -n agent-hub exec deploy/hub-relay -- /usr/local/bin/hub-relay key show
```

`suspend: true` later only stops Flux; the pod keeps running. To take the service
out, merge `suspend: true` and then delete the objects. The registry and the
namespace stay:

```bash
mise run kubectl -- -n agent-hub delete deployment/hub-relay \
  service/hub-relay service/hub-relay-http \
  servicemonitor/hub-relay prometheusrule/hub-relay
```

## Host firewall

`firewall/` drops connections to both NodePorts from outside the LAN before
kube-proxy rewrites them, IPv6 included. The NetworkPolicy has the same limit; the
host rule still holds if the policy controller is down. VPN clients arrive with
the LAN address of CT 102. Copy the directory to the K3s node and run there:

```bash
sudo ./apply.sh --lan-cidr 192.0.2.0/24 --guard-port 30143 --client-port 30144
```

The unit `home-agent-hub-firewall` loads the rules before K3s at boot. Remove:
disable the unit and run `nft delete table inet home_agent_hub`.

## Administration

```bash
mise run kubectl -- -n agent-hub exec deploy/hub-relay -- /usr/local/bin/hub-relay node list
mise run kubectl -- -n agent-hub exec deploy/hub-relay -- /usr/local/bin/hub-relay token create
mise run kubectl -- -n agent-hub exec deploy/hub-relay -- /usr/local/bin/hub-relay node remove <node-id>
mise run kubectl -- -n agent-hub logs deploy/hub-relay
```

`token create` prints a secret that admits one node within 10 minutes. Run it in
your own terminal, not through an agent.

A new image restarts the pod: tunnels and open connections break, and guards
dial again. Rollback: [`../flux/README.md`](../flux/README.md), "Rollback".

## Alerts

| Alert | Severity | Meaning |
|---|---|---|
| `HubRelayDown` | warning | no metrics for 5 minutes |
| `HubRelayTunnelsReplaced` | warning | more than 8 replaced tunnels in 10 minutes, for 5 minutes |
| `HubRelayVersionMismatch` | warning | a guard and the relay have no common version |
| `HubNodeOffline` | info | a registered node has had no tunnel for 30 minutes; not sent to the chat |

**Copied tunnel key.** Two machines with one key push each other out every 15 to
30 seconds. Find the node identifier in the log, run `node remove`, delete the
tunnel key on the real node and join it again with a new token. Treat the node as
compromised until you know how the key left it.

## Rebuild

The nightly vzdump of VM 101 contains the registry. It is not in the offsite
backup, because losing it costs one command per node.

- **Registry lost**: the relay starts with an empty one. Run `token create` for
  each node and join it again. Clients need nothing.
- **Relay key lost or exposed**: write a new key to
  `secret/k8s/agent-hub/relay-key`, then run the commands below. Give the new
  digest to the guard on every node; a guard refuses the relay until then.
  Clients need nothing.
- **Push token exposed**: write a new one to `secret/k8s/agent-hub/relay-push`,
  refresh the Secret and restart both the relay and phone-push.

```bash
mise run kubectl -- -n agent-hub annotate externalsecret/hub-relay \
  force-sync="$(date +%s)" --overwrite
mise run kubectl -- -n agent-hub rollout restart deploy/hub-relay
mise run kubectl -- -n agent-hub exec deploy/hub-relay -- /usr/local/bin/hub-relay key show
```

Check the `refreshTime` of the ExternalSecret before the restart: the relay reads
its files only at start.

## Proposal: VPN peers that reach only the hub

Not applied. Every WireGuard peer on CT 102 can now reach the whole LAN. A laptop
or a remote node needs only the two hub ports. `vpn/hub-peers.sh` prints nftables
rules for that:

- Peers whose public key is in `/etc/wireguard/full-access.keys` keep the LAN. The
  owner's phone needs this for the Home app.
- Every other peer reaches the two ports on the K3s node and nothing else,
  including DNS and CT 102 itself. A new device is therefore restricted until
  someone adds its key.
- Without the key file, or if no current peer matches it, the script changes
  nothing.

The rules are a separate table that only drops packets, so the main ruleset in
`install-ocserv.sh` stays as it is. ocserv users are not affected.

To try it, copy the script to CT 102 as `/usr/local/sbin/hub-peers`, write the key
file and look at the output without `--apply`. To keep it, add a drop-in for
`wg-peer-sync.service`, which runs every 30 seconds:

```ini
[Service]
ExecStartPost=/usr/local/sbin/hub-peers --relay 192.0.2.27 --ports 30143,30144 --apply
```

Known gaps: after a restart of `nftables` the table is missing until the next run,
at most about 30 seconds, and an address that moves from a full peer to a new one
keeps full access for the moment between the peer update and this script. Restart
units on CT 102 through `systemd-run`, as its README says. Remove: delete the
drop-in and run `nft delete table inet vpn_hub`.

## Notes on the manifests

- Behind the VPN all clients share the address of CT 102, so they also share the
  per-address limits of the relay.
- `phone-push-from-hub-relay` is here and not with phone-push, so the switch
  covers it too.
- The unit `hub-relay` in `platform/ci/units.mjs` is separate from `agent-hub`.
  Otherwise each change of the guard would publish a relay image and break the
  tunnels.

## Tests

```bash
mise run test agent-hub-deploy
```
