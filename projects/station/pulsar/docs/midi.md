# Midi (`cucumber`)

The maintainer's station, authoritative data. Hardware is on the
[wiki](https://hackalice.me/devices/station-midi/); only what it lacks is here
([AGENTS.md, "Documentation"](../AGENTS.md#documentation)). Zigbee is in
[zigbee.md, "Midi radio"](zigbee.md#midi-radio).

## Userland and storage

Userland aarch64, glibc 2.36; some firmware images have a 32-bit armhf userland, glibc 2.30.

## Audio

- Capture: `hw:0,2`, 8 channels @ 96 kHz, S16_LE: microphones 0-3, speaker reference 4-7.
- Playback: `speakers`; volume is the softvol "Master Playback Volume" on `speakers`.
- VQE: the `cucumber` preset: 4 microphones, 4 references, 96 kHz, chunk 3072 → 512 @ 16 kHz.
- Spotters: `alisa` is types 0, 3, 4; `command` is type 0.
- alsa-lib 1.2.10, versioned —
  [hardware.md, "alsa-lib: versioned and unversioned"](hardware.md#alsa-lib-versioned-and-unversioned).
- ALSA measurements: a dmix that ran dry and restarted loses ~60 ms of the next recorded samples,
  and `snd_pcm_delay` reports ~70 ms less than actually remains to play out.

## Buttons and microphones

- The hardware mute is a latch outside the SoC: the daemon has only inputs (`mute-switch`,
  `mute-key`), no output. With the latch, the PDM microphone channels 0-3 return steady zeros: the
  audio is cut in hardware, and software cannot turn the microphones on.
- So the HA command "Microphones: on" has no effect under the latch: the daemon publishes "off" back
  at once. Releasing the button also clears the software mute; after a press the microphones turn on
  only by the button, a hardware privacy guarantee.

## LEDs and clock

- In `/dev/fb0` (ring) and `/dev/fb1` (logo) the bytes are in B, G, R order.
- Clock brightness is set by the chip's `current`; the clock has no center dot.
