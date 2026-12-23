# quasar-root-kit

An automated kit for getting **root on your own Yandex Stations** (quasar firmware: Lite 2, Midi,
Lite 1; by the mechanics it should also fit the rest of the quasar family, 2023-2026) — on your home
network, on your own devices.

> Use it only on **your own** devices and **your own** network. Getting root is your deliberate
> choice; the author is not responsible for bricks, a lost warranty or an unhappy Alisa.
>
> The idea of the vector (a local proxy + a static DNS record + certs from the eMudhra kit) is not
> ours: see [eQuasar](https://git.gay/iwakura/eQuasar) (the nginx variant). This kit is a
> self-contained alternative with its own Python proxy server, on-the-fly rules, a wizard, root
> protection and OTA blocking.

## What it is

- `station-root.sh` — an interactive menu (the wizard goes to the end: certs → a DNS record on your
  router → the local proxy → root → protection from removal → OTA blocking → status).
- `server.py` — a local transparent HTTPS proxy for `quasar.yandex.net` (port 443): a pass-through to
  the real backend plus targeted response edits by the rules in `rules.json` (changed on the fly, no
  restart).
- `rules.json` — the rules: enabling network ADB (`adbd.remoteActivation=true`) and the update shield
  (`check_updates_mode=block`).
- After root — optionally — **fortress** (a wrapper: `deactivate` → no-op plus a rootkeeper watchdog)
  and **OTA ban** (a no-op in `device_ota_update.sh` plus swapping the signing key `ota_script.pub`
  plus cutting `updatesd` out of `launch.json`): root and the protection survive a reboot and live on
  the speaker itself, the host is no longer needed.

## Requirements

Linux + `python3 openssl dig curl avahi-utils sudo` (Debian/Ubuntu: `sudo apt install python3 openssl
dnsutils curl avahi-utils`). adb is downloaded automatically (platform-tools) if not present nearby.

## Certs

Git has `chain.pem` (the `quasar.yandex.net` leaf + the intermediate); `leaf.key` is needed
separately. On the local host it is kept under
`secrets/local/projects/station/tools/quasar-root-kit/leaf.key` from the repository root, with an
ignored symlink next to the script. A clean checkout does not include the private key. The certs come
from the public [eQuasar](https://git.gay/iwakura/eQuasar) kit (thanks
[bitracker](https://blahaj.digital) & co): eMudhra → a cross-sign from the public root AAA Certificate
Services, already in the speakers' trust store. The leaf is valid until **2029-01-22**; the SAN covers
`quasar.yandex.net/.ru`, `scbh` and others.

`leaf.key` is a **secret**: do not commit it, do not forward it in the open. If Yandex revokes the
kit, the speakers start rejecting TLS (handshake failures in `mitm.log`), and the kit keeps working
only as DNS + proxy, without enabling ADB.

Check locally:

```bash
openssl x509 -in chain.pem -noout -subject -enddate
openssl x509 -in chain.pem -noout -pubkey | openssl sha256
openssl pkey -in leaf.key -pubout | openssl sha256          # the hashes must match
openssl verify -CAfile roots/aaa_root.pem -untrusted chain.pem <(sed -n '1,/END CERT/p' chain.pem)
```

## Quick start

```bash
./station-root.sh            # the menu (Enter = Wizard)
# then the wizard itself: it shows the DNS-record command for YOUR router
# (Keenetic/MikroTik/OpenWrt/pi-hole/dnsmasq — you set it by hand),
# raises the proxy (sudo), asks you to power-cycle the speaker,
# waits for :5555 and gives a root shell; then offers protection and status.
```

Arguments (for scripts): `--run --status --fortress --fortress-off --ota-off --ota-on --backup
--export --shell --router-off --ota-shield --help`. The speaker can be set explicitly:
`COLUMN_IP=<ip> ./station-root.sh --status`.

## How it works (in brief)

1. On the router — a static DNS record `quasar.yandex.net → this PC` (voice/uniproxy untouched).
   Routers differ — the script prints the commands, it does not set them.
2. The speaker's syncd goes to our local proxy; in the reply `/get_sync_info` gets
   `adbd.remoteActivation=true (+network)` appended; maind (AdbSwitcher) runs the stock
   `activate_adb.sh --quasmodrom activate --network`, and the markers in `/data/quasar/` survive a
   reboot.
3. `adb connect <speaker>:5555` — a root shell (adbd in this family starts as root and without auth —
   **do not open the port outward**).
4. Protection: wrappers on the ro-rootfs plus a watchdog in the rw partition `/data` → Yandex can
   neither remove adbd by config nor update the firmware over OTA.
5. Remove the DNS record and shut down the proxy: root and the protection live on the speaker.

## Code notes

- `--fortress`, `--ota-off` and `--status` use the files of
  `projects/station/configs/station-applied/`; `--export` puts them into the archive next to the
  script. A file counts as installed when its sha256 matches.
- Checks on the speaker print a word and the script reads that word: an old `adbd` returns no exit
  status.
- `.orig` files stay in `/system/vendor/quasar` and stay executable, because the applied
  `activate_adb.sh` calls its original.
- `adb push` keeps the mode of the local file, so the mode is set again on the speaker.
- The running keeper is stopped before the new one starts; a shell reads its script while it runs.
- The keeper looks for a listener on port 5555: `adbd` can be alive without one.
- `device_ota_update.sh` is the only entry that installs an update, so a no-op there blocks every
  path. The swapped key and the removed `updatesd` task are extra layers. `launch.json` is
  replaced only if its brackets still balance after the edit.
- On firmware with an unknown layout the script changes nothing and asks for `--backup`.

## Security

- The proxy sees syncd traffic (including the speaker's OAuth token) in `mitm.log` — **do not publish
  the logs**.
- `leaf.key` is a secret key: do not post it, do not commit it.
- adbd (`:5555`) gives root with no password to everyone on the LAN — a home network or a VLAN, not a
  public Wi-Fi.
- A full button reset wipes `/data` (the markers, the watchdog) — root is removed; repeat from the
  start.
- Yandex cannot deliver OTA updates while the ban is on: it is removed with `--ota-on` (first
  `--fortress-off`).

## Limits

Verified on live speakers: **Lite 2** (plum), **Midi** (cucumber/yandexmidi). For the rest of the
quasar family (Mini 1/2/3/Pro, Max, Station 2/3…) the mechanics are the same, but the layout was not
checked: the script warns and collects `--backup` (a recon archive) — send it to issues for a check.

AS IS. No warranty.
