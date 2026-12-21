#!/bin/bash
set -u
BASE="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
Y="$(dirname "$BASE")"
ADB="$Y/tools/platform-tools/adb"
LOG="$BASE/mitm.log"
RULES="$BASE/rules.json"
LASTF="$BASE/.last_column_ip"
ROUTER="${ROUTER:-$(ip route 2>/dev/null | awk '/^default/ {print $3; exit}')}"
[ -n "$ROUTER" ] || ROUTER="192.168.1.1"
COLUMN_IP="${COLUMN_IP:-}"
QUASAR_HOST="quasar.yandex.net"
ADB_PORT=5555
MODE="run"; for a in "$@"; do case "$a" in
  --run)     MODE=run ;;
  -h|--help) MODE=help ;;
  --status)  MODE=status ;;
  --shell)   MODE=shell ;;
  --backup)  MODE=backup ;;
  --export)  MODE=export ;;
  --fortress) MODE=fortress ;;
  --fortress-off) MODE=fortressoff ;;
  --ota-off) MODE=otaoff ;;
  --ota-on)  MODE=otaon ;;
  --router-off) MODE=routeroff ;;
  --ota-shield) MODE=otashield ;;
esac; done

INTERACTIVE=0
[ -t 0 ] && INTERACTIVE=1

if [ "$MODE" = help ]; then
  cat <<EOF
station-root.sh: root Yandex stations over quasar
Verified live: Lite 2 (plum) and Midi (cucumber/yandexmidi). Pilot: Mini 3 Pro (Amlogic, see --backup/--export).
CERTS INCLUDED: chain.pem + leaf.key sit next to the script (README.md, "Certs").
Vector: a local transparent HTTPS proxy for syncd with a valid quasar.yandex.net cert chain

COMMANDS:
  bash $0                NO arguments in a terminal = INTERACTIVE MENU (Enter = WIZARD)
  bash $0 --run          WIZARD (in a terminal): runs to the end: certs -> DNS guide (waits
                         while you add the record: Enter to recheck, q to quit) -> proxy ->
                         ROOT -> offers fortress + OTA block -> status -> reminder to
                         remove the DNS record from the router. Without a tty (--run from a
                         script) it behaves as before: prints the guide and exits (exit 1), no interaction.
  bash $0 --status       show the state of every toggle on the speaker
  bash $0 --fortress     enable adbd self-protection: deactivate -> no-op + keeper in /data
  bash $0 --fortress-off disable adbd self-protection (restore Yandex behaviour)
  bash $0 --ota-off      enable the FIRMWARE BLOCK: Yandex can no longer update the speaker
  bash $0 --ota-on       disable the block (restore stock OTA updates)
  bash $0 --backup       backup/recon of the speaker: quasar.cfg, adb_options.inc, mtd, env, ps, dmesg...
                         (for unfamiliar firmware: a tar.gz archive, send it to the lab owner)
  bash $0 --export       portable tar.gz of the lab (certs+script+server+adb+README),
                         to check on another PC)
  bash $0 --shell        right after root: an interactive root shell
  bash $0 --router-off   guide: how to remove the DNS record on your own router
  bash $0 --ota-shield   guide: OTA SHIELD ON THE ROUTER, protection from a fix firmware BEFORE root
                         (cut OTA delivery: quasar.s3.yandex.net + *.svc.cdn.yandex.net;
                         voice/sync untouched; no lab/proxy needed)

ORDER FOR A NEW SPEAKER (steps 0-8; wizard = menu item 1 / --run in a terminal):
  0) --ota-shield: shield ON THE ROUTER even BEFORE root (protects from a fix firmware, no lab needed)
  1) DNS record quasar.yandex.net -> <this PC> on your router (the wizard prints commands
     for Keenetic/MikroTik/OpenWrt/pi-hole/dnsmasq and WAITS: Enter to recheck, q to quit)
  2) the wizard brings up the :443 proxy (sudo)             -
  3) power-cycle the speaker (the wizard waits for :5555)   - the wizard does all of this
  4) adb -> uid=0 => ROOT                                   -      bash $0 --run
  5) fortress (deactivate -> no-op + keeper)                - the wizard offers it right after root
  6) --ota-off: block OTA (the strongest layer)             - (default YES)
  7) --status: check everything is in place                - the wizard shows it
  8) remove the DNS record from the router: root and protection now live ON THE SPEAKER; the
     wizard reminds you of the commands. The OTA shield (step 0) can stay, it does no harm

PROTECTION FROM A FIX FIRMWARE (if the speaker sat powered off / was reset to factory):
  Layers: 1) --ota-shield (router, before root, always)  2) proxy shield rules.json
  check_updates_mode=block: only traffic THROUGH us (updatesd can reach
  direct IPs past it)  3) --ota-off (after root, MAIN, THREE sublayers: no-op in
  device_ota_update.sh + swapped signing key ota_script.pub + updatesd cut
  out of launch.json, so the updater does not even start).
  Correct order: root WHILE the vector is alive (now) -> --ota-off -> after that the router shield
  is just an optional belt.

PLATFORMS:
  * VERIFIED LIVE: plum (Lite 2) and cucumber/yandexmidi (Midi, YNDX-00054).
    quasar's shared mechanism: activate_adb.sh + adb_options.inc (markers
    /data/quasar/activate_adb_*), adbd section of quasar.cfg (quasmodrom
    activate/deactivate/--network), the remoteActivation switch in maind,
    onboot->check->adbd. Midi detail: the OTA entry is apply_packed_ota from
    device_ota_update.sh (no fw_setenv boot_to_recovery); the wrapper -> no-op
    covers it too.
  * CHECKED AGAINST A DISASSEMBLED FIRMWARE: yandexmicro (Lite 1), the same mechanism.
  * OTHERS (Mini 3 Pro, Max and so on): the same vector runs, but the layout
    (partitions, ENV) was not verified: Amlogic + Secure Boot, u-boot ENV under an
    allowlist (only indication_brightness/silent); the boot_to_recovery switch
    may be absent, the device_ota_update.sh -> no-op wrapper stays the main
    protection; after root send recon (--backup).
  * the script warns and refuses by itself if a file is not where expected; then send the --backup archive.

FIRST RUN: WHAT IT ASKS:
  step 3: if it does not see the speaker in mDNS, set its IP by hand:
         COLUMN_IP=<ip> ROUTER=<router ip> bash $0
         (avahi-browse from the avahi-utils package; the speaker IP is in the router web UI)
  step 4: if there is no DNS record quasar.yandex.net -> this PC, it prints the commands
         for Keenetic/MikroTik/OpenWrt/pi-hole/dnsmasq. In a terminal the wizard waits:
         add the record and press Enter (it rechecks itself); without a tty, run it again.
  step 5: it asks for the sudo password (bringing up the HTTPS proxy on :443).
  step 7: it asks you to POWER-CYCLE the speaker and waits for :5555 to open.
         Success = the line "## ROOT: uid=0(root) ##".

AFTER ROOT:
  the wizard (--run in a terminal) offers fortress + --ota-off right after root
  (default YES) and shows --status. The same by hand:
  bash $0 --fortress && bash $0 --ota-off   # root becomes self-healing:
                                             # you can drop the proxy and remove the DNS record
  bash $0 --status                          # check everything is in place
  bash $0 --router-off                      # breakdown + commands to clean up the DNS record

HOW IT WORKS (until you turn it off):
    DNS($ROUTER): $QUASAR_HOST -> <this PC>  =>  the speaker's syncd reaches our proxy,
    we add to /get_sync_info: adbd.remoteActivation=true (+network=true),
    maind (AdbSwitcher) runs activate_adb.sh --quasmodrom activate --network,
    the marker /data/quasar/activate_adb_quasmodrom + adbd on :5555 survive a reboot.
    Recommended package: --fortress (adbd cannot be removed by config) + --ota-off
    (no update arrives) => root is immortal without the proxy and without the DNS record.

SECURITY:
    * the proxy sees the speaker's OAuth token in the logs (mitm.log); do not expose it.
    * A spoofed DNS + cert for *.yandex.net is only for YOUR speaker in YOUR network.
    * A full button reset wipes /data (markers, keeper) => root is gone,
      the whole path repeats (DNS record -> proxy -> reboot -> fortress).
EOF
  exit 0
fi

C_G="\033[1;32m"; C_R="\033[1;31m"; C_Y="\033[1;33m"; C_B="\033[1;36m"; C_0="\033[0m"
C_M="\033[1;35m"; C_DIM="\033[2m"; C_W="\033[1;37m"
ok()   { echo -e "  ${C_G}[OK]${C_0} $*"; }
bad()  { echo -e "  ${C_R}[NO]${C_0} $*"; }
info() { echo -e "  ${C_B}[..]${C_0} $*"; }
step() { echo -e "\n${C_B}=== ${*} ===${C_0}"; }
is_tested() {
  case "${1:-}" in
    plum|yandexmidi|cucumber) return 0 ;;
    *) return 1 ;;
  esac
}
plat_name() {
  case "$1" in
    plum)               echo "Lite 2 (YNDX-00026)" ;;
    cucumber|yandexmidi) echo "Midi (YNDX-00054)" ;;
    yandexmicro)       echo "Lite 1" ;;
    yandexmini)        echo "Mini 1" ;;
    yandexmini_2)     echo "Mini 2" ;;
    yandexstation)     echo "Station 1" ;;
    yandexstation_2)  echo "Station 2/Max" ;;
    "")                echo "?" ;;
    *)                 echo "? ($1)" ;;
  esac
}

