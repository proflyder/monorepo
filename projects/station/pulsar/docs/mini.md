# Mini (`yandexmini`)

First generation. Contributor data, not re-verified: PR
[#35](https://github.com/Morvex885/pulsar/pull/35) (devqcf). Hardware is on the
[wiki](https://hackalice.me/devices/station-mini/); only what it lacks is here
([AGENTS.md, "Documentation"](../AGENTS.md#documentation)).

## Userland and storage

- `amlogic-dt-id = axg_s420_v03` is the Amlogic S420 reference board id, not Yandex-specific: it
  alone does not identify a Mini, so detection needs a second signal
  ([development.md, "Install and station"](development.md#install-and-station)).
- 32-bit armhf userland, glibc 2.23.
- `/data` → `/bkupgrade/data` (ubifs, ~61 MB free).

## Audio

- Capture: `hw:0,2`, 8 channels @ 48 kHz, S32_LE with right-justified 24 bits (shift by 8 to reach
  16 bits for VQE): microphones 0-3, speaker references 6/7; channels 4/5 carry a large DC offset
  (`micUnknownChannels` in `quasar.cfg`) and do not go into VQE.
- Playback: `mini`: the `minidmix` dmix over `hw:0,0` from
  [`../satellite/deploy/asound.conf`](../satellite/deploy/asound.conf) (`/data/pulsar/asound.conf`
  on the station). `hw:0,0` is the only output, whose loop reaches capture channels 6/7.
- Volume: there is no ALSA master that would attenuate the output.
- The output gate is only `/sys/class/tdm_state/amp_table` = 1: the amplifier is open (the
  `spk_mute` GPIO is high, `SPK mute` reads as on). It is set this way right after the stock firmware
  boots, and the Yandex stack does not change it while playing. The driver zeros `amp_table` on PCM
  close, including when dmix closes `hw:0,0` after the last client leaves. A gate opened after the
  output already started gives sound after about 2 s
  ([#74](https://github.com/Morvex885/pulsar/issues/74)).
- `SPK mute` mutes, as the name says, though it reads as on with the amplifier open: writing 1 gives
  `spk_mute_set: mute flag = 1` in dmesg, lowers the `spk_mute` GPIO and resets `amp_table` to 0
  ([#68](https://github.com/Morvex885/pulsar/pull/68)). So pulsar does not touch this write.
- `aux_amp`: the data conflicts. Per #68 writing 1 raises `aux_amp_mute` and resets `amp_table`, and
  after boot `aux_amp` = 0; in #74 writing `aux_amp` = 1 after `amp_table` did not mute; in #35, idle
  under the author's C++ daemon (`v0.4.3-mini1`), `aux_amp` = 1. pulsar writes only `amp_table`.
- VQE: the `yandexmini` preset: 4 microphones, 2 references, 48 kHz, chunk 768 → 256 @ 16 kHz.
- VQE outputs on commands in HA (measurements
  [#78](https://github.com/Morvex885/pulsar/pull/78)): `VQE_OMNI_WITH_GAIN` has about a third of its
  samples saturated, background −13…−19 dBFS, STT confuses words; `VQE_OMNI` has no saturation,
  background around −45 dBFS, speech around −20 dBFS. HA receives `VQE_OMNI`; because the gained
  output clips, set "Microphone gain" to 0 here (the default 34 is the other models' former level).
- Spotters: the same firmware models; not measured.
- alsa-lib is versioned, `/system/vendor/quasar/libs/libasound.so.2`, outside the loader's search
  path.

## Buttons and microphones

- Buttons: `adc_keypad`: only `KEY_MUTE` 113; there is no touch action button or volume buttons.
- There is no hardware microphone off: the button only sends `KEY_MUTE`.

## Verified

The #35 author on their own station (before the PR rework): wake word → HA Assist, ring control, TTS
through the speaker, ESPHome connection, Sendspin without xruns.

ART7182 ([#68](https://github.com/Morvex885/pulsar/pull/68)) on a YNDX-0004, build 0.5.3 with an
`amp_table`-only gate: Assist answers and announcements play through the speaker.

## Not verified

- After the PR rework the maintainer had no Mini hardware: the `>> 8` shift on real capture
  (`frontend_probe --record`), the RUNPATH of `libquasar_gstreamer.so`, the full cycle on the
  speaker.
- The ring animation direction relative to the stock one (zone order on the
  [wiki](https://hackalice.me/devices/station-mini/)) was not checked on the speaker.
- Pre-roll: not measured.
- The `KEY_MUTE` button (software microphone off), software volume and the output gates.
- Install via `pulsar-install` (with `/data/pulsar/asound.conf`) and autostart after a reboot.
