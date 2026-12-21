# Proxmox Wi-Fi uplink that keeps L2

The RTL8821CE Wi-Fi card stays on Proxmox and runs in 4-address/WDS client
mode. `vmbr0` keeps the management IPv4/MAC and the virtual NICs of both VMs,
so HAOS, K3s and application endpoint addresses do not change. No NAT, PCI
passthrough or internal routed network is needed. IPv6 link-local and
multicast stay in the LAN.

This does not work on any Wi-Fi: both the driver and the AP must pass
4-address frames. After a router, firmware or driver change, test from a
separate network namespace with a different MAC: DHCP, gateway ping and IPv6
multicast. A plain ping of the Proxmox host proves nothing about VM traffic.

## Uplink policy

`home-uplink.service` manages only the two physical bridge ports:

- `auto`: Ethernet with carrier wins; without carrier, Wi-Fi is used.
- The other uplink is detached before one is attached.
- Guest tap interfaces are left alone.
- Ethernet stays UP outside the bridge so a plugged cable is noticed.
- Wi-Fi powersave is off; wpa_supplicant gets `-b vmbr0` for EAPOL.
- `bridge-ports none` leaves the choice to the service; the bridge MAC is
  pinned and multicast snooping is off for discovery.

Never add Ethernet and Wi-Fi to the bridge by hand at the same time: that is
two paths into one LAN and makes a loop without an STP setup.

## Install

Run on PVE only after a separate canary WDS check passed, with Ethernet and a
local console available for rollback. Do not move the card into a VM in
parallel. Needs `python3`, `iw`, `wpasupplicant` and the adapter firmware.

The private wpa_supplicant profile (0600) holds SSID/PSK and stays out of Git:

```bash
sudo python3 install.py --profile /root/private/wifi.conf \
  --bridge vmbr0 --wired nic0 --wifi wlp4s0
```

The installer saves the previous config to a root-only timestamped directory,
pins the bridge's current MAC/IPv4, installs the daemon, the systemd units and
the profile. It neither creates the profile nor prints credentials. Prepare a
timed rollback to Ethernet before the first live switch.

Disaster restore needs the profile; on PVE it is
`/etc/wpa_supplicant/wpa_supplicant-wlp4s0.conf`.

## Diagnostics and acceptance

```bash
systemctl status home-uplink wpa_supplicant@wlp4s0
journalctl -u home-uplink -n 20
cat /sys/class/net/nic0/carrier
readlink /sys/class/net/wlp4s0/master
wpa_cli -i wlp4s0 status | grep '^wpa_state='
```

On Wi-Fi: Ethernet carrier 0, Wi-Fi master `vmbr0`, `wpa_state=COMPLETED`.
Do not publish the full wireless status, it contains SSID and MAC. A temporary
mode goes in root-only `/run/home-uplink.mode` (`wifi`, `ethernet` or
`auto`); once the file is gone and after reboot, `MODE` from
`/etc/default/home-uplink` applies (normally `auto`).

Acceptance: SSH/PVE access, HA/MA/Grafana, K3s acceptance through the tunnel,
HTTPS names, HAOS to STT/TTS/voice-proxy, IPv6 multicast and a direct read of a
Matter device. Then pull the Ethernet cable and test a reboot. Switching
uplinks drops the link briefly; it is not link aggregation.

## Recovery

If Wi-Fi fails, plug in Ethernet: the auto policy picks it by carrier and the
host and VMs keep their addresses. After a manual force-wifi, first delete
`/run/home-uplink.mode` from the console. Full rollback from the console: stop
and disable `home-uplink`, stop the Wi-Fi supplicant, detach Wi-Fi, attach
Ethernet to `vmbr0` and restore the saved `/etc/network/interfaces`. The
daemon does not take the bridge apart when it stops.

## Traps

- The K3s guest netplan keeps the MAC match and `set-name: eth0`. Without them
  Linux returns a predictable NIC name, while node-ip, flannel-iface and the
  firewall expect `eth0`.
- After a reboot the station's Sendspin is not found over IPv4 mDNS through
  the AP. The MA Sendspin provider has the station address under **Manual IP
  addresses for discovery** (example `192.0.2.13`). Restore that setting when
  rebuilding MA.
