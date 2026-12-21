# Lite 2 (`plum`)

The maintainer's station, authoritative data. Hardware is on the
[wiki](https://hackalice.me/devices/station-lite2/); only what it lacks is here
([AGENTS.md, "Documentation"](../AGENTS.md#documentation)).

## Userland and storage

- `/data` → `/bkupgrade/data` (ubifs, ~81 MB free; on ubifs a rename reaches the flash before
  unsynced data).
- rootfs ubifs ro, 87% full.

## Audio

- Capture: `hw:0,1`, 8 channels @ 48 kHz (the `multi_capture_raw` layout from `/etc/asound.conf`):
  microphone 0 is channel 0 (= 1), microphone 1 is channel 2 (= 3), the speaker feedback is channel
  6 (as a VQE reference it leaves ~25-30 dB less echo than channel 4); channels 4/5 carry only the
  start transient.
- The PDM capture buffer is at most 2048 frames (~42 ms at 48 kHz): reading capture together with
  VQE on one thread overflows it. A few overflows an hour (`capture: Broken pipe, recovering`)
  remain even with a separate read thread, as expected.
- Playback: `speakers`; volume is the softvol "Master Playback Volume" on `speakers`. `speakers`
  creates `/etc/init.d/S45amplifier-settings` (`/tmp/asound-vol.conf`).
- VQE: the `plum` preset: 2 microphones, 1 reference, 48 kHz, chunk 1536 → 512 @ 16 kHz; outputs 1,
  2, 4, 6, 8, 9. Output 9 (`VQE_OMNI_WITH_GAIN`) is output 6 x 50 (+34 dB, the preset's
  `omniChannelGainCoefficient`). HA receives output 6 with "Microphone gain"; the default 34 dB is
  the same level output 9 gave.
- Spotters: `alisa` / `yandex` are types 0 and 4 (1 channel each); `command` is type 0. The models
  in `spotter_models/` are tuned for plum.
- alsa-lib 1.2.1.2, unversioned —
  [hardware.md, "alsa-lib: versioned and unversioned"](hardware.md#alsa-lib-versioned-and-unversioned).

## LEDs and clock

- Ring: `/dev/fb0` "YNDX LED ring" 3x1, 24 bpp, bytes B, G, R; sysfs `plum:<color>:ring1..3`; no
  logo.
- The `led_ring_fb` trigger scales each channel on the way to the LEDs. The sysfs `brightness` shows
  the framebuffer value multiplied by about 0.36 (red), 0.23 (green) and 0.2 (blue), capped at 63.
  So ring colors checked through sysfs match the Midi's only after this correction.
- Clock: `plum:white:clock<SEG><pos>`: A-G x 0-3, colon `DH`+`DL`; `H0..3` and `DEGREE` are off
  (`quasar.cfg` `/leds/clock`); `DM` is the center dot at segment g height, an extra LED of the 35
  stock patterns [inference: the position is estimated by eye, unconfirmed]; brightness is the
  segment's `brightness`, 0-255.

## Buttons and microphones

- Buttons: `aw9610x`: 582 action, 115/114 volume.
- Microphone off: input `gpio-keys`: `SW_MUTE_DEVICE` (+ `KEY_MUTE`).
- Light sensor: `ltr308als01` (iio).
