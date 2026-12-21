# Station network loss diagnostics

`station-network-diagnostic.sh` (`/data/quasar/station-network-diagnostic.sh`
on the speaker) only reads state. It does not touch Wi-Fi profiles, radio, DHCP,
Bluetooth or Pulsar, installs no startup hook and never reboots.

```sh
DIAG_MAX_SAMPLES=2 DIAG_INTERVAL=1 /data/quasar/station-network-diagnostic.sh run
/data/quasar/station-network-diagnostic.sh start
/data/quasar/station-network-diagnostic.sh stop
```

Defaults: 120 samples every 5 s; root via `DIAG_ROOT`. Each boot gets
`/data/quasar/network-diag/<boot-id>/` (dir 0700, files 0600). The logs expose
the LAN: keep them out of Git, in the private project folder.

Kernel log and syslog live in `/tmp` and are lost on power-off. To catch a
failure after a reboot, start collection after boot too, with a temporary hook
in the existing rootkeeper: save the original rootkeeper, test the hook on the
current boot, arrange for someone to be at the power plug, and afterwards remove
the hook and arming flag and restore the original, checking its hash.

## Known so far

- Symptom: the speaker stops answering ARP/IPv4/IPv6/ADB/SSH/ESPHome while the
  router still lists it online; BLE provisioning times out; a cold power cycle
  fixes it. A controlled warm reboot did not reproduce it, so it does not
  happen on every reboot.
- Wi-Fi and BT are an Amlogic W1 (`vlsicomm`/`aml_sdio`, `sdio_bt`) on a shared
  SDIO bus. Hypothesis: SDIO state after a warm reboot.
- Do not change the driver, disable protection or roll back Pulsar on the
  hypothesis alone. Open item in `docs/PENDING.md`.
