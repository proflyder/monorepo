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
  The crate map and internal API are in the module doc of
  [`lib.rs`](../satellite/crates/pulsar-zigbee/src/lib.rs).
- `../radio/` — pulsar's firmware on the Telink Zigbee SDK (the commit is pinned in
  [`build.sh`](../radio/build.sh)), Apache-2.0 (see
  [`common/board_cfg.h`](../radio/common/board_cfg.h)). Building: the header of
  [`../radio/build.sh`](../radio/build.sh) (system requirements) and ["Build"](development.md#build)
  (host tools). The Telink RISC-V toolchain is downloaded from a Wayback Machine snapshot of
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
  which firmware is running. The shared messages of pulsar's firmwares (0x8907, 0x0900, ACK) are in
  the header of [`radio/common/pulsar_hci.h`](../radio/common/pulsar_hci.h).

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

The router (family 0x50) is a repeater in another network, for example Zigbee2MQTT or ZHA. The zbhci
commands and firmware events are in the header of [`radio/router/router.c`](../radio/router/router.c),
the host side in [`router.rs`](../satellite/crates/pulsar-zigbee/src/router.rs).

## Coordinator

The coordinator (family 0x51) runs as an NCP: the stack and trust center run on the chip, and the
host chooses the network and gets every APS frame. The commands are 0x0Axx / 0x8Axx, with multi-byte
fields little endian. The frame layouts are only in the header comment of
[`radio/coordinator/coordinator.c`](../radio/coordinator/coordinator.c), the host side in
[`coordinator.rs`](../satellite/crates/pulsar-zigbee/src/coordinator.rs). The deCONZ server port is
in ["Ports and test mode"](architecture.md#ports-and-test-mode).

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