if [ $# -eq 0 ]; then
  if [ ! -t 0 ]; then echo "no arguments and stdin is not a terminal: use flags (see --help)"; exit 1; fi
  while :; do
    echo -e "\n${C_M}===============================================${C_0}"
    echo -e "${C_M}   🔊 Yandex stations: root lab (quasar)${C_0}"
    echo -e "${C_M}   ${C_DIM}verified live: Lite 2 . Midi   |   pilot: Mini 3 Pro${C_0}"
    echo -e "${C_M}===============================================${C_0}"
    echo -e "   ${C_DIM}-- MAIN PATH (new here: start from here) ------${C_0}"
    echo -e "   ${C_W}1)${C_0} ${C_G}WIZARD: root the speaker step by step${C_0}"
    echo -e "      ${C_G}RECOMMENDED, runs to the end:${C_0} ${C_DIM}DNS record -> proxy -> root -> fortress -> OTA block -> status -> clean up DNS${C_0}"
    echo -e "   ${C_W}2)${C_0} ${C_B}Status${C_0} of the speaker and every toggle ${C_DIM}(quick view)${C_0}"
    echo -e "   ${C_DIM}-- ROOT PROTECTION ---------------------------${C_0}"
    echo -e "   ${C_W}3)${C_0} ${C_Y}Fortress adbd${C_0}: protect root from being turned off ${C_DIM}(on/off)${C_0}"
    echo -e "   ${C_W}4)${C_0} ${C_Y}OTA block${C_0}: Yandex cannot update the speaker ${C_DIM}(on/off)${C_0}"
    echo -e "   ${C_W}5)${C_0} ${C_Y}OTA SHIELD on the router${C_0} ${C_DIM}(protection from a fix firmware BEFORE root, no lab needed)${C_0}"
    echo -e "   ${C_DIM}-- UTILITIES ---------------------------------${C_0}"
    echo -e "   ${C_W}6)${C_0} Backup/recon of the speaker ${C_DIM}(recon: send unfamiliar firmware to the owner)${C_0}"
    echo -e "   ${C_W}7)${C_0} Root shell on the speaker ${C_DIM}(interactive)${C_0}"
    echo -e "   ${C_W}8)${C_0} Guide: remove the DNS record on your own router ${C_DIM}(Keenetic/MikroTik/OpenWrt...)${C_0}"
    echo -e "   ${C_DIM}-- OTHER -------------------------------------${C_0}"
    echo -e "   ${C_W}9)${C_0} ${C_DIM}Help: every command, how it works, security${C_0}"
    echo -e "   ${C_W}10)${C_0} ${C_M}Build a portable package${C_0} ${C_DIM}(tar.gz, a lab for another PC)${C_0}"
    echo -e "   ${C_W}q)${C_0} Quit"
    echo -en "\n${C_B}Choice (Enter = 1 WIZARD / digit/q):${C_0} "
    read -r ch || exit 0
    case "$ch" in
      ""|1) echo; bash "$0" --run ;;
      2) echo; bash "$0" --status ;;
      3) echo; read -rp "   Fortress: [1] enable / [2] disable / anything else = cancel: " f
         [ "$f" = 1 ] && { echo; bash "$0" --fortress; }
         [ "$f" = 2 ] && { echo; bash "$0" --fortress-off; } ;;
      4) echo; read -rp "   OTA block: [1] enable / [2] disable / anything else = cancel: " f
         [ "$f" = 1 ] && { echo; bash "$0" --ota-off; }
         [ "$f" = 2 ] && { echo; bash "$0" --ota-on; } ;;
      5) echo; bash "$0" --ota-shield ;;
      6) echo; bash "$0" --backup ;;
      7) echo; bash "$0" --shell ;;
      8) echo; bash "$0" --router-off ;;
      9) echo; bash "$0" --help ;;
      10) echo; bash "$0" --export ;;
      q|Q) exit 0 ;;
      *) echo "  ...no such item"; continue ;;
    esac
    echo
    read -rp "Enter to go back to the menu (q to quit): " e || exit 0
    [ "$e" = "q" ] && exit 0
  done
fi

if [ "$MODE" = run ] && [ "$INTERACTIVE" = 1 ]; then
  echo -e "${C_G}WIZARD${C_0}: running to the end: DNS record -> proxy -> ROOT -> fortress -> OTA block -> status -> clean up DNS."
  echo "  I prompt what to do at each step; Ctrl+C to abort."
fi

