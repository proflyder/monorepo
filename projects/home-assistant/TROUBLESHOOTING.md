# Troubleshooting: home server and station

Network: PVE Wi-Fi 4addr/WDS with Ethernet fallback
(`../home/proxmox/wifi-uplink/README.md`). Facts: `../../docs/STATE.md`.

## Wi-Fi on PVE

```bash
systemctl status home-uplink wpa_supplicant@wlp4s0
journalctl -u home-uplink -n 50
cat /sys/class/net/nic0/carrier
ip -br addr
bridge link
```

- `vmbr0` must have exactly one physical uplink: `nic0` or `wlp4s0`. Both at
  once make a loop.
- `wlp4s0` runs in 4addr mode; without AP and driver support the VMs lose L2.
- After a reboot, check VMs `.27`/`.28` and HA/MA/Grafana.

## `rtw88_8821ce: failed to send h2c command`

Usually firmware, regulatory or power save:

```bash
dmesg | grep -Ei 'rtw|8821|firmware'
iw dev wlp4s0 link
iw dev wlp4s0 set power_save off
```

Do not reinstall PVE; check the profile, AP and channel first.

## Secure Boot / DKMS

```bash
mokutil --sb-state
dkms status
```

The Wi-Fi module must be signed with the MOK. Never delete
`/var/lib/shim-signed/mok/`. After a kernel update:

```bash
sudo dkms autoinstall
sudo update-initramfs -u
```

## HA, MA or Grafana do not open

```bash
curl -fsS -o /dev/null -w 'HA %{http_code}\n' http://192.0.2.28:8123/
curl -fsS -o /dev/null -w 'MA %{http_code}\n' http://192.0.2.28:8095/
curl -fsS -o /dev/null -w 'Grafana %{http_code}\n' \
  http://192.0.2.27:30300/api/health
```

- HAOS VM running? `qm status 100` on PVE.
- K3s VM running? `qm status 101`; `mise run kubectl -- get pods -A`.
- HTTPS ingress: `curl -k --resolve ha.home.example.com:443:<K3S_IP>` and
  `mise run kubectl -- -n traefik get ingressroute,certificate`.
- `.27:8123` is closed; HA is `.28:8123`.

## Voice, Whisper, Piper

```bash
mise run kubectl -- -n home-assistant get pods
ssh -F ~/.ssh/home-lab/config k3s
curl -fsS http://127.0.0.1:10305/
curl -fsS http://127.0.0.1:10200/
curl -fsS http://127.0.0.1:8643/v1/models
```

The first two `curl` calls hit Wyoming. Check the HA pipeline, `stt.onnx_asr`,
`tts.piper` and the voice `ru_puriso2-medium`. Voice proxy `8643` accepts only
HAOS and K3s.

## The speaker answers the wake word in red but is not connected to HA

Two cases: the HA agent `conversation.assistant` is unavailable (check
voice-proxy and agent-host), or the `assist_satellite` itself is unavailable.
For the second, check the station IP, ESPHome 6053 and ADB/SSH from the Mac and
the VM. An "online" entry in the router does not prove the station answers on
the LAN.

Without network, the backup BLE gateway opens with three short mute presses
or a 5 s hold **on a station that is already on**
(`../station/ble-gateway/README.md`). Do not factory reset.

If ARP and every LAN service are silent and BLE provisioning times out, cut
power for 20 to 30 s, power on without pressing buttons, wait for HA and
Sendspin, test wake and answer. Do not roll Pulsar back; diagnostics:
`../station/scripts/NETWORK-DIAGNOSTIC.md`.

## Slow boot or no Ethernet

`systemd-networkd-wait-online` must not block boot on Wi-Fi. If boot is slow,
check `home-uplink`, `wpa_supplicant@wlp4s0` and `nic0` carrier. Ethernet is
optional but stays the fallback.

## Rollback

- Wi-Fi uplink: stop `home-uplink`, put Ethernet back into `vmbr0`.
- HA/K3s: `../../docs/REBUILD.md`; never start a second writer.

## Never

- Bridge Ethernet and Wi-Fi at the same time.
- Change the AP or driver without a test from a separate MAC (DHCP, IPv6).
- Reinstall PVE after losing Wi-Fi; use the console and the profile first.
- Publish SSID, PSK or keys.
