# Agent node on Proxmox (CT 104)

An unprivileged Debian 13 LXC for agent programs. What runs in it:
[`projects/home/node`](../../node/README.md). Examples use `192.0.2.0/24`; real
addresses and the MAC belong in `secrets/NETWORK.md`.

| File | Purpose |
|---|---|
| `create-lxc.sh` | creates CT 104 (6 cores with `cpuunits` 50, 8 GiB, 2 GiB swap, 64 GB, `nesting=1` only, `order=4`) and runs `harden.sh` in it; `--dry-run` prints `pct create`; leaves an existing CT alone |
| `harden.sh` | packages, no sshd and no postfix, locked root password, `nftables.service` masked; fails when a port outside loopback is open; safe to repeat |

```bash
ssh root@192.0.2.26 'mkdir -p /root/node-setup'
scp -r projects/home/proxmox/node projects/home/proxmox/versions.sh \
  root@192.0.2.26:/root/node-setup/
ssh root@192.0.2.26 '/root/node-setup/node/create-lxc.sh \
  --ip 192.0.2.31 --gateway 192.0.2.1 --dns 192.0.2.1 --mac 02:00:00:00:00:31'
```

- The only way in is `pct exec` or `pct enter` on the Proxmox host.
- `nftables.service` is masked because its default file starts with
  `flush ruleset`. The default-deny rules come from the node bundle
  (`node-firewall.service`), so there is no firewall before it is installed and
  after it is removed.
- Do not add CT 104 to the `nightly` vzdump job: a dump would copy the guard key
  and the provider tokens. Recover by creating the CT again and enrolling it as
  a new node.
- The container shares the kernel with the VPN and K3s guests. That is accepted
  for the owner's own repositories; unknown code needs a VM.