step "1/7 Tools"
miss=()
for t in python3 openssl dig curl timeout; do command -v "$t" >/dev/null || miss+=("$t"); done
[ ${#miss[@]} -gt 0 ] && { bad "missing: ${miss[*]}: install them from the distro packages"; exit 1; }
command -v avahi-browse >/dev/null || info "no avahi-browse (package avahi-utils): set the speaker by hand: COLUMN_IP=<ip> bash $0"
if [ ! -x "$ADB" ]; then
  info "no adb: downloading platform-tools..."
  mkdir -p "$Y/tools" && cd "$Y/tools"
  curl -sSLo pt.zip https://dl.google.com/android/repository/platform-tools-latest-linux.zip || { bad "adb did not download"; exit 1; }
  7z x -y pt.zip >/dev/null 2>&1 || unzip -o pt.zip >/dev/null 2>&1 || { bad "no 7z/unzip to extract"; exit 1; }
  rm -f pt.zip; [ -x "$ADB" ] || { bad "adb still did not appear"; exit 1; }
fi
ok "python3, openssl, dig, curl, adb ($("$ADB" version 2>/dev/null | head -1 | awk '{print $NF}'))"

if [ "$MODE" = run ]; then
step "2/7 Certs and chain (leaf quasar.yandex.net, cross-signed by AAA Certificate Services)"
for f in chain.pem leaf.key; do
  [ -s "$BASE/$f" ] || { bad "no $BASE/$f: the certs are included next to the script (README.md)"; exit 1; }
done
k1=$(openssl x509 -in <(sed -n '1,/^-----END CERTIFICATE-----$/p' "$BASE/chain.pem") -noout -pubkey 2>/dev/null | openssl sha256 | awk '{print $NF}')
k2=$(openssl pkey -in "$BASE/leaf.key" -pubout 2>/dev/null | openssl sha256 | awk '{print $NF}')
[ "$k1" = "$k2" ] || { bad "chain.pem does NOT match leaf.key"; exit 1; }
if [ -s "$Y/roots/aaa_root.pem" ]; then
  openssl verify -CAfile "$Y/roots/aaa_root.pem" -untrusted "$BASE/chain.pem" \
    <(sed -n '1,/^-----END CERTIFICATE-----$/p' "$BASE/chain.pem") >/dev/null 2>&1 \
    && ok "chain to AAA Certificate Services is valid" \
    || bad "chain to AAA does not verify (the speaker may still accept it)"
else
  info "no roots/aaa_root.pem for an offline chain check: skipping (not required)"
fi
openssl x509 -in <(sed -n '1,/^-----END CERTIFICATE-----$/p' "$BASE/chain.pem") -noout -checkend 86400 >/dev/null 2>&1 \
  || bad "leaf EXPIRED: reissue your cert (see README.md, \"Certs\")"
ok "cert for $(openssl x509 -in <(sed -n '1,/^-----END CERTIFICATE-----$/p' "$BASE/chain.pem") -noout -subject | sed 's/.*= //')"
fi

[ "$MODE" = otashield ] && {
  echo -e "\n${C_B}=== OTA SHIELD on the ROUTER: protection from a fix firmware BEFORE root ===${C_0}"
  echo -e "  ${C_Y}Case:${C_0} the speaker sat powered off / was reset to factory -> Yandex shipped a fix ->"
  echo "  on first network access updatesd downloads and applies the firmware itself, while our"
  echo "  patches (--ota-off, fortress) only go in THROUGH root. The shield = deny OTA DELIVERY."
  echo
  echo -e "  ${C_B}WHAT WE CUT (DNS -> 0.0.0.0):${C_0} OTA delivery hosts"
  echo "    * quasar.s3.yandex.net                (fallback delivery)"
  echo "    * *.svc.cdn.yandex.net                (main CDN; the name is SID-based, it CHANGES)"
  echo -e "  ${C_B}WHAT WE DO NOT CUT:${C_0} quasar.yandex.net: it also serves /get_sync_info and voice; uniproxy stays live too."
  echo
  echo -e "  ${C_W}> ADD, for your router (any ONE option):${C_0}"
  echo -e "   ${C_G}Keenetic${C_0} (telnet $ROUTER / ssh admin@$ROUTER / web CLI http://$ROUTER/a):"
  echo "       ip host quasar.s3.yandex.net 0.0.0.0"
  echo "       ip host cdnriqbxswemmatxzibl.svc.cdn.yandex.net 0.0.0.0   # current OTA CDN (changes!)"
  echo "       system configuration save"
  echo "       # (a Keenetic wildcard in static DNS is not everywhere: if the firmware comes"
  echo "       #  with a DIFFERENT CDN name, update the second record)"
  echo -e "   ${C_G}MikroTik:${C_0}  /ip dns static add name=quasar.s3.yandex.net address=0.0.0.0"
  echo "             /ip dns static add regexp=\".*\\\\.svc\\\\.cdn\\\\.yandex\\\\.net\" address=0.0.0.0"
  echo "             # also closes the IP fallback: /ip firewall filter add chain=forward dst-address=93.158.134.158 action=drop"
  echo -e "   ${C_G}OpenWrt:${C_0}   uci add_list dhcp.@dnsmasq[0].address=/quasar.s3.yandex.net/0.0.0.0"
  echo "             uci add_list dhcp.@dnsmasq[0].address=/.svc.cdn.yandex.net/0.0.0.0"
  echo "             uci commit dhcp && /etc/init.d/dnsmasq restart"
  echo -e "   ${C_G}pi-hole:${C_0}   Local DNS -> DNS Records: quasar.s3.yandex.net = 0.0.0.0"
  echo "             (wildcard *.svc.cdn.yandex.net via a dnsmasq config: address=/.svc.cdn.yandex.net/0.0.0.0)"
  echo -e "   ${C_G}dnsmasq:${C_0}   address=/quasar.s3.yandex.net/0.0.0.0"
  echo "             address=/.svc.cdn.yandex.net/0.0.0.0"
  echo
  echo -e "  ${C_B}Check:${C_0} dig +short quasar.s3.yandex.net @$ROUTER  -> empty/NXDOMAIN or 0.0.0.0"
  echo "            (Keenetic answers empty for 0.0.0.0, that is also a block: the host does not resolve)"
  echo
  echo -e "  ${C_W}> REMOVE THE SHIELD (reverse commands, delete both records):${C_0}"
  echo -e "   ${C_G}Keenetic:${C_0}  no ip host quasar.s3.yandex.net 0.0.0.0"
  echo "              no ip host cdnriqbxswemmatxzibl.svc.cdn.yandex.net 0.0.0.0"
  echo "              system configuration save"
  echo "              (or the web UI: Internet -> DNS server -> delete the lines with 0.0.0.0)"
  echo -e "   ${C_G}MikroTik:${C_0}  /ip dns static remove [find name=quasar.s3.yandex.net]"
  echo "              /ip dns static remove [find regexp=\".*\\\\.svc\\\\.cdn\\\\.yandex\\\\.net\"]"
  echo "              /ip firewall filter remove [find dst-address=93.158.134.158]"
  echo "              (the last one if you added the IP fallback rule)"
  echo -e "   ${C_G}OpenWrt:${C_0}   uci del_list dhcp.@dnsmasq[0].address=/quasar.s3.yandex.net/0.0.0.0"
  echo "              uci del_list dhcp.@dnsmasq[0].address=/.svc.cdn.yandex.net/0.0.0.0"
  echo "              uci commit dhcp && /etc/init.d/dnsmasq restart"
  echo -e "   ${C_G}pi-hole:${C_0}   Local DNS -> DNS Records -> delete quasar.s3.yandex.net and *.svc.cdn.yandex.net"
  echo -e "   ${C_G}dnsmasq:${C_0}   delete the lines address=/quasar.s3.yandex.net/0.0.0.0 and address=/.svc.cdn.yandex.net/0.0.0.0"
  echo "              and restart dnsmasq"
  echo
  echo -e "  ${C_B}Check after removal:${C_0} dig +short quasar.s3.yandex.net @$ROUTER returns the real IP (93.158.134.158)"
  echo
  echo -e "  ${C_Y}⚠ NOTES:${C_0}"
  echo "    * the shield only matters while the speaker is NOT rooted and NOT behind our proxy;"
  echo "      a rooted speaker (fortress + --ota-off) does not need it at all, remove it freely."
  echo "    * music goes through other CDNs; if any media stutters,"
  echo "      drop the svc.cdn rule and keep only quasar.s3."
  echo "    * IP fallback (fallbackIp in the check_updates response, seen as 93.158.134.158):"
  echo "      the DNS shield does not close it; if you want to be paranoid, add a firewall rule"
  echo "      on the router for that address (MikroTik above; Keenetic: \"Access rules\")."
  echo
  echo -e "  ${C_B}Layers of protection from a fix firmware:${C_0}"
  echo "   1) ROUTER SHIELD (this): works always, no lab needed. For an un-rooted speaker."
  echo "   2) PROXY shield: on traffic THROUGH us: server.py returns hasUpdate:false on"
  echo "      /check_updates (rules.json: check_updates_mode=block). It does NOT cover"
  echo "      updatesd: it reaches direct IPs (fallbackIp) PAST the proxy, see point 4."
  echo "   3) --ota-off (AFTER root): THREE sublayers: no-op in device_ota_update.sh,"
  echo "      swapped ota_script.pub signing key and updatesd cut out of launch.json"
  echo "      (the updater does not start at boot). The strongest layer, but needs root."
  echo "   Summary: root the speaker WHILE the vector is alive (now), set --ota-off,"
  echo "   and the router shield becomes optional (though still useful)."
  exit 0; }

if [ "$MODE" != export ]; then
step "3/7 Local IP and speaker discovery (mDNS _yandexio._tcp, ANY platform)"
LOCAL_IP=$(ip -4 route get "$ROUTER" 2>/dev/null | grep -oP 'src \K[\d.]+' | head -1)
[ -n "$LOCAL_IP" ] || LOCAL_IP=$(hostname -I 2>/dev/null | awk '{print $1}')
[ -n "$LOCAL_IP" ] && ok "this PC: $LOCAL_IP" || { bad "could not find my own IP"; exit 1; }

MDNS_LIST=$(timeout 6 avahi-browse -d local -rt _yandexio._tcp 2>/dev/null | python3 -c '
import sys, re
devs = {}
cur = None
host = None
for line in sys.stdin:
    line = line.strip()
    if line.startswith("hostname ="):
        m = re.findall(r"\[([^\]]+)\]", line)
        host = m[0].replace(".local", "") if m else None
    elif line.startswith("address ="):
        m = re.findall(r"\[([0-9.]+)\]", line)
        cur = m[0] if m else None
    elif line.startswith("txt =") and cur:
        d = dict(re.findall(r"\"(\w+)=([^\"]*)\"", line))
        devs[(cur, d.get("platform","?"), d.get("deviceId","?"), host or "?")] = 1
for ip, p, did, h in devs:
    print(ip, p, did, h)
' 2>/dev/null)

if [ -n "$MDNS_LIST" ]; then
  echo "$MDNS_LIST" | while read -r mip mplat mdid mhost; do
    [ -n "$mip" ] && echo "        mDNS: $mip  (platform: ${mplat:-?} - $(plat_name "${mplat:-?}"), device_id: ${mdid:-?}, name: ${mhost:-?})"
  done
fi

if [ -z "$COLUMN_IP" ] && [ "$INTERACTIVE" = 1 ]; then
  NDEV=$(echo "$MDNS_LIST" | grep -c .)
  if [ "$NDEV" -gt 1 ]; then
    echo -e "\n  ${C_Y}There are $NDEV speaker(s) on the network: which one are we working with?${C_0}"
    LAST_IP=$(cat "$LASTF" 2>/dev/null || true)
    DEF_N=""; DEF_IP=""; LAST_N=""; i=0
    while read -r mip mplat mdid mhost; do
      [ -z "$mip" ] && continue
      i=$((i+1))
      mark=""
      if timeout 2 bash -c "echo > /dev/tcp/$mip/5555" 2>/dev/null; then
        mark="${C_G}[already rooted]${C_0}"
      fi
      echo -e "   ${C_W}$i)${C_0} $mip   ${mplat} - $(plat_name "$mplat")   id: ${mdid:-?}   $mark"
      [ "$mip" = "$LAST_IP" ] && LAST_N=$i
      if [ -z "$mark" ] && [ -z "$DEF_N" ]; then DEF_N=$i; DEF_IP=$mip; fi
    done <<< "$(echo "$MDNS_LIST" | grep .)"
    # Enter default: the previous choice (if that speaker is still on the network), else the first un-rooted one
    if [ -n "$LAST_N" ]; then
      DEF_N=$LAST_N; DEF_IP=$(echo "$MDNS_LIST" | grep . | sed -n "${LAST_N}p" | awk '{print $1}')
      echo -e "   ${C_DIM}(Enter = $DEF_N, same as last time)${C_0}"
    fi
    [ -n "$DEF_N" ] || { DEF_N=1; DEF_IP=$(echo "$MDNS_LIST" | grep . | head -1 | awk '{print $1}'); }
    read -rp "   Choice [Enter = $DEF_N] : " ch2
    if [ -n "$ch2" ] && echo "$ch2" | grep -qE '^[0-9]+$' && [ "$ch2" -ge 1 ] && [ "$ch2" -le "$i" ]; then
      COLUMN_IP=$(echo "$MDNS_LIST" | grep . | sed -n "${ch2}p" | awk '{print $1}')
    else
      COLUMN_IP=$DEF_IP
    fi
    ok "target: $COLUMN_IP"
    echo "$COLUMN_IP" > "$LASTF" 2>/dev/null
  fi
fi

if [ -z "$COLUMN_IP" ]; then
  # auto-pick (non-interactive/scripts): previous choice -> verified -> first found
  LAST_IP=$(cat "$LASTF" 2>/dev/null || true)
  if [ -n "$LAST_IP" ] && echo "$MDNS_LIST" | grep -q "^$LAST_IP "; then
    COLUMN_IP=$LAST_IP
  else
    COLUMN_IP=$(echo "$MDNS_LIST" | awk '$2=="plum"{print $1; exit}')
    [ -n "$COLUMN_IP" ] || COLUMN_IP=$(echo "$MDNS_LIST" | awk '$2=="yandexmidi"||$2=="cucumber"{print $1; exit}')
    [ -n "$COLUMN_IP" ] || COLUMN_IP=$(echo "$MDNS_LIST" | awk 'NF{print $1; exit}')
  fi
fi
# platform and device_id of the selected (or manually set) speaker
SEL=$(echo "$MDNS_LIST" | awk -v ip="$COLUMN_IP" '$1==ip{print; exit}')
PLAT=$(echo "$SEL" | awk '{print $2}'); PLAT=${PLAT:-?}
COL_ID=$(echo "$SEL" | awk '{print $3}'); COL_ID=${COL_ID:-?}
COL_HOST=$(echo "$SEL" | awk '{print $4}'); COL_HOST=${COL_HOST:-?}

if [ -n "$COLUMN_IP" ]; then
  ok "speaker: $COLUMN_IP  (platform: $PLAT, device_id: $COL_ID${COL_HOST:+, name: $COL_HOST})"
  if ! is_tested "$PLAT" && [ "$PLAT" != "?" ]; then
    echo -e "  ${C_Y}[!]${C_0} platform $PLAT ($(plat_name "$PLAT")): NOT among the verified ones; the vector is the same"
    echo "      (the remoteActivation rewrite rule in /get_sync_info), but the layout was not checked:"
    echo "      watch the warnings as you go; after root send the lab owner recon"
    echo "      (bash $0 --backup, tar.gz): I will verify it and add the platform to the verified list."
  fi
else
  bad "the speaker is not visible in mDNS."
  echo "  ${C_Y}GUIDE: 1) is the speaker on the same Wi-Fi network? 2) if there is no avahi-browse, install it: sudo apt install avahi-utils"
  echo "  3) or set the IP by hand (visible in the router web UI, client list):"
  echo "       COLUMN_IP=<speaker ip> ROUTER=<router ip> bash $0${MODE:+ $MODE}${C_0}"
  [ "$MODE" = status ] && true || exit 1
fi
fi   # end of step 3 (except --export)

# --- mode --router-off: touch nothing, print commands for your router ---
[ "$MODE" = routeroff ] && {
  echo -e "\n${C_B}=== Removing the local DNS record ===${C_0}"
  echo -e "  ${C_W}> GUIDE: delete the STATIC record $QUASAR_HOST -> $LOCAL_IP on your router:${C_0}"
  echo -e "   ${C_G}Keenetic:${C_0}  no ip host $QUASAR_HOST $LOCAL_IP   (then: system configuration save)"
  echo -e "   ${C_G}MikroTik:${C_0}  /ip dns static remove [find name=$QUASAR_HOST]"
  echo -e "   ${C_G}OpenWrt:${C_0}   uci del_list dhcp.@dnsmasq[0].address=/$QUASAR_HOST/$LOCAL_IP ; uci commit dhcp"
  echo -e "   ${C_G}pi-hole:${C_0}   Local DNS -> DNS Records -> delete $QUASAR_HOST"
  echo -e "   ${C_G}dnsmasq:${C_0}   delete the line address=/$QUASAR_HOST/... and restart dnsmasq"
  echo
  # -- what happens to root WITHOUT our DNS record: depends on whether fortress is in place --
  FSTATE="?"
  if [ -n "$COLUMN_IP" ] && [ -x "$ADB" ]; then
    "$ADB" connect "$COLUMN_IP:$ADB_PORT" >/dev/null 2>&1
    W=$("$ADB" -s "$COLUMN_IP:$ADB_PORT" shell "head -2 /system/vendor/quasar/activate_adb.sh" 2>/dev/null | tr -d '\r')
    echo "$W" | grep -q FORTRESS && FSTATE="on" || FSTATE="off"
  fi
  case "$FSTATE" in
    on)
      echo -e "\n  ${C_G}> WHAT HAPPENS TO ROOT WITHOUT THE RECORD (verified on the speaker): ALIVE and protected${C_0}"
      echo "   * the markers /data/quasar/activate_adb_* on the rw partition survive a reboot,"
      echo "     onboot.sh runs 'activate_adb.sh check' -> adbd comes up on :5555."
      echo "   * deactivate from Yandex's config (maind/AdbSwitcher) is BLOCKED by the wrapper"
      echo "     (fortress: deactivate -> no-op): a legit config is harmless to the speaker."
      echo "   * the DNS record and our proxy are NOT needed. One risk remains: a full button reset"
      echo "     (wipes /data: markers+keeper) -> repeat the path: DNS -> proxy -> reboot." ;;
    off)
      echo -e "\n  ${C_Y}> WHAT HAPPENS TO ROOT WITHOUT THE RECORD: WARNING, fortress is NOT installed${C_0}"
      echo "   * Root SURVIVES a reboot: the markers /data/quasar/activate_adb_* on the rw partition,"
      echo "     onboot.sh runs 'activate_adb.sh check' at boot -> adbd on :5555."
      echo "   * BUT: if Yandex sends a config WITHOUT adbd.remoteActivation=true, maind"
      echo "     (AdbSwitcher) can run deactivate and drop the marker; the OTA shield does"
      echo "     NOT close this (deactivate comes with a CONFIG, not with firmware)."
      echo "     Fix: bash $0 --fortress (deactivate -> no-op), and the risk is gone;"
      echo "     or keep the DNS record + proxy, or deny the speaker ($COLUMN_IP) access"
      echo "     to quasar.yandex.net on the router."
      echo "   * A full button reset wipes /data -> root is gone (path from scratch)." ;;
    *)
      echo -e "\n  ${C_Y}> WHAT HAPPENS TO ROOT WITHOUT THE RECORD: fortress not checked (speaker offline?)${C_0}"
      echo "   * Root survives a reboot (markers in /data + onboot.sh -> check -> adbd)."
      echo "   * Risk: deactivate from Yandex's config (maind) drops the marker if the config"
      echo "     arrives without remoteActivation=true. The OTA shield does NOT close this."
      echo "     Fix: bash $0 --fortress on the speaker (deactivate -> no-op);"
      echo "     or keep the DNS record + proxy; or deny the speaker access to quasar.yandex.net."
      echo "   * A full button reset wipes /data -> root is gone." ;;
  esac
  exit 0; }


