# Zigbee radio (Midi)

A reference for the Station Midi's Zigbee radio: the hardware, the external firmware and Yandex
bootloader, image formats, the flash map, the `state.conf` keys, and the specifics of the stack and
the deCONZ clients. It does not restate code: code behaviour is in the code, reasons in the docs.
Step-by-step work with the radio is the skill `zigbee-radio`; the rules for live stations are in
[stations.md](stations.md), "Zigbee radio".

On the Midi the radio runs pulsar's own firmware: either a network coordinator with the deCONZ
protocol for Zigbee2MQTT / ZHA, or a router in another network (for example Zigbee2MQTT). Where
things are:

- `../satellite/crates/pulsar-zbhci/` — transport: zbhci framing, the link with ACKs and retries,
  the reset/boot lines. Opening the tty and termios are in `../../packages/rust/home-linux/`.
- `../satellite/crates/pulsar-deconz/` — the deCONZ protocol: SLIP, checksum, parameters, the TCP
  server.
- `../satellite/crates/pulsar-zigbee/` — orchestration: roles, coordinator, router, flasher, service.
  The public types are re-exported in [`lib.rs`](../satellite/crates/pulsar-zigbee/src/lib.rs).
- `../radio/` — pulsar's firmware on the Telink Zigbee SDK (the commit is pinned in
  [`build.sh`](../radio/build.sh)). Building: ["Build"](development.md#build). The Telink RISC-V toolchain is downloaded from a Wayback Machine snapshot of
  2025-05-02: wiki.telink-semi.cn now redirects to its home page instead of the archive. The content
  is verified against `TC_SHA256`, the same archive that used to be on the wiki.

## Midi radio

- A Telink B91 (RISC-V) chip on `/dev/ttyS2`: 115200 8N1, no flow control.
- The reset and boot lines are exported by the `zb_control` kernel driver:
  `/sys/devices/platform/zigbee/zb-reset/value` (GPIOZ_11) and
  `/sys/devices/platform/zigbee/zb-boot/value` (GPIOZ_9). Both lines are active low: writing `1`
  asserts the line.
- The lines are driven only through these files, never by GPIO number. `/etc/init.d/S30zigbee` from
  other firmware builds uses raw numbers that on this kernel belong to other pins (475 = GPIOX_0,
  Wi-Fi SDIO).
- Measured: after a reset the application sends 0x8907 in about 0.3 s.

## zbhci framing

The framing is stock Telink zbhci. It is identical across all three firmwares: Yandex's gateway, and
pulsar's router and coordinator.

```
0x55 | type BE16 | len BE16 | xor(type, len, payload) | payload | 0xAA
```

- The firmware takes one frame per DMA buffer. Each frame is acknowledged with an ACK 0x8000
  `[type BE16][status][0]`; status 2 means an unknown type. The next frame can be sent only after the
  ACK.
- A parse error (start/end byte, length, xor) is answered by the SDK itself
  (`stack/hci/uart/hci_uart.c`): it sends the same 0x8000 with the error status. If the type could
  not be parsed, the ACK carries type 0xFFFF.
- All three firmwares answer 0x0900 with 0x8900
  `[version BE32][manufacturer BE16][image type BE16][size BE32]`. From this reply the host learns
  which firmware is running. Both pulsar firmwares also send
  0x8907 with four zero bytes once after every start; the host treats it as a radio boot.
- The ACK status of pulsar's firmwares: 0 accepted, 1 bad parameters, 2 unknown type, 3 busy.

## Yandex gateway firmware

- From the factory the radio runs `gateway.ybl` from `/system/vendor/quasar/zigbee/`. The file is
  `.ybl` format (see [".ybl images and the bootloader"](#ybl-images-and-the-bootloader)): manufacturer
  0x140A, image type 0x0580. It runs the network Yandex formed, on channel 12.
- This firmware's limits: it cannot read or set the network key, PAN ID and extended PAN ID; it
  passes APS frames only for endpoint 1; it keeps ZDO replies to itself. So pulsar does not use it.
- `ctl.sh disable` returns the radio to maind. maind rewrites `gateway.ybl` if the version from the
  0x0900 reply differs from its file. pulsar's image versions match no `gateway.ybl`, so after a
  pulsar image maind always restores its own firmware.

## .ybl images and the bootloader

- The `.ybl` format: a Telink image as the linker produced it. The size field at offset 0x18 holds
  the length without the trailer. After the image comes the trailer, a zlib CRC-32, LE. The packer is
  [`radio/ybl.c`](../radio/ybl.c).
- The image version is in the header at offset 0x02. The firmware family is identified by
  `version >> 24`: 0x15 is the Yandex gateway, 0x50 the pulsar router, 0x51 the pulsar coordinator.
- The bootloader is "Yandex Bootloader v1.0.02". It is resident, occupies flash 0–0x7FFF and is never
  overwritten. The application is linked at 0x20008000. Entering the bootloader:
  1. boot=1, reset=1, pause 100 ms, reset=0, pause 100 ms, boot=0.
  2. Send `\n`. A menu comes back, ending with the prompt `BL > `.
  3. `1` is an XMODEM upload, `2` runs the application.
- XMODEM: 128-byte blocks. If the receiver asks for `C`, CRC-16 is used, if NAK, a checksum. The last
  block is padded with byte 0x1A, then zeros. An EOT ends the transfer.
- This is maind's own update path (`ncpmgr`). pulsar's flasher repeats it.

## NV map

The radio flash is 1 MB. The map is shared across the three images. Each firmware keeps its own
network NV in its own place, so switching images keeps every network. pulsar's firmware NV sits
inside the gateway's OTA-staging area: the gateway writes there only when the host asks it to.

| area | addresses |
|---|---|
| Yandex bootloader | 0x0–0x7FFF |
| application (the last written image) | from 0x8000 |
| gateway OTA staging | 0x77000–0xE5FFF |
| router NV | 0xC0000–0xD7FFF (factory-reset counter 0xD6000, install code 0xD7000) |
| coordinator NV | 0xA8000–0xBFFFF (0xBE000, 0xBF000) |
| gateway NV | 0xE6000–0xFBFFF |
| calibration | 0xFE000 |
| MAC/IEEE (shared) | 0xFF000 |

The addresses are in [`radio/common/board_cfg.h`](../radio/common/board_cfg.h) and
`radio/*/version_cfg.h`.

## Roles and state.conf

The `state.conf` keys are a contract between versions. The file's general format is in
["state.conf and rolling back to .prev"](architecture.md#stateconf-and-rolling-back-to-prev).

- `zigbee_role=off|pulsar-coordinator|router`. The default is `off`. Any other value also reads as
  `off`, including `coordinator`, the Yandex gateway role in old builds.

  | `zigbee_role` | firmware | image |
  |---|---|---|
  | `off` | the radio is left alone | — |
  | `pulsar-coordinator` | pulsar coordinator (0x51) | `/data/pulsar/zigbee-coordinator.ybl` |
  | `router` | pulsar router (0x50) | `/data/pulsar/zigbee-router.ybl` |

  The images are placed on the station by install and updates. The asset names are in
  ["CI and releases"](development.md#ci-and-releases), the `/data/pulsar` layout in
  ["Install and station"](development.md#install-and-station).
- `zigbee_flash_failed=<version hex>` is the version of an image the radio did not accept. How pulsar
  uses this key is in the code: [`service.rs`](../satellite/crates/pulsar-zigbee/src/service.rs),
  `decide`.

## Router

The router (family 0x50) is a repeater in another network, for example Zigbee2MQTT or ZHA. The
firmware is [`radio/router/router.c`](../radio/router/router.c), the host side
[`router.rs`](../satellite/crates/pulsar-zigbee/src/router.rs).

Multi-byte fields are big endian, the IEEE addresses included. Commands other than 0x0900 go to the
SDK's own zbhci handler; the host uses three of them.

| Type | Direction | Payload | Meaning |
|---|---|---|---|
| 0x0002 | host to radio | none | start network steering (join) |
| 0x0005 | host to radio | none | leave the network and forget it |
| 0x0045 | host to radio | none | ask for the network state |
| 0x8045 | radio to host | network state, then `channel u8` | reply to 0x0045 |
| 0x8906 | radio to host | network state | steering succeeded |
| 0x8920 | radio to host | `event u8, status u8` | firmware event |

The network state is 23 bytes: `device type u8, MAC capability u8, on a network u8, PAN ID u16,
extended PAN ID [8], short address u16, IEEE address [8]`.

Events: 1, the stack started (status 0 means it rejoined its saved network, 1 means it has none);
2, steering failed (status is the SDK's BDB commissioning status); 3, the radio left the network
(status of the leave confirm).

## Coordinator

The coordinator (family 0x51) runs as an NCP: the stack and trust center run on the chip, and the
host chooses the network and gets every APS frame. The firmware is
[`radio/coordinator/coordinator.c`](../radio/coordinator/coordinator.c), the host side
[`coordinator.rs`](../satellite/crates/pulsar-zigbee/src/coordinator.rs). The deCONZ server port is
in ["Ports and test mode"](architecture.md#ports-and-test-mode).

Multi-byte fields are little endian, the IEEE addresses and extended PAN ID included. Only the ACK,
0x0900 and 0x8900 keep the big-endian order of the shared framing.

Commands from the host. Every one is acknowledged; the last column is what follows the ACK.

| Type | Payload | Result |
|---|---|---|
| 0x0A00 get network | none | 0x8A00 |
| 0x0A01 form network | `channel u8 (11..26), PAN ID u16, extended PAN ID [8], network key [16], IEEE address [8], frame counter u32, update id u8` | 0x8A00 at once and again when forming ends; busy on a network, while forming or scanning |
| 0x0A02 erase network | none | the radio resets to factory state and sends 0x8907 |
| 0x0A03 permit joining | `seconds u8` (0 closes, 255 leaves it open) | event 3 |
| 0x0A04 endpoint | `endpoint u8, profile u16, device u16, version u8, n_in u8, in clusters u16[n_in], n_out u8, out clusters u16[n_out]` | none; `endpoint u8, 0xFF` removes it |
| 0x0A05 change channel | `channel u8 (11..26), update id u8` | broadcast to the network, then 0x8A00 after the switch 10 s later; needs a network |
| 0x0A06 energy scan | `channel mask u32, duration u8 (0..14)` | 0x8A06; busy during a scan or a pending channel change |
| 0x0A10 APS data | `handle u8, mode u8, destination, profile u16, cluster u16, source endpoint u8, tx options u8, radius u8, length u8, data` | 0x8A10 with the same handle |

- Form network: an all-zero key makes the radio choose one, an all-zero IEEE address (or the factory
  one) restores the factory address, PAN ID 0xFFFF is random. The frame counter is only ever raised.
- Endpoint: at most 32 clusters in total; the same endpoint number replaces the earlier descriptor.
- APS data `mode`: 1 is a group (`destination` = `group u16`), 2 a short address (`address u16,
  endpoint u8`), 3 an IEEE address (`address [8], endpoint u8`). At most 16 requests are in flight; a
  request without a confirm frees its place after 60 s. An energy scan without a result ends with an
  error after the same time.
- Pulsar repeats the version request every 2.5 s and rewrites the radio only after 10 s without an
  answer. The router repeats its network info request every 5 s. A tty or a deCONZ port that cannot be
  opened is tried again every 60 s.

Messages from the radio:

| Type | Payload |
|---|---|
| 0x8A00 network state | `state u8 (0 none, 1 forming, 2 up), last BDB status u8, channel u8, PAN ID u16 (0xFFFF without a network), extended PAN ID [8], IEEE address [8], short address u16 (0xFFFE without a network), update id u8, network key [16], key sequence u8, frame counter u32` |
| 0x8A06 energy scan result | `count u8`, then `channel u8, energy u8` for each scanned channel |
| 0x8A10 APS confirm | `handle u8, APS status u8` |
| 0x8A11 APS indication | `destination mode u8, destination u16, destination endpoint u8, source mode u8, source (u16, or [8] in mode 3), source endpoint u8, profile u16, cluster u16, LQI u8, RSSI i8, security u8, length u8, data` |
| 0x8A20 event | `event u8`, then its fields |

Events: 1, a device joined (`short address u16, IEEE address [8], parent IEEE address [8], join
status u8`); 2, a device left (`IEEE address [8], rejoin u8`); 3, the join window changed
(`seconds u8`).

## The libzb_coordinator.a stack

The stack ships as a prebuilt library `libzb_coordinator.a`, without sources. The facts below are
verified from the disassembler — objdump from the Telink toolchain.

- Network formation takes the PAN ID from the NIB (`NWK_NIB().panId`); 0xFFFF means random. If the
  same PAN ID is heard on the channel, the stack leaves it. The stack ignores
  `TL_ZB_ASSOCJOIN_PERMIT_PANID`.
- `bdb_networkFormationStart` returns the BDB state. If formation began, it is FORMATION.
- `zb_preConfigNwkKey` also flags the key as pre-configured (`ss_ib.preConfiguredKeyType` NWKKEY).
  After that the trust center never hands out the key, and joining devices retry association forever.
  So the key is set through `ss_zdoNwkKeyConfigure` + `ss_zdoUseKey`.
- By default BDB has `tcRequireKeyExchange` on. With it the network drops Zigbee 1.2 devices that
  never update the link key. BDB restores this value on every one of its inits.
- Erasing (`zb_resetDevice2FN`) restarts the APS counter and regenerates the factory IEEE. On boot
  the stack restores the frame counter from NV, incremented by 1024.
- `af_dataCnfHandler` sends confirmations only for endpoint 0 and registered endpoints.
- `rf_setChannel` also writes `g_mac_pib->phyChannelCur`, which the stack saves to NV.

## deCONZ clients

External-client behaviour the deCONZ server is tuned to
([`server.rs`](../satellite/crates/pulsar-deconz/src/server.rs)):

- zigpy-deconz (ZHA) with ConBee III firmware 0x26780900 and protocol 0x0106 scans energy via ZDO to
  the coordinator. It does not use update_neighbor, the watchdog TTL or source routes there.
- If the host (zigpy, zigbee-herdsman) is told "no network", it forms a new one, which erases the
  radio.
- zigbee-herdsman writes endpoint 0xF2 into slot 1.
- zigbee-herdsman sends NWK_addr_req in NWK addressing mode but with an IEEE address. So the payload is
  6 bytes longer than declared.
