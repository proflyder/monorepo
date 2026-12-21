# Mini 2 (`station-mini2`)

Contributor data, not re-verified: PR [#9](https://github.com/Morvex885/pulsar/pull/9) (ste4ik,
firmware 0.369) and the speaker from issue [#38](https://github.com/Morvex885/pulsar/issues/38)
(firmware 0.372; data in PR [#43](https://github.com/Morvex885/pulsar/pull/43)). Hardware is on the
[wiki](https://hackalice.me/devices/station-mini2/); only what it lacks is here
([AGENTS.md, "Documentation"](../AGENTS.md#documentation)).

## Userland and storage

- Userland armhf, glibc 2.30.
- `/data` → `/bkupgrade/data` (ubifs, ~20 MB free); rootfs 83% full.

## Audio

- Capture: `default` (multi from `/etc/asound.conf`), 6 channels @ 48 kHz: PDM microphones 0-3 from
  `hw:0,1` (channels 0/2/4/6), the amplifier TDM loop 4-5 from `hw:0,0`.
- Playback: `default` (softvol `Master` over `dmix_spk_plug` → `hw:0,0`); there is no `speakers` PCM.
- Volume: the `Master` control on `default`; `set_volume.sh` is `amixer set 'Master' <percent>%`,
  so the curve is linear in percent.
- VQE: the `yandexmini_2` preset: 4 microphones, 2 references, 48 kHz; chunk not recorded.
- Spotters: the same `spotter_models/` archive as the Lite 2; not measured.
- alsa-lib 1.2.1.2, unversioned —
  [hardware.md, "alsa-lib: versioned and unversioned"](hardware.md#alsa-lib-versioned-and-unversioned).
- The 0.369 firmware GStreamer has no MP3 decoder; the stock earcons are `.opus`
  (`common/volume_sound.opus` [inference: the file's presence on the station is unconfirmed]).

## LEDs and clock

- Clock: per `quasar.cfg` (`/leds/clock`) the colon is `PLUS1`+`PLUS2`, with `DEGREE` and `MINUS`
  off.
- The clock and light sensor are not on every speaker:
  - the #9 speaker (0.369): the clock chip fails the probe (`register write to 0x4F failed (error
    -6)`; −6 is ENXIO, the chip did not answer on the bus), no light sensor (conflicts with the
    wiki);
  - the #38 speaker (0.372): a panel (28 segments) and an `ltr308als01` sensor
    (`in_intensity_input` = raw / 120, no `/etc/light-sensor.conf`).

  [inference: the #9 speaker is a clockless variant: per the wiki the Mini 2 ships with and without a
  clock, and the clock works on 0.369 firmware.]

## Buttons and microphones

Data from the #9 speaker (0.369).

- Microphone off has no evdev switch: the button sends no events (`sar0_pad0` gives only 582/115/114).
  The state is GPIOZ_3 (global 414, pull-up, active low); maind polls this GPIO.
- The button does not latch, but the microphone circuit remembers the state: while the microphones
  are off, GPIOZ_3 reads 0 and holds that level between presses, so the level is the state. GPIOZ_8
  (419) only pulses high during a press. A press does not update `data/is_speaker_muted`, so that
  file is not usable as the state.

## Verified

- Before the Rust port, with the #9 C++ daemon: loading the VQE preset and capture, wake word → HA
  pipeline → TTS, playback through the firmware's 32-bit GStreamer on `default`, Sendspin with Music
  Assistant, the ring, touch buttons, volume, microphone off via GPIO, and `pulsar-install` end to
  end.
- The Rust daemon ran on the #38 speaker (0.372, a build before v0.5.2): the clock lights
  (`clock: 28 segments, 2 colon LEDs`), the time comes from HA.

## Not verified

- Spotter quality.
- Pre-roll: not measured.
- On the Rust daemon: audio, the ring, buttons, microphone off, install and autostart after a reboot.
- Clock brightness adjustment by the sensor: v0.5.2 did not run on the Mini 2
  ([#43](https://github.com/Morvex885/pulsar/pull/43)).