# ----------------------------------------------------------------------------
if [ "$MODE" = run ]; then            # DNS + proxy + waiting are only needed for the full path
step "4/7 DNS record: $QUASAR_HOST -> $LOCAL_IP (on YOUR router)"
# Everyone has a different router, so we configure nothing ourselves: we check and print the command.
dns_ip() {
  timeout 5 dig +short "$QUASAR_HOST" "@$ROUTER" 2>/dev/null | grep -P '^\d+\.' | head -1
  timeout 5 dig +short "$QUASAR_HOST" 2>/dev/null | grep -P '^\d+\.' | head -1
}
CUR=$(dns_ip | head -1)
if [ "$CUR" = "$LOCAL_IP" ]; then
  ok "already configured: $QUASAR_HOST -> $LOCAL_IP"
else
  bad "not configured (now: ${CUR:-empty})"
  echo -e "  ${C_Y}> GUIDE: the router needs a STATIC DNS record: $QUASAR_HOST -> $LOCAL_IP${C_0}"
  echo -e "  ${C_DIM}For your router (any ONE option):${C_0}"
  echo -e "   ${C_G}Keenetic${C_0} (telnet $ROUTER / ssh admin@$ROUTER or web CLI http://$ROUTER/a):"
  echo "       ip host $QUASAR_HOST $LOCAL_IP"
  echo "       system configuration save"
  echo -e "   ${C_G}MikroTik:${C_0}   /ip dns static add name=$QUASAR_HOST address=$LOCAL_IP"
  echo -e "   ${C_G}OpenWrt:${C_0}    uci add_list dhcp.@dnsmasq[0].address=/$QUASAR_HOST/$LOCAL_IP"
  echo "               uci commit dhcp && /etc/init.d/dnsmasq restart"
  echo -e "   ${C_G}pi-hole:${C_0}    Local DNS -> DNS Records: $QUASAR_HOST = $LOCAL_IP"
  echo -e "   ${C_G}dnsmasq:${C_0}    address=/$QUASAR_HOST/$LOCAL_IP"
  echo -e "  ${C_B}Check:${C_0} dig +short $QUASAR_HOST @$ROUTER   (should give $LOCAL_IP)"
  if [ "$INTERACTIVE" = 1 ]; then
    # WIZARD: do not exit, wait while the user adds the record on the router, and recheck ourselves
    echo -e "  ${C_0}${C_B}WIZARD: add the record on the router and come back here, I will recheck myself.${C_0}"
    while :; do
      echo -en "\n${C_B}[Enter - added, recheck / r - recheck / q - quit]:${C_0} "
      read -r ans || exit 0
      case "$ans" in
        q|Q) echo; info "leaving the wizard (the DNS record never appeared, guide above)"; exit 0 ;;
        *)   CUR=$(dns_ip | head -1)
             if [ "$CUR" = "$LOCAL_IP" ]; then
               echo; ok "done: $QUASAR_HOST -> $LOCAL_IP, continuing"
               break
             fi
             bad "still not configured (now: ${CUR:-empty}), guide above, waiting for Enter" ;;
      esac
    done
  else
    echo -e "  Then run the script again.${C_0}"
    exit 1
  fi
fi
# (mode --router-off is handled earlier, right after speaker discovery)

# ----------------------------------------------------------------------------
step "5/7 proxy server :443"
if timeout 1 bash -c "echo > /dev/tcp/$LOCAL_IP/443" 2>/dev/null; then
  ok "already listening on :443 (leaving it alone)"
else
  info "starting (sudo may ask for a password)..."
  (nohup sudo python3 "$BASE/server.py" >"$BASE/server.out" 2>&1 &)
  sleep 2; n=0
  while [ $n -lt 15 ]; do
    timeout 1 bash -c "echo > /dev/tcp/$LOCAL_IP/443" 2>/dev/null && break
    sleep 1; n=$((n+1))
  done
  timeout 1 bash -c "echo > /dev/tcp/$LOCAL_IP/443" 2>/dev/null \
    && ok "server on :443 (log: server.out + mitm.log)" \
    || { bad "the server did not come up on :443 (port busy? check: ss -tlnp | grep 443)"; exit 1; }
fi
probe=$(curl -sk --resolve "$QUASAR_HOST:443:$LOCAL_IP" -o /dev/null -w '%{http_code}' --max-time 10 "https://$QUASAR_HOST/get_sync_info?device_id=probe" 2>/dev/null || echo 000)
case "$probe" in
  000) bad "the cert is not served, check server.out" ;;
  *)   ok  "certs respond (HTTP $probe to the probe is fine, waiting for the speaker)" ;;
esac
python3 -c "
import json; r = json.load(open('$RULES'))
cu = r.get('check_updates_mode', 'passthrough')
print('        rules.json: adbd.remoteActivation =', json.dumps(r['rewrite'][0]))
print('        rules.json: check_updates_mode =', cu, '(block = always hasUpdate:false to the speaker)')" 2>/dev/null \
  || info "rules.json cannot be read: the speaker gets a LEGIT config without adbd (safe, but no root)"

# ----------------------------------------------------------------------------
step "6/7 Waiting for ADB (:5555) on the speaker"
wait_port() { timeout 2 bash -c "echo > /dev/tcp/$COLUMN_IP/$1" 2>/dev/null; }
if wait_port $ADB_PORT; then
  ok ":5555 is already open"
else
  echo -e "  ${C_Y}GUIDE: the speaker still holds the old config. POWER-CYCLE IT"
  echo "  (unplug/replug USB-C or hold the power button for ~5 s). Waiting up to 10 minutes, Ctrl+C to cancel.${C_0}"
  t0=$(date +%s); seen=""
  while true; do
    if wait_port $ADB_PORT; then echo; ok ":5555 OPEN ($(($(date +%s)-t0)) s)"; break; fi
    now=$(( $(date +%s) - t0 ))
    [ $now -gt 600 ] && { echo; bad "10 minutes passed, no :5555."; echo "  ${C_Y}Check: did the speaker boot? (ask Alisa something) does it go through our server?";
      echo "  look at $LOG: is there a GET /get_sync_info from $COLUMN_IP. If there is but adbd did not come up,";
      echo "  then adbd.remoteActivation did not fire on this firmware: give the output of tail -50 $LOG to the agent."; echo "  ${C_0}"; exit 1; }
    if [ $((now % 20)) -eq 0 ]; then
      new=$(grep -ac "get_sync_info.*from $COLUMN_IP" "$LOG" 2>/dev/null || echo 0)
      printf "\r        waiting... %3ds | config requests from the speaker: %s   " "$now" "$new"
    fi
    sleep 1
  done
fi
fi   # end of the run-only block (steps 4-6: DNS, proxy, waiting for :5555)

# ----------------------------------------------------------------------------
if [ "$MODE" = run ] || [ "$MODE" = shell ] || [ "$MODE" = backup ]; then
step "7/7 Connecting and checking root"
"$ADB" start-server >/dev/null 2>&1
n=0; until "$ADB" connect "$COLUMN_IP:$ADB_PORT" >/dev/null 2>&1 || [ $n -ge 10 ]; do sleep 1; n=$((n+1)); done
out=$("$ADB" -s "$COLUMN_IP:$ADB_PORT" shell id 2>&1)
if echo "$out" | grep -q "uid=0"; then
  ROOT_OK=1
  echo -e "\n${C_G}  ## ROOT: $out ##${C_0}"
else
  bad "connected, but not root: $out: give the output to the agent"
fi
"$ADB" -s "$COLUMN_IP:$ADB_PORT" shell 'uname -a; cat /etc/os-release 2>/dev/null | head -2; cat /system/vendor/quasar/VERSION 2>/dev/null; echo; ls /data/quasar/ 2>/dev/null' 2>/dev/null
if ! is_tested "${PLAT:-plum}" && [ "${PLAT:-plum}" != "?" ]; then
  echo -e "  ${C_Y}[!]${C_0} platform ${PLAT:-?} ($(plat_name "${PLAT:-?}")): NOT among the verified ones; the path is the same (quasar),"
  echo "      but the layout was not checked. 1) eyeball the output above (partitions, /data/quasar/markers);"
  echo "      2) send the lab owner recon: bash $0 --backup (tar.gz archive): I will verify and add it to the verified list."
fi
fi   # step 7: for run|shell|backup (other modes connect in their own blocks)

# ----------------------------------------------------------------------------
# WIZARD (only --run + a terminal): pin root and lead the user to the end
if [ "$MODE" = run ] && [ "$INTERACTIVE" = 1 ] && [ "${ROOT_OK:-0}" = 1 ]; then
  step "WIZARD: pin root (fortress + OTA block)"
  echo "  Root is in place. To survive Yandex's config and firmware, two toggles are set:"
  echo "   * fortress (deactivate -> no-op + rootkeeper): Yandex cannot drop adbd by config;"
  echo "   * OTA block (--ota-off): Yandex cannot update the speaker at all."
  read -rp "   Set both now? [Enter=yes / n=skip]: " m || exit 0
  if [ "$m" = "n" ] || [ "$m" = "N" ]; then
    info "skipped: later use menu items 3 and 4 (or bash $0 --fortress / --ota-off)"
  else
    echo;  COLUMN_IP="$COLUMN_IP" ROUTER="$ROUTER" bash "$0" --fortress
    echo;  COLUMN_IP="$COLUMN_IP" ROUTER="$ROUTER" bash "$0" --ota-off
  fi
  echo;  COLUMN_IP="$COLUMN_IP" ROUTER="$ROUTER" bash "$0" --status
  step "WIZARD: final step, remove the DNS record from the router"
  echo -e "  ${C_G}Root and protection now live ON THE SPEAKER${C_0} (markers /data/quasar + fortress + OTA block):"
  echo "  the DNS record $QUASAR_HOST -> $LOCAL_IP and our proxy are NO longer needed."
  echo
  echo -e "  ${C_W}> GUIDE: delete the static record on router $ROUTER (any ONE option):${C_0}"
  echo -e "   ${C_G}Keenetic:${C_0}  no ip host $QUASAR_HOST $LOCAL_IP   (then: system configuration save)"
  echo -e "   ${C_G}MikroTik:${C_0}  /ip dns static remove [find name=$QUASAR_HOST]"
  echo -e "   ${C_G}OpenWrt:${C_0}   uci del_list dhcp.@dnsmasq[0].address=/$QUASAR_HOST/$LOCAL_IP ; uci commit dhcp"
  echo -e "   ${C_G}pi-hole:${C_0}   Local DNS -> DNS Records -> delete $QUASAR_HOST"
  echo -e "   ${C_G}dnsmasq:${C_0}   delete the line address=/$QUASAR_HOST/... and restart dnsmasq"
  echo
  echo -e "  ${C_B}Check after:${C_0} dig +short $QUASAR_HOST @$ROUTER returns Yandex's real IP."
  echo "  What happens to root without the record, breakdown: menu item 8 (bash $0 --router-off)."
  echo "  The OTA shield on the router (item 5) can stay, it does no harm; remove it the same way."
  echo
  ! is_tested "${PLAT:-plum}" && [ "${PLAT:-plum}" != "?" ] && \
    echo -e "  ${C_Y}[!]${C_0} unverified platform (${PLAT}): be sure to send recon: bash $0 --backup"
fi

# ----------------------------------------------------------------------------
if [ "$MODE" = backup ]; then
  step "Backup/recon of the speaker: to verify unfamiliar firmware (Mini 3 Pro and others)"
  D="$Y/backup_${PLAT:-unknown}_$(date +%Y%m%d_%H%M%S)"; mkdir -p "$D"
  { echo "platform: ${PLAT:-?}   device_id: ${COL_ID:-?}   speaker: $COLUMN_IP";
    echo "date: $(date)   PC: $(hostname 2>/dev/null) $LOCAL_IP"; } > "$D/_info.txt"
  for c in "cat /proc/mtd" "cat /proc/cmdline" "cat /proc/partitions" "uname -a" \
           "cat /etc/os-release" "mount" \
           "cat /system/vendor/quasar/quasar.cfg" "cat /system/vendor/quasar/launch.json" \
           "cat /system/vendor/quasar/VERSION; cat /system/vendor/quasar/version_full" \
           "cat /system/vendor/quasar/adb_options.inc 2>/dev/null; cat /system/vendor/quasar/onboot.sh 2>/dev/null" \
           "ls -la /system/vendor/quasar/" "ls -la /data/quasar/" \
           "md5sum /system/vendor/quasar/activate_adb.sh /system/vendor/quasar/adb_options.inc /system/vendor/quasar/onboot.sh /system/vendor/quasar/device_ota_update.sh 2>/dev/null" \
           "fw_printenv 2>/dev/null" "busybox --list 2>/dev/null" \
           "ps -w 2>/dev/null | head -40" "netstat -tln 2>/dev/null | head -25" \
           "dmesg 2>/dev/null | tail -40"; do
    "$ADB" -s "$COLUMN_IP:$ADB_PORT" shell "$c" >"$D/$(echo "$c" | tr -cd 'a-zA-Z0-9._' | cut -c1-44).txt" 2>&1
  done
  tar -C "$Y" -czf "$D.tar.gz" "$(basename "$D")" && rm -rf "$D"
  echo -e "  ${C_G}Backup/recon: $D.tar.gz${C_0}"
  echo "  Inside: quasar.cfg (full), adb_options.inc, onboot.sh, mtd/cmdline, env, md5,"
  echo "  ps/netstat/dmesg: everything needed to verify the layout of unfamiliar firmware."
  ! is_tested "${PLAT:-plum}" && [ "${PLAT:-plum}" != "?" ] && echo -e "  ${C_Y}[!]${C_0} on this speaker (${PLAT}): send the archive to the lab owner."
fi

# ----------------------------------------------------------------------------
# FORTRESS: embed root self-protection into the firmware (needs a working ADB root already)
# ----------------------------------------------------------------------------
A="$ADB -s $COLUMN_IP:$ADB_PORT"
QDIR=/system/vendor/quasar
MARK=/data/quasar/activate_adb_quasmodrom
MARKN=/data/quasar/activate_network_adb
adb_reconnect() {   # the speaker's adbd goes offline from time to time, reconnect ourselves
  "$ADB" disconnect >/dev/null 2>&1
  sleep 1
  "$ADB" connect "$COLUMN_IP:$ADB_PORT" >/dev/null 2>&1
}

if [ "$MODE" = fortress ]; then
  step "FORTRESS: embedding root self-protection into the firmware"
  adb_reconnect
  $A shell id 2>/dev/null | grep -q uid=0 || { bad "no ADB root: run without flags first"; exit 1; }
  TMPD=$(mktemp -d)
  R="adb-remote-check"

  # file-existence check ON THE SPEAKER: by output only, we do not trust adb's exit code
  rexist() { [ "$($A shell "test -f $1 && echo Y || echo N" 2>/dev/null | tr -d '\r\n')" = "Y" ]; }
  ensure_keeper() {   # the keeper must ALWAYS be running; an adbd drop kills it
    $A shell 'pid=$(ps | grep rootkeeper | grep -v grep | awk "{print \$1}" | head -1); [ -n "$pid" ] && echo "keeper:RUNNING pid=$pid" || { setsid sh /data/quasar/rootkeeper.sh >/dev/null 2>&1 < /dev/null & sleep 1; ps | grep rootkeeper | grep -v grep | head -1 | awk "{print \"keeper:RESTORED pid \"\$1}"; }' 2>/dev/null | tr -d '\r' | head -1
  }

  # defensive: on unverified firmware (Mini 3 Pro and others) the layout may differ,
  # so we touch nothing until we are sure activate_adb.sh is in the same place.
  if ! rexist "$QDIR/activate_adb.sh"; then
    bad "no $QDIR/activate_adb.sh: this firmware's layout (${PLAT:-?}) differs"
    echo -e "  ${C_Y}Touching nothing. Send the lab owner recon: bash $0 --backup"
    echo "  (tar.gz with quasar.cfg, adb_options.inc, mtd, env): I will adapt it to this model.${C_0}"
    exit 1
  fi
  if ! is_tested "${PLAT:-plum}" && [ "${PLAT:-plum}" != "?" ]; then
    echo -e "  ${C_Y}[!]${C_0} platform ${PLAT}: activate_adb.sh+adb_options.inc are shared across quasar (per the reverse),"
    echo "      but the wrapper was NOT verified on this model: after the steps run --status."
  fi

  info "1) rootfs to rw"
  $A shell 'mount -o remount,rw / && mount | grep " / "'

  info "2) activate_adb.sh wrapper: deactivate -> no-op (maind can no longer kill adbd)"
  if rexist "$QDIR/activate_adb.sh.orig"; then
    $A shell "chmod 755 $QDIR/activate_adb.sh.orig"   # safety: .orig must be executable
    ok "original already saved: activate_adb.sh.orig"
  else
    $A shell "cp $QDIR/activate_adb.sh $QDIR/activate_adb.sh.orig && chmod 755 $QDIR/activate_adb.sh.orig"
    rexist "$QDIR/activate_adb.sh.orig" && ok "original saved: activate_adb.sh.orig (755)" \
      || { bad "backup failed: STOP, touching nothing"; exit 1; }
  fi
  if rexist "$QDIR/activate_adb.sh" && [ "$($A shell "head -2 $QDIR/activate_adb.sh" 2>/dev/null | grep -c FORTRESS)" != "0" ]; then
    ok "wrapper already in place"
  else
     cat > "$TMPD/wrap.sh" <<'WRAP'
#!/bin/sh
# FORTRESS-WRAPPER v2: 'deactivate' -> no-op (maind cannot kill adbd),
# 'activate' -> always with --network (otherwise the original would drop the network marker).
case " $* " in
  *" deactivate "*)
      echo "`date`: FORTRESS: deactivate blocked" >> /data/quasar/quasar_adb.log
      exit 0
      ;;
esac
case " $* " in
  *" activate "*)
      case " $* " in
        *" --network "*) : ;;
        *) set -- "$@" --network ;;
      esac
      ;;
esac
exec /system/vendor/quasar/activate_adb.sh.orig "$@"
WRAP
     $A push "$TMPD/wrap.sh" /data/local/tmp/wrap.sh >/dev/null 2>&1
     $A shell "cp /data/local/tmp/wrap.sh $QDIR/activate_adb.sh && chmod 755 $QDIR/activate_adb.sh"
     [ "$($A shell "head -3 $QDIR/activate_adb.sh" 2>/dev/null | grep -c FORTRESS-WRAPPER)" != "0" ] \
       && ok "wrapper v2 installed (deactivate -> no-op; activate -> always --network)" \
       || { bad "wrapper did not write"; exit 1; }
  fi

  info "3) rootkeeper.sh in /data/quasar (rw partition, survives OTA)"
  cat > "$TMPD/keeper.sh" <<'KEEP'
#!/bin/sh
# FORTRESS-KEEPER v3: a looping watchdog: markers + adbd specifically in NETWORK mode.
# v3: we check not pidof but LISTEN on :5555 (0x15B3); otherwise a USB-only adbd
# (network marker dropped -> check -> adbd without network) would go unnoticed.
M=/data/quasar/activate_adb_quasmodrom
N=/data/quasar/activate_network_adb
listening() { awk '$2 ~ /:15B3$/ && $4=="0A" {f=1} END{exit !f}' /proc/net/tcp 2>/dev/null; }
while :; do
  [ -f "$M" ] || touch "$M"
  [ -f "$N" ] || touch "$N"
  if ! listening; then
    pidof adbd >/dev/null 2>&1 && kill $(pidof adbd) 2>/dev/null
    sleep 1
    start-stop-daemon -S -b -x /usr/bin/adbd 2>/dev/null
  fi
  sleep 60
done
KEEP
  $A push "$TMPD/keeper.sh" /data/quasar/rootkeeper.sh >/dev/null 2>&1 \
    || $A shell "mkdir -p /data/quasar" >/dev/null 2>&1
  $A shell "chmod 755 /data/quasar/rootkeeper.sh"    # adb push carries the local file's mode (644): fix it
  [ "$($A shell "test -x /data/quasar/rootkeeper.sh && echo Y || echo N" 2>/dev/null | tr -d '\r\n')" = "Y" ] \
    && ok "rootkeeper.sh v3 is in /data/quasar (survives OTA; fixes a USB-only adbd too)" \
    || { bad "keeper did not write / is not executable in /data/quasar"; }

  info "4) auto-start keeper from onboot.sh (survives a reboot)"
  if [ "$($A shell "grep -c rootkeeper $QDIR/onboot.sh" 2>/dev/null | tr -d '\r\n')" != "0" ]; then
    ok "already listed in onboot.sh"
  else
    $A shell "echo '[ -x /data/quasar/rootkeeper.sh ] && /data/quasar/rootkeeper.sh >/dev/null 2>&1 &' >> $QDIR/onboot.sh"
    [ "$($A shell "grep -c rootkeeper $QDIR/onboot.sh" 2>/dev/null | tr -d '\r\n')" != "0" ] \
      && ok "auto-start line at the end of onboot.sh" \
      || bad "did not append to onboot.sh"
  fi
  ok "$(ensure_keeper)"

  info "5) TEST: deactivation is blocked, markers and adbd alive"
  $A shell "$QDIR/activate_adb.sh --quasmodrom deactivate >/dev/null 2>&1; echo wrapper_exit=\$?"
  $A shell "test -f $MARK && test -f $MARKN && echo '        markers: ALIVE' || echo '        markers: LOST!'"
  $A shell "pidof adbd >/dev/null && echo '        adbd: ALIVE' || echo '        adbd: DEAD'"
  $A shell "$QDIR/activate_adb.sh --quasmodrom activate --network >/dev/null 2>&1; echo '        activate through the wrapper: exit='\$?"

  info "6) rootfs back to ro + cleanup"
  $A shell 'rm -f /data/local/tmp/wrap.sh /data/local/tmp/noota.sh; mount -o remount,ro / 2>/dev/null; mount | grep " / "'
  rm -rf "$TMPD"

  echo -e "\n  ${C_G}FORTRESS (adbd) is in place.${C_0}"
  echo "   * deactivate from the config -> no-op: adbd will not be killed, markers will not be deleted."
  echo "   * on reboot: onboot.sh -> check -> markers alive -> adbd comes up; keeper backs it up."
  echo -e "  ${C_Y}Honest limits:"
  echo "   * patches in /system live until the next OTA (see --ota-off, which blocks that too)."
  echo "   * a full button reset wipes /data, then the whole path again (the lab is ready).${C_0}"
fi

# ----------------------------------------------------------------------------
# OTA TOGGLE: --ota-off (block firmware) / --ota-on (restore)
# ----------------------------------------------------------------------------
if [ "$MODE" = otaoff ] || [ "$MODE" = otaon ]; then
  [ "$MODE" = otaoff ] && step "OTA-OFF: blocking Yandex from updating the speaker" \
                       || step "OTA-ON: allowing Yandex to update the speaker"
  adb_reconnect
  $A shell id 2>/dev/null | grep -q uid=0 || { bad "no ADB root: run without flags first"; exit 1; }
  TMPD=$(mktemp -d)
  rexist() { [ "$($A shell "test -f $1 && echo Y || echo N" 2>/dev/null | tr -d '\r\n')" = "Y" ]; }

  ensure_keeper() {   # the keeper must ALWAYS be running; an adbd drop kills it
    $A shell 'pid=$(ps | grep rootkeeper | grep -v grep | awk "{print \$1}" | head -1); [ -n "$pid" ] && echo RUNNING || { setsid sh /data/quasar/rootkeeper.sh >/dev/null 2>&1 < /dev/null & sleep 1; ps | grep rootkeeper | grep -v grep | head -1 | awk "{print \"RESTORED pid \"\$1}"; }' 2>/dev/null | tr -d '\r' | head -1
  }

  # --- yandex-micro-kit techniques: swap the OTA signing key (ota_script.pub) and
  #     cut updatesd out of launch.json (the updater does not start at boot).
  #     Their own checks: JSON brace balance + sanity flags; on failure launch.json is NOT touched.
  cat > "$TMPD/kit_ota.sh" <<'KIT'
#!/bin/sh
Q=/system/vendor/quasar
LJ="$Q/launch.json"; PUB="$Q/ota_script.pub"
DUMMY_PUB='-----BEGIN RSA PUBLIC KEY-----
MIIBCgKCAQEAjQ29hAZE6u/Tly4UA7VIrzN+TweZM0nWT6L0HkYR2evczsdMPhZL
NZxzoZYt5ogstEMydG20xAs9m/k6qZ65sDiLkO9uNaGkR7JUn4+/0bOgJ7MWqgkU
hduLRgRsTQeOjuS16rjwnBxo5vwmb6P2cH+pof9Mri0IOHMuquQzF17YD7vxVIg8
w0c9FEyuoxc0DuedVVU2E9paPp5BkaUtkAqbz7hGzfij9aH8FBg/AkY5CKsFrdPo
gyVfA4qg84zQ7Y7PT7i1WSxPk4ShFtwYO5hYaEiZ+fCsf8Pp8Nd8RSa2kuObXE2X
Qt5QqXHjDoI9jyBgx7igBWAKHvQBwix/AwIDAQAB
-----END RSA PUBLIC KEY-----'
json_ok(){
  f="$1"; [ -s "$f" ] || return 1
  a=$(tr -cd '{' <"$f"|wc -c); b=$(tr -cd '}' <"$f"|wc -c)
  c=$(tr -cd '[' <"$f"|wc -c); d=$(tr -cd ']' <"$f"|wc -c)
  [ "$a" = "$b" ] && [ "$c" = "$d" ] || return 1
  grep -q -- '--mediad' "$f" && grep -q -- '--platformd' "$f" || return 1
  grep -q -- '--updatesd' "$f" && return 1
  return 0
}
strip_updatesd(){
  awk '
    { lines[NR]=$0 }
    /--updatesd/ { key=NR }
    END{
      if (key==0){ for(i=1;i<=NR;i++) print lines[i]; exit }
      s=0; for(i=key;i>=1;i--){ if(lines[i] ~ /^[[:space:]]*\{[[:space:]]*$/){ s=i; break } }
      e=0; for(i=key;i<=NR;i++){ if(lines[i] ~ /^[[:space:]]*\},?[[:space:]]*$/){ e=i; break } }
      if (s==0 || e==0){ exit }
      for(i=1;i<=NR;i++){ if(i>=s && i<=e) continue; print lines[i] }
    }' "$1"
}
case "$1" in
  off)
    [ -f "$LJ.orig" ] || cp "$LJ" "$LJ.orig"
    [ -f "$PUB.orig" ] || cp "$PUB" "$PUB.orig"
    printf '%s\n' "$DUMMY_PUB" > "$PUB" && echo "pub=REPLACED"
    if grep -q -- '--updatesd' "$LJ"; then
      TMP=/tmp/.kit.$$
      strip_updatesd "$LJ" > "$TMP" 2>/dev/null
      if json_ok "$TMP"; then cat "$TMP" > "$LJ"; echo "updatesd_strip=OK"; echo "launch_json=VALID"
      else echo "updatesd_strip=SKIP_JSON_INVALID"; fi
      rm -f "$TMP"
    else echo "updatesd_strip=ALREADY_ABSENT"; fi
    ;;
  on)
    [ -f "$LJ.orig" ] && { cp "$LJ.orig" "$LJ"; echo "launch_json=RESTORED"; }
    [ -f "$PUB.orig" ] && { cp "$PUB.orig" "$PUB"; echo "pub=RESTORED"; }
    ;;
  status)
    grep -q -- '--updatesd' "$LJ" && echo "updatesd=PRESENT" || echo "updatesd=ABSENT"
    [ -f "$PUB.orig" ] || { echo "pub=NO_ORIG"; exit 0; }
    cmp -s "$PUB" "$PUB.orig" && echo "pub=ORIGINAL" || echo "pub=REPLACED"
    ;;
esac
KIT
  $A push "$TMPD/kit_ota.sh" /data/local/tmp/kit_ota.sh >/dev/null 2>&1
  kit(){ $A shell "sh /data/local/tmp/kit_ota.sh $1" 2>/dev/null | tr -d '\r'; }
  # defensive: on unverified firmware (Mini 3 Pro and others) the OTA mechanics may differ
  if [ "$MODE" = otaoff ] && ! rexist "$QDIR/device_ota_update.sh"; then
    bad "no $QDIR/device_ota_update.sh: this firmware's OTA mechanics (${PLAT:-?}) differ"
    echo -e "  ${C_Y}Touching nothing. Send the lab owner recon: bash $0 --backup${C_0}"
    exit 1
  fi

  $A shell 'mount -o remount,rw / && mount | grep " / "'
  if [ "$MODE" = otaoff ]; then
    # save the original (once)
    if rexist "$QDIR/device_ota_update.sh.orig"; then
      $A shell "chmod 755 $QDIR/device_ota_update.sh.orig"
      ok "original already saved: device_ota_update.sh.orig"
    else
      $A shell "cp $QDIR/device_ota_update.sh $QDIR/device_ota_update.sh.orig && chmod 755 $QDIR/device_ota_update.sh.orig"
      rexist "$QDIR/device_ota_update.sh.orig" && ok "original saved: device_ota_update.sh.orig" \
        || { bad "backup failed: STOP, touching nothing"; exit 1; }
    fi
    if [ "$($A shell "head -2 $QDIR/device_ota_update.sh" 2>/dev/null | grep -c FORTRESS)" != "0" ]; then
      ok "no-op already in place"
    else
      cat > "$TMPD/noota.sh" <<'NOOTA'
#!/bin/sh
# FORTRESS-NO-OTA: OTA firmware is blocked (protects root from being wiped).
# The only entry into fw_setenv boot_to_recovery -> recovery -> swupdate.
# We apply nothing and delete the downloaded OTA so it does not pile up on disk.
rm -f "$1" 2>/dev/null
echo "`date`: FORTRESS: OTA update blocked ($1)" >> /data/quasar/quasar_adb.log
exit 0
NOOTA
      $A push "$TMPD/noota.sh" /data/local/tmp/noota.sh >/dev/null 2>&1
      $A shell "cp /data/local/tmp/noota.sh $QDIR/device_ota_update.sh && chmod 755 $QDIR/device_ota_update.sh"
      [ "$($A shell "head -2 $QDIR/device_ota_update.sh" 2>/dev/null | grep -c FORTRESS)" != "0" ] \
        && ok "device_ota_update.sh -> no-op: OTA BLOCKED" \
        || { bad "no-op did not write"; exit 1; }
    fi
    $A shell 'rm -f /data/local/tmp/noota.sh'
    info "OTA signing key (ota_script.pub) + updatesd from launch.json [yandex-micro-kit]"
    KOUT=$(kit off)
    echo "$KOUT" | grep -q "pub=REPLACED" \
      && ok "OTA signing key swapped: any update will fail the signature check" \
      || bad "pub not swapped"
    case "$KOUT" in
      *updatesd_strip=OK*)        ok "updatesd CUT out of launch.json: the updater does not start at boot" ;;
      *updatesd_strip=ALREADY_ABSENT*) ok "updatesd is already gone from launch.json" ;;
      *updatesd_strip=SKIP_JSON_INVALID*) bad "launch.json did not pass the check: left as it was (protection on no-op+key)" ;;
    esac
    $A shell 'rm -f /data/local/tmp/kit_ota.sh'
    ensure_keeper
    echo -e "\n  ${C_Y}Consequences:"
    echo "   * updatesd does NOT start at boot (cut out of launch.json): it does not pull OTA;"
    echo "     if something still gets through: applying -> no-op, the file is deleted,"
    echo "     no reboot into the update. And even a direct updater run will not pass"
    echo "     the signature check: the ota_script.pub key is swapped. The speaker cannot update."
    if [ "${PLAT:-plum}" = "yandexmidi" ] || [ "${PLAT:-plum}" = "cucumber" ]; then
      echo "   * (Midi: the OTA entry is apply_packed_ota from this same script, no fw_setenv;"
      echo "     the wrapper covers it too. Midi has no boot_to_recovery variable, that is normal.)"
    elif ! is_tested "${PLAT:-plum}" && [ "${PLAT:-plum}" != "?" ]; then
      echo "   * [${PLAT}] on Amlogic (Mini 3 Pro) Secure Boot and u-boot ENV are under an ALLOWLIST:"
      echo "     variables other than indication_brightness/silent do not change; the"
      echo "     boot_to_recovery switch may be absent; the device_ota_update.sh -> no-op wrapper"
      echo "     stays the MAIN protection: entry into recovery is blocked by the script itself."
    fi
    echo "   * patches in /system (the wrapper, the keeper line, the no-op itself) become immortal:"
    echo "     only an OTA could remove them, and OTA is blocked."
    echo "   * if you want to update: bash $0 --ota-on returns the speaker to stock."
    echo "     (first bash $0 --fortress-off so the wrappers are not counted as a modification).${C_0}"
  else
    info "restoring the OTA key + launch.json [yandex-micro-kit]"
    kit on
    $A shell 'rm -f /data/local/tmp/kit_ota.sh'
    if rexist "$QDIR/device_ota_update.sh.orig"; then
      $A shell "mv -f $QDIR/device_ota_update.sh.orig $QDIR/device_ota_update.sh && chmod 755 $QDIR/device_ota_update.sh"
      rexist "$QDIR/device_ota_update.sh" && [ "$($A shell "head -2 $QDIR/device_ota_update.sh" 2>/dev/null | grep -c FORTRESS)" = "0" ] \
        && ok "OTA UNBLOCKED: device_ota_update.sh is the original" \
        || bad "something did not restore: check by hand"
    else
      bad "no device_ota_update.sh.orig: there was no OTA block (nothing to enable)"
    fi
  fi
  $A shell 'mount -o remount,ro / 2>/dev/null; mount | grep " / "'
  rm -rf "$TMPD"
fi

# ----------------------------------------------------------------------------
# STATUS: show every toggle
# ----------------------------------------------------------------------------
if [ "$MODE" = status ]; then
  step "STATUS of toggles"
  adb_reconnect
  if $A shell id 2>/dev/null | grep -q uid=0; then
    ok "ADB root: yes ($($A shell id 2>/dev/null | head -1))"
    W="[$($A shell "head -2 $QDIR/activate_adb.sh" 2>/dev/null | grep -c FORTRESS)]"
    O="[$($A shell "head -2 $QDIR/device_ota_update.sh" 2>/dev/null | grep -c FORTRESS)]"
    [ "${W//[^0-9]/}" != "0" ] && echo -e "  ${C_G}[*]${C_0} adbd-fortress: ON (wrapper in place)" || echo -e "  ${C_Y}[ ]${C_0} adbd-fortress: off"
    [ "${O//[^0-9]/}" != "0" ] && echo -e "  ${C_G}[*]${C_0} OTA block: ON (Yandex cannot update)" || echo -e "  ${C_Y}[ ]${C_0} OTA block: off (stock updates)"
    $A shell "test -x /data/quasar/rootkeeper.sh && echo Y" 2>/dev/null | grep -q Y \
      && echo -e "  ${C_G}[*]${C_0} rootkeeper in /data: in place" || echo -e "  ${C_Y}[ ]${C_0} rootkeeper: missing"
    $A shell "grep -c rootkeeper $QDIR/onboot.sh" 2>/dev/null | tr -d '\r' | grep -qv "^0$" \
      && echo -e "  ${C_G}[*]${C_0} keeper auto-start in onboot.sh: listed" || echo -e "  ${C_Y}[ ]${C_0} keeper auto-start: missing"
    KEEP=$($A shell 'pid=$(ps | grep rootkeeper | grep -v grep | awk "{print \$1}" | head -1); [ -n "$pid" ] && echo "$pid" || echo NONE' 2>/dev/null | tr -d '\r')
    [ "$KEEP" != "NONE" ] \
      && echo -e "  ${C_G}[*]${C_0} keeper PROCESS: running (pid $KEEP)" \
      || echo -e "  ${C_Y}[!]${C_0} keeper PROCESS: NOT RUNNING (root alive, but no watchdog: run --fortress)"
    btr=$($A shell "fw_printenv boot_to_recovery 2>&1" 2>/dev/null | tr -d '\r')
    case "$btr" in
      *boot_to_recovery=1*) echo -e "  ${C_R}!!${C_0} boot_to_recovery=1: a reboot will go into recovery (see the OTA logic!)" ;;
      *boot_to_recovery=*)  echo -e "  ${C_G}[*]${C_0} boot_to_recovery=0 (normal)" ;;
      *) echo -e "  ${C_B}[..]${C_0} boot_to_recovery: no such variable (on some models, e.g. Midi, the OTA entry differs, that is normal)" ;;
    esac
    UPDS=$($A shell "grep -c -- '--updatesd' $QDIR/launch.json 2>/dev/null" | tr -d '\r')
    [ "${UPDS:-1}" = "0" ] \
      && echo -e "  ${C_G}[*]${C_0} updatesd in launch.json: CUT OUT (the updater does not start at boot)" \
      || echo -e "  ${C_Y}[ ]${C_0} updatesd in launch.json: alive (stock)"
    PUBS=$($A shell "if [ ! -f $QDIR/ota_script.pub.orig ]; then echo NOORIG; elif cmp -s $QDIR/ota_script.pub $QDIR/ota_script.pub.orig; then echo EQ; else echo DIFF; fi" 2>/dev/null | tr -d '\r')
    case "$PUBS" in
      DIFF) echo -e "  ${C_G}[*]${C_0} OTA signing key (ota_script.pub): swapped: an update will not pass the check" ;;
      EQ)   echo -e "  ${C_Y}[ ]${C_0} OTA signing key: stock" ;;
      *)    echo -e "  ${C_DIM}[..]${C_0} OTA signing key: no .orig (not blocked by this version)" ;;
    esac
  else
    bad "no ADB root: run the script without flags (or check :5555)"
    timeout 2 bash -c "echo > /dev/tcp/$COLUMN_IP/$ADB_PORT" 2>/dev/null \
      && echo -e "  ${C_Y}port :5555 open: adbd just went offline, try again${C_0}" \
      || echo -e "  ${C_Y}port :5555 closed: needs the DNS record + proxy + a speaker reboot (guide above)${C_0}"
  fi
fi

if [ "$MODE" = fortressoff ]; then
  step "FORTRESS-OFF: removing adbd self-protection (the OTA toggle is separate, left alone)"
  adb_reconnect
  $A shell id 2>/dev/null | grep -q uid=0 || { bad "no ADB root"; exit 1; }
  $A shell 'mount -o remount,rw / && mount | grep " / "'
  $A shell "[ -f $QDIR/activate_adb.sh.orig ] && { mv -f $QDIR/activate_adb.sh.orig $QDIR/activate_adb.sh && echo 'activate_adb restored'; } || echo 'no .orig: there was no wrapper'"
  $A shell "pkill -f rootkeeper.sh 2>/dev/null; sed -i '/rootkeeper/d' $QDIR/onboot.sh && rm -f /data/quasar/rootkeeper.sh && echo 'keeper removed (process+auto-start)'"
  $A shell 'mount -o remount,ro / && mount | grep " / "'
  ok "removed: deactivate works like Yandex again. OTA toggle: bash $0 --ota-on / --ota-off"
fi

# ----------------------------------------------------------------------------
# EXPORT: portable tar.gz of the lab, to hand to someone (for example with a Mini 3 Pro)
# ----------------------------------------------------------------------------
if [ "$MODE" = export ]; then
  step "EXPORT: building a portable lab kit (works on another PC without this machine)"
  need=""
  for f in station-root.sh server.py rules.json chain.pem leaf.key; do
    [ -s "$BASE/$f" ] || { bad "no $BASE/$f"; need="$need $f"; }
  done
  [ -n "$need" ] && { bad "the lab is incomplete:$need: finish it here first (bash $0)"; exit 1; }
  OUT="$HOME/yndx_export_$(date +%Y%m%d_%H%M%S).tar.gz"
  TMPD=$(mktemp -d)
  mkdir -p "$TMPD/yndx/mitm" "$TMPD/yndx/tools/platform-tools" "$TMPD/yndx/roots"
  cp "$BASE/station-root.sh" "$BASE/server.py" "$BASE/rules.json" "$BASE/chain.pem" "$BASE/leaf.key" "$TMPD/yndx/mitm/"
  [ -s "$Y/roots/aaa_root.pem" ] && cp "$Y/roots/aaa_root.pem" "$TMPD/yndx/roots/" \
    && ok "roots/aaa_root.pem attached (on another PC the chain verifies offline)"
  if [ -x "$ADB" ]; then
    cp "$ADB" "$TMPD/yndx/tools/platform-tools/" && ok "adb attached ($(du -h "$ADB" | awk '{print $1}')): no download needed"
  else
    info "no adb binary: on another PC the script downloads platform-tools itself (needs unzip/7z)"
  fi
  cat > "$TMPD/yndx/README-START.md" <<'RDM'
# Rooting a Yandex station: a lab on THIS PC (instructions for the reviewer)

What it is: the same automatic lab (quasar.yandex.net certs + proxy + menu).
Verified live: Lite 2 (plum) and Midi (YNDX-00054; in mDNS it is platform=cucumber,
in quasar/OTA it is yandexmidi). Midi was rooted on in-box 3.210.351.1.6: the layout
matched the disassembled OTA 0.369.1.50 (same adbd section of quasar.cfg,
adb_options.inc byte-for-byte): the path is the same; fortress and the OTA block are on it.
Pilot: Mini 3 Pro (Amlogic A4, Secure Boot).

## Running
1. Packages (Debian/Ubuntu):   sudo apt install python3 openssl dnsutils curl avahi-utils unzip
   (curl/openssl are usually present)
2. Unpacked: yndx/  ->  run:   bash yndx/mitm/station-root.sh     (menu by digits)
3. If YOU have different addresses:  ROUTER=<router ip> COLUMN_IP=<speaker ip> bash yndx/mitm/station-root.sh
   (default router 192.168.1.1, the speaker is found over mDNS)

## Order for an unfamiliar speaker (Mini 3 Pro and others): steps 0-8, the wizard leads
0. BEFORE root: menu item 5 (--ota-shield): a shield ON THE ROUTER against a fix firmware (the script
   prints commands for Keenetic/MikroTik/OpenWrt/pi-hole; voice/sync untouched, no lab needed).
1. Menu item 2 (status): is the speaker visible? which platform? (NOT verified = unverified firmware)
2. Menu item 1, the WIZARD: roots step by step and leads to the end. It prints the commands
   for the DNS record quasar.yandex.net -> <this PC> for YOUR router (Keenetic/MikroTik/OpenWrt/
   pi-hole, you add it) and WAITS: add the record and press Enter (r to recheck, q to quit).
   Then the wizard: brings up the :443 proxy -> asks you to power-cycle the speaker -> waits for :5555
   -> adb -> ROOT.
3. If :5555 does not open within 10 minutes, send the lab owner:
   tail -100 yndx/mitm/mitm.log   (and the file yndx/mitm/server.out)
   -> the log shows whether the speaker's syncd reached the proxy and what it got.
4. After root the wizard offers fortress + OTA block (default YES) and shows the status.
   On unverified firmware they require activate_adb.sh/device_ota_update.sh
   to be in the same place (the script refuses and tells you if they are not).
   Midi detail (cucumber/yandexmidi): same path and files (verified live); its OTA entry is
   apply_packed_ota from device_ota_update.sh, WITHOUT fw_setenv boot_to_recovery; the
   device_ota_update.sh -> no-op wrapper covers this entry too. Midi has no boot_to_recovery
   variable; the status prints "no such variable", which is normal.
   Mini 3 Pro detail: u-boot ENV under an allowlist (only indication_brightness/silent);
   the boot_to_recovery switch may not work, but the device_ota_update.sh -> no-op wrapper
   stays the main protection.
5. FIRST send the lab owner recon: menu item 6 (--backup, tar.gz) to verify the layout
   of unfamiliar firmware; fortress/OTA block (items 3/4) after the reply, if the wizard
   did not set them.
6. Status: menu item 2 (--status): fortress ON, OTA block ON, keeper in place.
7. Remove the DNS record from the router (the wizard reminds you of the commands): root and
   protection now live ON THE SPEAKER, the DNS record and proxy are not needed. Breakdown: menu item 8 (--router-off).
8. The OTA shield (step 0) can stay, it does no harm; remove it by deleting the same records.

## Protection from a fix firmware (important for an un-rooted speaker)
While the speaker is NOT rooted, Yandex can update it over OTA and close the vector.
Layers: (1) menu item 5 / --ota-shield: commands for YOUR router (Keenetic/MikroTik/
OpenWrt/pi-hole/dnsmasq): cut DNS delivery of the OTA hosts (quasar.s3.yandex.net,
*.svc.cdn.yandex.net); voice/sync are not affected. (2) While our proxy is in the chain, it
rewrites /check_updates to {"hasUpdate":false} (rules.json: check_updates_mode=block;
but updatesd can reach direct IPs past the proxy, the main layer is still --ota-off).
(3) After root: --ota-off, the strongest: no-op in device_ota_update.sh +
    swapped ota_script.pub signing key + updatesd cut out of launch.json.

## Privacy
- the kit holds the SECRET quasar.yandex.net cert key (leaf.key): only for your own network
  and your own devices; do not send it over an open channel without need;
- yndx/mitm/mitm.log may contain the speaker's OAuth token: do not publish it.
RDM
  tar -C "$TMPD" -czf "$OUT" yndx
  rm -rf "$TMPD"
  ok "done: $OUT ($(du -h "$OUT" | awk '{print $1}'))"
  echo "  Inside: yndx/mitm (station-root.sh+server.py+certs+rules.json),"
  echo "         yndx/tools/platform-tools/adb (if present), yndx/roots/aaa_root.pem (if present),"
  echo "         yndx/README-START.md: instructions for the reviewer."
  echo -e "  ${C_Y}Hand the archive to whoever will check the lab on their PC:"
  echo "  they unpack -> bash yndx/mitm/station-root.sh -> menu item 1 (WIZARD, runs to the end),"
  echo "  then send recon (item 6).${C_0}"
fi

echo -e "\n${C_Y}Tip: help for every command is menu item 9 or bash $0 --help${C_0}"
[ "$MODE" = shell ] && exec "$ADB" -s "$COLUMN_IP:$ADB_PORT" shell
