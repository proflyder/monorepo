# pulsar

Yandex Station Midi, Lite 2, Mini 2, Mini 3 and the first-generation Mini as a local voice
satellite and smart speaker for [Home Assistant](https://www.home-assistant.io/), without the
Yandex cloud.

| Model | Codename | Status | Model data |
|---|---|---|---|
| Station Midi | `cucumber` | verified by the maintainer | maintainer's speaker |
| Station Lite 2 | `plum` | verified by the maintainer | maintainer's speaker |
| Station Mini 2 | `station-mini2` | experimental, see [Mini 2](#mini-2) | contributors: [#9](https://github.com/Morvex885/pulsar/pull/9), speaker from [#38](https://github.com/Morvex885/pulsar/issues/38) |
| Station Mini 3 | `bergamot` | experimental, see [profile](https://github.com/Morvex885/pulsar/blob/main/docs/mini3.md) | contributor: [#30](https://github.com/Morvex885/pulsar/pull/30) |
| Station Mini | `yandexmini` | from contributor data, see [Mini](#mini) | contributor: [#35](https://github.com/Morvex885/pulsar/pull/35) |

> **Ricardo fork:** this checkout is a separate Rust profile for our Midi.
> The base is upstream `v0.9.0` (earlier `v0.7.0`, `v0.6.2`, `v0.6.1` and `v0.5.4`); the speaker runs
> fork releases `v0.5.10NN`, then computed `v0.6.NNN` (see `RICARDO.md`).
> From upstream `v0.6.2` come the "Wake sound" and "Clock colon blink" switches
> (`wake_sound` / `clock_colon_blink` in `state.conf`) and the local-command window only for a
> wake-word dialog (#61); the fork handles STT stop words its own way (see below and `RICARDO.md`).
> These entity keys are 42/43, because upstream keys 39/40 are taken by "Follow-up duration" and
> "Announcement volume".
> From upstream `v0.7.0` come the listening-start cue on dialog continuation and after
> `start_conversation` (#91), signing the active phrase as `wake_word_phrase` on a voice start
> (#95), and the Bluetooth speaker mode (#96, continuing #89), with fork differences: entity keys
> 44-46, the voice command via HA's recognized text after "Ricardo", Midi only (see
> [Bluetooth speaker mode](#bluetooth-speaker-mode)). Lite 1, the Station 2 indication and the
> activation phrases from firmware models are not ported to the fork (see `RICARDO.md`).
> From upstream `v0.8.0`-`v0.9.0` comes the Assist waiting sound (#108, #118, the "Thinking sound"
> entity, key 49). The Assist response gain (#106, #119, "Assist response gain") is not taken: a
> single "Announcement volume" sets the speech volume, never louder than music.
> The Home Assistant integration, localization, HA release notes and `pulsar-meta` are not ported
> (reasons in `RICARDO.md`).
> Differences, build and acceptance boundaries: [`RICARDO.md`](RICARDO.md).

Instead of the stock Yandex stack (`maind`), a small native daemon runs on the speaker. It talks to
Home Assistant over the ESPHome Native API and appears in HA as an ordinary ESPHome device. For
[Music Assistant](https://music-assistant.io/) it is also a native
[Sendspin](https://www.sendspin-audio.com/) player.

The speaker hardware is used in full, through the firmware's own facilities:

- **"Alisa" / "Yandex"** is the stock Yandex activation-phrase model and the stock noise and echo
  cancellation (VQE) over the speaker microphones (Midi 4, Lite 2 2, Mini 2 4, Mini 3 3, Mini 4),
  subtracting the speaker's own output.
- **Local voice commands** ("стоп", "громче", "тише", "продолжи" and so on) run on the speaker
  itself, without HA and without "Alisa" (the stock Yandex command model). These are functional
  Russian command phrases the firmware model recognizes.
- **The nearest speaker answers:** if several pulsar speakers hear "Alisa", the one that heard it
  loudest answers.
- **Speakers:** HTTP streams play through the firmware's GStreamer, volume through ALSA.
- **LED ring, clock, buttons, microphone switch, light sensor** by model; the Mini lacks some of
  them (see [Mini](#mini)).
- **Bluetooth speaker mode (Midi, experimental):** music from a phone over A2DP through the stock
  BlueZ and BlueALSA, controlled on the speaker and in HA (see
  [Bluetooth speaker mode](#bluetooth-speaker-mode)).
- **Zigbee (Midi, experimental):** the speaker's built-in Zigbee module, on pulsar's own firmware,
  works as a full coordinator for Zigbee2MQTT and ZHA (like a ConBee USB stick) or as a router in
  an existing network (see [Zigbee](#zigbee-midi)); Zigbee runtime is off in the Ricardo profile.

No proprietary Yandex library is distributed in the repository: the daemon loads them from the
speaker at run time.

> This project is not affiliated with Yandex. Whatever you do with the device, you do at your own
> risk.

## What appears in Home Assistant

Unless noted, an entity exists on all models. The clock (all entities and `clock_show_*` actions)
is on Midi and Lite 2, and on Mini 2 and Mini 3 if the panel is found at start; the Mini has no
clock. The light sensor is on Midi, Lite 2 and Mini 3, and on Mini 2 if found at start. "Clock auto
brightness" needs a clock and a successfully opened sensor. The hardware microphone switch is on
Midi, Lite 2, Mini 2 and Mini 3. What the Mini has and lacks is in [Mini](#mini).

| Entity | What it does |
|---|---|
| Assist satellite | Voice assistant: activation phrases "Alisa" / "Yandex", timers, announcements (`assist_satellite.announce`), dialog continuation |
| Media player | Media and TTS playback, volume, mute (full silence: music, answers, announcements and speaker sounds); on a network drop the stream reconnects (3 attempts) from the same point; visible in Music Assistant through the "Home Assistant" provider |
| Switch "Microphones" | Microphones: on means the speaker listens, off means it does not (mute from HA or by the case button). The entity was formerly "Mute microphones" with the opposite polarity. "Off" sets the HA mute, "on" clears it unless the button mute is active. While the button holds the mute, "on" from HA has no effect: the speaker reports "off" at once. If the microphones are off only from HA, the mute button must be pressed twice: the first press enables the button mute, the second clears it and the HA mute too (Mini: see [Mini](#mini)) |
| Switch "Clock on display" | Clock on the front panel |
| Switch "Clock colon blink" | The colon blinks while the time is shown; on by default. Off keeps the colon lit |
| Switch "Clock auto brightness" | Clock brightness from the light sensor: illuminance maps to a level on a perceptual curve (like the ring dimming), so at dusk the clock is darker than on a linear curve and in the dark it nearly goes out, while in bright light it is full. Off keeps the clock at the "Clock brightness" level at any light |
| Number "Clock brightness" | Clock brightness (with auto brightness on, the upper bound, dropping by sensor in the dark; with it off, the level as is) |
| Text "Clock text" | Custom text on the clock (up to 64 chars): Latin, digits, approximate Cyrillic; `:` lights the colon. Up to 4 chars are centered, longer runs as a marquee around the ring until cleared |
| Select "Clock face" | Faces on the clock (Smiley, Sad, OwO, >w< and others) and the Blink / All faces animations; text and face replace each other |
| Number "Clock text speed" | Marquee speed, ms per step (100-2000) |
| Select "Clock music" | Music on the clock during playback: Off (default) / Levels, where each digit shows a level (lower, middle, upper segment) from two adjacent spectrum bands, scaled to how those bands moved over the last seconds (so changes show rather than the song's overall timbre); the time appears periodically. A set "Clock text" or "Clock face" hides "Clock music". Same source as "Music visualization" |
| Actions `clock_show_text` / `clock_show_face` | `esphome.<device>_clock_show_text` (`text`, `seconds`) and `…_clock_show_face` (`face`, `seconds`): briefly show text or a face over "Clock text" / "Clock face"; `seconds` ≤ 0 means one marquee pass or 5 s, max 3600; empty clears the show |
| Light "Ring" | The ring as an ordinary lamp: color, brightness, transitions (up to 60 s), effects Rainbow, Breathe, Color loop, Comet, Twinkle, Fire, Aurora, Lava lamp, Candle, Night light, the same on all models (Midi 24 LEDs, Lite 2 3, Mini 2 / Mini 3 / Mini 6); with a light sensor, the ring and logo dim in the dark |
| Select "Music visualization" | Light show during playback: Off / All styles (default: Spectrum → Pulse → Disco → Polar in a loop) / Spectrum / Pulse / Disco / Polar. Source is the Sendspin visualizer (Music Assistant) if the server sends it, otherwise the spectrum of what the speaker itself plays. The "Ring" lamp, when on, takes priority over the light show |
| Number "LED speed" | Effect and light-show speed, 0.25-4x |
| Number "Announcement volume" | The lower bound of `assist_satellite.announce` and assistant-answer (TTS) volume on the same curve as the main volume: 0-100% in steps of 5, default 0%. Speech is no quieter than the main volume and no quieter than this value, within the channel's full scale. On the Midi (hardware volume) the channel cannot exceed the master, so speech plays at the main volume. Music during speech is ducked at least 12 dB below the speech. The main volume, earcons and the timer ring do not change. Persisted across restarts |
| Switch "Wake sound" | The listening-start sound after the activation phrase, on the action button, on dialog continuation and after `start_conversation` (if it does not interrupt an announcement or a closing cue); on by default. Turn it and "Voice indication" both off and the speaker starts listening without sound or indication |
| Number "Microphone gain" | Gain applied to the request audio before sending to HA, 0-40 dB in steps of 1, default 34 (the former level; on Midi and Lite 2 output 9 = output 6 x 50), so an update does not change the STT stream. HA receives the stock main recognition channel (`VQE_OMNI`); on Mini 1, where the gained channel clips, set 0. Takes effect at once, clearing the pre-roll on change; persisted across restarts |
| Number "Follow-up duration" | How long to wait for the next utterance when HA continues the conversation after an answer: 0-10 s, default 10; 0 means do not listen for a continuation |
| Switch "Voice indication" | Show "listening / thinking / answering" on the ring and clock (error and timer ring are always shown) |
| Select "Case color" | Color correction for the case fabric (stock-firmware matrices from `/system/vendor/quasar/ledconfigs`); None means no correction; if there are no matrices (the Mini has none, and on some Mini 2 firmware the directory is empty), the entity is not published, on any model |
| Action `led_show` | `esphome.<device>_led_show` (`effect`, `color`, `seconds`): briefly show an effect (or a solid color with an empty `effect`) in color `#RRGGBB` (empty means white) at full brightness over the lamp and light show; the speaker's transient cues (volume, assistant, timer, the brief microphone-switch cue) show over it; `seconds` ≤ 0 means 5 s, max 3600; empty `effect` and `color` clear the show |
| Binary sensor "Hardware mic mute" | The hardware microphone switch on the case (none on the Mini): `on` means the microphones are off by the button. The latch cuts the microphone audio in hardware; software cannot turn them on. So after a button press only the button turns them back on, a hardware privacy guarantee; HA and the app show the reason |
| Sensor "Illuminance" | Light sensor, lux |
| Event "Button" | For automations: `volume_up`, `volume_down`, `action`, `action_long` (none on the Mini) |
| Button "Restart" | Restart the daemon on the speaker |
| Update "Firmware" | A new pulsar version from GHCR: "Install" in HA (see [Update from Home Assistant](#update-from-home-assistant)) |
| Switch "Auto update" | Install new versions automatically (off by default) |
| Switch "Nearest station answers" | The nearest speaker answers (off by default; enabled separately in the Ricardo profile, see [Several speakers](#several-speakers)) |
| Switch "Command right after wake word" | A command spoken immediately after the activation phrase, with no pause ("Alisa what time is it"), does not lose its start: the audio right after the phrase goes into the request, its length tuned so the phrase itself does not reach recognition. On by default; turn it off if a piece of "Alisa" / "Yandex" appears in the request text (the audio after the trigger is not lost either). Not on the Mini: its length is not measured |
| Switch "Bluetooth speaker" | Allows incoming Bluetooth audio; a new pairing opens for two minutes (see [Bluetooth speaker mode](#bluetooth-speaker-mode)). Present only if the incoming A2DP path was verified at start |
| Action `bt` | `esphome.<device>_bt` (`action`): `on` / `off` are the same as "Bluetooth speaker"; `play`, `pause`, `stop`, `next`, `prev` are AVRCP commands to the connected phone |
| Diagnostics | "Wi-Fi signal" (dBm), "Uptime", "IP address", "Version", "Bluetooth" (incoming Bluetooth audio state, if the mode is available) |

The clock's time zone comes from Home Assistant. The daemon log is visible in HA (ESPHome device
logs). Several clients can connect at once (up to 4), for example HA and the ESPHome Dashboard; the
voice pipeline is served by the last client that subscribed to it, and when that one disconnects or
unsubscribes, the previous one again (usually HA).

"Follow-up duration" is persisted. It counts from when HA started listening for a continuation; if
you speak, the wait is cleared and the utterance is not cut. With no answer the conversation ends
quietly, without a ring error. The timeout applies when HA decides where speech begins; with a
recognizer that decides the phrase end itself (for example HA Cloud STT v2 from Labs) the setting
only enables or disables continuation. 0 closes an already-open wait too.

Timers: the clock shows the countdown of the nearest running timer (if all are paused, the one with
the least remaining); it shows instead of `clock_show_*`, "Clock text" and "Clock face", and short
animations (pause, track change) briefly override the countdown. If HA does not advance the dialog
(30 s listening or 120 s processing with no events), the speaker ends it and shows a ring error.

Clock text and face are not persisted (after a restart, the time), while speed and "Clock music"
are. The "Clock on display" switch turns everything off except the Sendspin pairing code.

### Buttons and indication

- **Action button:** a short press starts a dialog without the activation phrase; while the speaker
  listens or waits for an answer, it cancels the dialog; during an answer, it interrupts it; on a
  timer ring, it turns it off. A long press only sends an event to HA.
- **Volume +/−:** step 5% (from an intermediate volume, to the nearest step); the level shows on the
  ring and on the clock (if present), with the stock click; the same click on "louder" / "quieter".
  There is no click when the level does not change (0% or 100%), while the speaker listens or
  answers, during an announcement or timer ring, and on a volume change from HA or Music Assistant.
  On Midi, Lite 2, Mini 2 and Mini 3 the volume scale matches the stock firmware: 5% is one of its
  steps, 10% in HA equals "1" on Alisa (Mini: see [Mini](#mini)).
- **Ring:** animations in the stock Alisa style (same colors and rhythm, redrawn): listening,
  thinking, answering, error, timer ring, timer start (green dots fade over 15 s), volume.
  Microphone off: on Midi a red wave along the strip and a red logo; on Lite 2, Mini 2 and Mini 3 a
  flash then a steady dim red; on Mini a red ring. On every model but Midi this red overrides the
  "Ring" lamp and the light show but yields to the speaker's transient cues (volume, assistant,
  timer, `led_show`). A red flash after "Alisa" means HA's voice assistant is not subscribed to the
  speaker (HA not connected or no assistant selected).
- **Clock (Midi, Lite 2):** stock Lite 2 firmware animations (redrawn, identical on Midi and Lite
  2): "eyes" at daemon start, listening / thinking / answering (with "Voice indication"), timer
  ring, "||" on pause (by voice or from HA) and running bars on "next" / "previous". The middle dot
  between the colon dots is on Lite 2 only.

### Local voice commands

The command model listens while something is playing: music, an assistant answer, an announcement
or a timer ring; in silence, without "Alisa", commands are not recognized. During a dialog with HA
the command spotter is off, so every word, including "стоп" and "хватит", goes to Home Assistant:
"Рикардо, стоп" turns off an alarm ring and resumes music through HA (see [RICARDO.md](RICARDO.md)),
rather than pausing locally. The "first 2.5 s after Alisa" window that opens any command upstream is
absent in the fork: upstream does not disable the spotter during a dialog, the fork does. If HA has
already recognized a request and started it, what is done is not rolled back. Without "Alisa" the
speakers do not agree who runs a command, so each runs only its own: "стоп" and "хватит" everywhere;
"громче" and "тише" if the speaker is sounding (music, answer, announcement, timer) or its music is
paused; "пауза", "продолжи", "дальше", "назад" only for its own music. Paused music (or music
stopped in Music Assistant) stays this speaker's for 2 hours. (The command words are functional
Russian recognized by the firmware model.)

During a dialog pulsar also checks HA's final recognized text, so "стоп" works even if the command
model missed it. The check accepts only stop words with no other request words, including a repeat
("стоп, стоп"). In a dialog from the button, continuation or HA, it turns off the timer ring and
cancels the dialog; in a dialog from "Alisa" there is no local action: the request goes to HA and
works like "Alisa, стоп" in the table below.

| Phrase | Action |
|---|---|
| стоп / хватит | turn off the timer ring, else cancel the dialog or interrupt the answer, else pause music ("Alisa, стоп" cancels the request and pauses music) |
| пауза | pause |
| продолжи / играй | resume playback |
| громче / тише | volume up / down one Alisa step (10%); from an intermediate volume, to the nearest step |
| дальше / следующий, назад | next / previous track (the Bluetooth phone if it started the audio last, otherwise Sendspin) |

### Several speakers

pulsar speakers on one network agree who answers: on hearing the activation phrase, each tells its
peers how loudly it heard it and briefly waits for their replies. The speaker that heard the phrase
loudest answers, usually the nearest; a speaker that is answering, reading an announcement or
ringing a timer does not yield its turn. On the others the ring blinks and fades, with no sound, and
"Alisa, громче" changes the volume only on the one that answered. The activation cue is delayed a
fraction of a second by the wait; what is said right after "Alisa" is not lost.

With "Nearest station answers" off (or if the packets do not arrive: the access point drops
broadcast traffic, or the speakers are on different subnets) the one whose request reaches HA first
answers: HA rejects the others as duplicates and they fade quietly. Other voice satellites (Voice PE
and the like) do not take part in the agreement.

## Requirements

**Speaker:**

- A Yandex Station Midi, Lite 2, Mini 2, Mini 3 or first-generation Mini with adb root access:
  `adb shell` as root, over the network or USB. Rooting itself is outside this project.
- Firmware: Midi (`0.351.1.6.4197281754.20260528.142`) and Lite 2
  (`0.369.1.46.4778258659.20261013.133`) are verified by the maintainer. Contributor data: Mini 2
  firmware `0.369.1.46.4778262943.20261013.299`, Mini 3 `0.369.1.50.4794652521.20261021.117`, Mini
  (board `axg_s420_v03`) `1.369.4.24.4711907614.20260928`.

**Computer:** Windows, macOS or Linux on the same network as the speaker. Nothing to install: the
installer downloads `adb` itself if absent (see [Install](#install)).

**Home Assistant** 2025.x or newer with the ESPHome integration and an Assist pipeline (STT/TTS with
Russian support).

## Install

> The monorepo no longer publishes the installer as a prebuilt archive: it is written in Rust and
> built from source (see [Build from source](#build-from-source)). The archives below come from
> upstream releases.

Download the archive for your computer from the
[latest release](https://github.com/Morvex885/pulsar/releases/latest), unpack it and run
`pulsar-install`.

| Computer | Archive |
|---|---|
| Windows | `pulsar-windows-amd64.zip` |
| macOS (Apple Silicon) | `pulsar-macos-arm64.tar.gz` |
| macOS (Intel) | `pulsar-macos-amd64.tar.gz` |
| Linux x86-64 | `pulsar-linux-amd64.tar.gz` |
| Linux ARM64 (for example Raspberry Pi) | `pulsar-linux-arm64.tar.gz` |

Linux and macOS (substitute your archive name):

```sh
curl -fLO https://github.com/Morvex885/pulsar/releases/latest/download/pulsar-linux-amd64.tar.gz
tar -xzf pulsar-linux-amd64.tar.gz && cd pulsar
./pulsar-install                 # find speakers on the network and choose where to install
./pulsar-install 192.0.2.10      # or go straight to an address
./pulsar-install --list          # only show what was found
```

Windows (PowerShell or command prompt):

```bat
curl.exe -fLO https://github.com/Morvex885/pulsar/releases/latest/download/pulsar-windows-amd64.zip
tar -xf pulsar-windows-amd64.zip
cd pulsar
.\pulsar-install.exe
```

You can also unpack the archive in Explorer and double-click `pulsar-install.exe` (see
[Windows and macOS](#windows-and-macos)).

The archive already holds the programs for every supported speaker model and dropbear, with helper
scripts alongside.

The installer needs `adb`. If it is not on `PATH`, on first run the installer downloads the Android
SDK Platform-Tools from dl.google.com (Google's terms) into a `platform-tools` directory next to
it. Google does not build them for Linux ARM64, so install `adb` yourself there (`sudo apt install
adb`).

Without an address the installer finds Stations over mDNS (both stock and already on pulsar). It
then connects over adb, detects the model and lists them. Supported speakers with root access are
numbered. The rest (other models, adb without root) are listed with the reason they are skipped.

If a speaker is not found, `--scan` probes for open adb (port 5555) across the whole /24 subnet.
Then other Android devices on the network may show an "Allow debugging?" prompt, which can be
declined.

The installer from a repository copy builds the program first: it needs the build tools (see
[docs/development.md, "Build"](https://github.com/Morvex885/pulsar/blob/main/docs/development.md)).
Then, for each selected speaker, it:

1. copies the daemon and helper scripts to `/data/pulsar`; if the binary changed, the previous one
   is kept as `.prev` (the same binary is not copied and `.prev` is left alone);
2. writes the autostart script `/etc/init.d/S99zpulsar`. At boot the system runs it after Yandex's
   script; it starts `/data/pulsar/boot.sh` and dropbear, if installed. To write it the root
   filesystem is remounted read-write for a few seconds and put back read-only at once; if the file
   is already current, nothing is remounted. If the root filesystem is protected (dm-verity,
   device-mapper) or `/etc` is not on it, the script is not written: the installer reports the
   reason and notes at the end that pulsar will not start itself after a reboot;
3. if a previous version added autostart lines to `/data/quasar/rootkeeper.sh`, removes exactly
   those lines (backup `rootkeeper.sh.bak-<time>`); the rest of the file is untouched;
4. stops the Yandex stack and starts the daemon; after ~10 s and again after ~30 s it checks the
   log that it came up and did not crash, and on failure offers to restore the previous binary.

Outside `/data` the installer writes only `/etc/init.d/S99zpulsar`; it touches nothing else on the
system partition. A re-run updates the installed version. `--yes` installs on every found speaker
without asking, `--no-enable` does not stop the Yandex stack or start the daemon (step 4).

Then in Home Assistant: **Settings → Devices & Services**. The speaker is discovered on its own as
an ESPHome device `yandex-midi-xxxxxx`, `yandex-lite2-xxxxxx`, `yandex-mini2-xxxxxx`,
`yandex-mini3-xxxxxx` or `yandex-mini-xxxxxx`. If it is not discovered, add the ESPHome integration
by hand with the speaker's IP and port `6053`; HA creates the encryption key itself (see
[API encryption](#api-encryption)). In the device settings pick the Assist pipeline and the
activation phrase.

### SSH (optional)

```sh
./pulsar-install --ssh            # also install dropbear
```

Installs dropbear in `/data/dropbear` on port 22. **Root login with an empty password** (`-B`).
Install only on a trusted network or change the flags in `ssh/start.sh`.

### Windows and macOS

> The Windows and macOS installer is not yet verified on real computers. If something does not work,
> open an issue.

- **Windows.** `pulsar-install.exe` is a console program: double-clicked, the window waits for Enter
  at the end so the output can be read. An archive downloaded by a browser and unpacked in Explorer
  may trigger SmartScreen: "Windows protected your PC" → "More info" → "Run anyway"; an archive
  downloaded with `curl.exe` and unpacked with `tar` as in [Install](#install) has no such mark. If
  `adb` is already on `PATH` (for example from Android Studio), it is used. Connecting the speaker
  over USB is not described: use adb over the network.
- **macOS.** Download the archive with `curl` as in [Install](#install). For an archive already
  downloaded by a browser: `xattr -dr com.apple.quarantine pulsar`. If discovery finds nothing or
  adb reports "No route to host", grant the terminal local-network access: System Settings → Privacy
  & Security → Local Network. Building the daemon on macOS is not supported; use the archive.

## Update and rollback

### Update from Home Assistant

The speaker checks the public OCI artifact `ghcr.io/proflyder/pulsar-firmware` (tag `latest`,
annotation `org.opencontainers.image.version`) a minute after start and then every 6 hours; to check
now, use "Check for updates" in HA (`homeassistant.update_entity`). When a new version is out, the
"Firmware" entity shows it; "Install" installs it. The speaker downloads `pulsar-<arch>.bin` over
HTTPS (the certificate is verified), checks the layer digest and `SHA256SUMS` and that the program
runs on this speaker and reports the expected version. Only then does it replace the binary (the
previous one stays as `.prev`) and restart, interrupting any conversation or music at that moment.
While installing, the clock is off; if the install fails, it shows the time again.

With "Auto update" on, the speaker installs a new version itself once it is quiet (no dialog, music,
announcement or timer ring). If the new version does not start, the automatic rollback (below)
restores the previous one, and auto update will no longer install that version; it can be installed
by hand.

Firmware older than `v0.5.1007` reads the former GitHub Releases and will not update through HA: on
such a speaker install the binary by hand. The update replaces the daemon; `boot.sh`, `supervise.sh`
and `ctl.sh` are updated by the installer. In the Ricardo profile the Zigbee module is off
(`FEATURES.zigbee = false`), so the `zigbee-*.ybl` images are not part of an update.

### Automatic and manual rollback

If the daemon crashes 5 times in a row without running 5 minutes, `.prev` is installed instead (the
broken binary is kept as `.bad`); if that crashes too, the speaker returns to the Yandex stack, as
after `ctl.sh disable`. A restart via the "Restart" button in HA or `ctl.sh restart` does not count
as a crash if the daemon ran at least 5 s first.

Manual rollback to the previous version:

```sh
cd /data/pulsar && ./ctl.sh rollback
```

After a rollback Bluetooth returns to the stock stack; the Bluetooth entities do not appear until a
binary with mode support is installed. The supervisor's automatic rollback and `ctl.sh disable` also
restore the stock path first (`ctl.sh bt-restore`); on a restore error the supervisor starts neither
another binary nor the Yandex stack and retries.

On installs with old scripts (before Bluetooth support) the former method is allowed, only if there
is no Bluetooth-ownership snapshot:

```sh
cd /data/pulsar && read -r boot < /proc/sys/kernel/random/boot_id &&
  test ! -e ".pulsar-bt-owner.$boot" && test ! -L ".pulsar-bt-owner.$boot" &&
  test ! -e /tmp/pulsar-bt-owner && test ! -L /tmp/pulsar-bt-owner &&
  mv -f pulsar.prev pulsar && ./ctl.sh restart
```

### Uninstall

Restore the Yandex stack, remove the autostart script and only then remove `/data/pulsar`. Removing
the script needs the root filesystem remounted read-write briefly:

```sh
/data/pulsar/ctl.sh disable && mount -o remount,rw / &&
  (
    removed=0
    rm -f /etc/init.d/S99zpulsar || removed=$?
    mount -o remount,ro / && [ "$removed" -eq 0 ]
  ) &&
  rm -rf /data/pulsar
```

If `disable` reports a Bluetooth-restore error, or the autostart script could not be removed and the
root filesystem returned to read-only, `/data/pulsar` stays. Fix the cause and repeat the uninstall.

## Bluetooth speaker mode

The mode is experimental and verified only on the Midi: support is decided at start by the audio
path and firmware services (BlueZ, BlueALSA, its ALSA plugin), not by the presence of an adapter.
pulsar takes over the stock `bluealsa-aplay` player only with an updated supervisor: the installer
installs new `supervise.sh` and `ctl.sh`, while an HA update changes only the binary. With old
scripts the mode is off, there are no Bluetooth entities, and stock Bluetooth works as before.

- Turn on: the "Bluetooth speaker" switch in HA, the `bt` action with `on`, the phrase "Рикардо,
  включи блютуз" or four quick mute-button presses (50-500 ms apart; each press still toggles mute,
  and after four the microphones are back as they were). The voice command is parsed from HA's
  recognized text, so a working Assist is needed: the fork's command spotter is off during a dialog.
  Only the phrase itself is accepted (`включи` / `выключи` / `отключи` + `блютуз` / `блютус` /
  `bluetooth`, functional Russian); the request is canceled quietly, with no HA answer.
- A running blue light shows the two-minute new-pairing window. When a phone connects, the window
  closes, the ring flashes blue briefly, and `bt` appears on the clock for a second. A jingle plays
  if the firmware has one, sound is not off, and the speaker is not busy with a dialog, announcement
  or timer. A second phone does not displace the first. After the window or a restart the permission
  persists, but only known phones can connect to play.
- When the phone disconnects the blue flash fades, `bt` disappears from the clock, and another
  jingle plays. A track pause is not a disconnect.
- Turn off (HA, `bt off`, "Рикардо, выключи блютуз") blocks incoming audio without removing the
  pairing. At first start the mode is off; the state is kept in `state.conf` (`bluetooth_enabled`).
- Volume on the phone changes only its own audio. The speaker buttons and "Media player" in HA set
  the overall level; the speaker mute silences the phone too.
- Phone music displaces Music Assistant and local playback, and the reverse: the start of playback
  decides. If the speaker is playing Sendspin, pulsar sends the group a pause, and if the command
  could not be sent, leaves the group. Connecting without playing does not interrupt music; a
  displaced source does not resume itself.
- During a dialog, announcement or timer ring the phone plays quieter (the same ducking as music).
  The local commands "стоп", "пауза", "продолжи", "дальше", "назад" go to the phone if it started
  the audio last; "громче" / "тише" change the overall level.
- The status line and the firmware contract: [docs/bluetooth.md](docs/bluetooth.md).

## Music Assistant

Music Assistant with Sendspin finds the speaker on its own: a player "Yandex Station Midi", "Yandex
Station Lite 2", "Yandex Station Mini 2", "Yandex Station Mini 3" or "Yandex Station Mini" of type
**Sendspin**. Music is lossless (FLAC), and the speaker's volume and voice commands control the MA
player. Synchronized playback in groups with other Sendspin players is in the protocol but not yet
verified. The output latency is set in the Sendspin player's Music Assistant settings; MA stores it
and sends it on every connection. For the Midi the Yandex firmware uses an offset of about 22 ms
(not measured), a reasonable starting point.

By default the speaker accepts Sendspin connections without pairing. To require pairing:

```sh
adb shell 'echo 0 > /data/pulsar/sendspin/unpaired_access'
adb shell /data/pulsar/ctl.sh restart
```

Then on a pairing request the clock shows "----": press the action button and the speaker shows the
pairing code. The Mini has no clock or action button: the pairing code goes to the log
(`/data/pulsar/ctl.sh log`). The persistent pairing token `SP:…` is not written to the log: it lets
one connect to the speaker.

## Calling the speaker

The speaker is the `STATION` endpoint of the intercom service: from a phone you can call the speaker
like an intercom. The call arrives over the `home.v1.IntercomService` signaling (the speaker's
outgoing connection), and the audio goes directly over WebRTC (Opus 48 kHz, DTLS-SRTP); the server
only bridges participants and carries no media.

- The speaker answers an incoming call **itself** after a short cue: a call to the speaker is an
  intercom, not a call to confirm.
- During the call the ring and clock show a separate "call" ring (cyan, running dots), the spotters
  ("Alisa"/"Ricardo" and local commands) are off, and music and Sendspin are paused.
- Microphone: the echo-cleaned VQE stream goes to the caller. The speaker mute (button or HA)
  silences only the uplink: the caller is still heard; the mute shows on the ring.
- The case action button hangs up. The phone hanging up also ends the call.
- After the call everything returns: spotters, music, the normal ring.
- Call audio is recorded nowhere; the logs hold only state events, no SDP or media.

The call is enabled by provisioning, without editing `state.conf` (next to it, directory
`/data/pulsar`):

| File | What |
|---|---|
| `intercom_url` | the service base, for example `https://intercom.home.<home-suffix>/v1`; no file means the call is off |
| `intercom_token` | the station device token, mode `0600` (issued when the endpoint is registered) |
| `intercom_ca.pem` | an optional private CA, if the service certificate is not from a public one |

The call works only from the LAN or over VPN: there is no inbound port on the speaker, the
connection is always outgoing. The downlink latency is bounded by the station dmix (see
[docs/call-latency-probe.md](docs/call-latency-probe.md), "Results").

## Zigbee (Midi)

> In the Ricardo profile Zigbee runtime is off (`FEATURES.zigbee = false` in
> `satellite/crates/pulsar/src/controller/wiring.rs`): this section describes an upstream capability
> absent in the current build.
>
> Experimental. Verified on one Midi: a coordinator in Zigbee2MQTT (zigbee-herdsman) and ZHA (zigpy)
> — creating a network with their config parameters, restarts without recreating it, scanning the
> air, onboarding an Aqara button (interview, presses, module firmware update without losing the
> network); a router in a Zigbee2MQTT network. Migrating a live network from a stick and large
> networks are not yet verified.

The Midi has a Zigbee module that runs the whole Zigbee stack; the network (PAN ID, keys, joined
devices) is stored in its own flash. pulsar flashes its own firmware onto the module (built from
`radio/` on the open Telink Zigbee SDK and installed next to the daemon). The role is chosen in HA
(the "Zigbee role" entity):

- **Off** (default): pulsar does not touch the module.
- **Coordinator:** a network coordinator for Zigbee2MQTT and ZHA, like a ConBee USB stick: point
  them at the speaker, and all further control (pairing, devices, groups, backups) is from their
  UI. The network parameters (PAN ID, extended PAN ID, key, channel, coordinator IEEE address) are
  set by Zigbee2MQTT or ZHA.
- **Router:** the speaker becomes a router in another network, like any mains-powered Zigbee device,
  for example in a Zigbee2MQTT network with a USB stick. Port 6638 is closed in this role.

On a role change pulsar restarts and, if the module has the wrong firmware, writes the right one
through the module's bootloader (20-30 seconds; progress shows in the "Zigbee" sensor; a restart or
HA update does not run meanwhile). Each firmware keeps its own network in its own flash area, so
both roles' networks survive switching back and forth; the network Yandex created also stays in the
module, and Yandex's firmware returns on its own if the stock stack is enabled (`ctl.sh disable`).
If a pulsar update brought a new build of the current role's firmware, it is written on first start
(the network is kept). If a write was interrupted (for example power loss), pulsar rewrites the
firmware on the next start. Firmware the module did not accept is not rewritten until the role
changes or the next update.

### Coordinator

pulsar serves the module over the deCONZ protocol (ConBee/RaspBee) on TCP port **6638**:

- **Zigbee2MQTT**:
  ```yaml
  serial:
    port: tcp://<speaker IP>:6638
    adapter: deconz
  ```
  On first start Zigbee2MQTT creates a network in the module with its own `pan_id`, `ext_pan_id`,
  `network_key` and channel; later restarts leave the network alone. To migrate a network from
  another adapter (for example a USB stick), keep the same `pan_id`, `ext_pan_id`, `network_key` and
  channel in the config plus the `coordinator_backup.json` file: Zigbee2MQTT writes the IEEE address
  and frame counter from the backup into the module, and devices should stay in the network (not
  verified on a live network). Per-device Zigbee 3.0 keys issued by the old adapter are not migrated:
  such a device keeps working, but if it loses the network (channel change, long outage) it must be
  re-paired. Disconnect the old adapter after migration: two coordinators with one network interfere.
- **ZHA** finds it on its own (mDNS `_zigbee-coordinator._tcp`): Settings → Devices & Services shows
  the Zigbee coordinator "Yandex Station Midi". By hand: ZHA → radio type **deCONZ**, path
  `socket://<speaker IP>:6638`.

One client works at a time: a new connection displaces the old. Port 6638 is open without auth (as
network coordinators generally are): anyone on the LAN can connect, displace HA, open the network
for joining, control devices or erase the network.

Limits: device keys only over the global ZigBeeAlliance09 key (install codes unsupported), the
coordinator's own neighbor and route tables are not served (the map is built from routers), Green
Power (battery-less buttons) is unsupported.

### Router

Joining a network in the Router role:

1. In Zigbee2MQTT (or ZHA) allow joining ("Permit join").
2. In HA press the speaker's "Zigbee join network" button. The module scans all channels for an
   open network; within seconds the speaker appears in Zigbee2MQTT as a router, and the "Zigbee"
   sensor shows "router: in network …".
3. The "Zigbee leave network" button takes the speaker out (the coordinator gets a Leave).

As a router the speaker joins the first open network it finds: keep joining open only on your own
network.

## Build from source

The daemon and installer are written in Rust and built on Linux or WSL2 with Bazel
([Bazelisk](https://github.com/bazelbuild/bazelisk), Bazel 9.3.2); to run the installer from a
repository copy you also need `cargo` from [rustup](https://rustup.rs/) (version in
`rust-toolchain.toml`):

- Bazelisk (`bazel` on PATH): the Bazel version from `.bazelversion`;
- `git` and a host C/C++ compiler (`cc`/`c++`); Rust 1.99.1, zig 0.14.1 and sendspin-cpp are
  downloaded and built by Bazel from the `MODULE.bazel` pins, so rustup, cargo-zigbuild, cmake and
  ninja are not needed;
- `adb` from the Android platform-tools.

```sh
bazel test //projects/station/pulsar/satellite/...    # rustfmt, clippy, tests on the computer
bazel build -c opt --platforms=//platform/bazel/zig:armhf_linux \
  --define=pulsar_version="$(node platform/ci/version.mjs --unit pulsar)" \
  //projects/station/pulsar/satellite:station_binary  # one architecture
cd projects/station/pulsar
cargo run -p pulsar-installer -- 192.0.2.10  # installer; builds Bazel itself
```

`aarch64_linux` is the Midi's usual userspace (glibc 2.36), `armhf_linux` the 32-bit userspace of
Mini, Lite 2, Mini 2, Mini 3 and the armhf Midi images (glibc 2.23). Building `station_binary`
yields `bazel-bin/projects/station/pulsar/satellite/pulsar` (stripped) and `pulsar.debug`
(unstripped, with symbols; `pulsar` carries `.gnu_debuglink` for `addr2line`). CI and the installer
copy them to `satellite/build/<arch>/`. `--version` prints the version from `VERSION` passed via
`--define=pulsar_version`.

For the Ricardo profile put the model in `satellite/wakewords/ru_ricardo_mww.tflite` (instructions
and SHA-256 in `satellite/wakewords/README.md`). The installer copies it to
`/data/pulsar/wakewords/` with a hash check.

`alsa-lib` is not linked: the daemon loads it from the speaker at start. The installer checks which
of the `/lib/ld-linux-aarch64.so.1` and `/lib/ld-linux-armhf.so.3` loaders is on the station and
installs that build. For the Midi aarch64 is usual; if it is absent and armhf is present, armhf is
installed (images with 32-bit userspace). Lite 2, Mini 2, Mini 3 and Mini are armhf only. With
`--ssh` the installer also builds dropbear (`ssh/build.sh`).

The coordinator and router firmware for the Midi's Zigbee module is built by `radio/build.sh` (needs
`unzip` and the 32-bit C library: `sudo dpkg --add-architecture i386 && sudo apt-get install
libc6:i386`, because the Telink toolchain is 32-bit x86 programs). It downloads a pinned Telink
Zigbee SDK and toolchain (sha256-checked) and writes `radio/out/zigbee-coordinator.ybl` and
`radio/out/zigbee-router.ybl`; the installer copies them to the Midi if built. The release archives
already include them.

pulsar lives in the monorepo: a PR to `develop` builds both architectures and the Zigbee module
firmware through GitHub Actions and publishes `ghcr.io/proflyder/pulsar-firmware:tree-<hash>` with
provenance. A merge to `develop` with a new `VERSION` only promotes that digest to the `<VERSION>`
and `:latest` tags (`pulsar-<arch>.bin`, `zigbee-*.ybl`, `SHA256SUMS`); after approval in the
`Station` Environment, `deploy-station` rolls it out through Home Assistant; there is no rebuild.
GitHub Releases and tags are unused; the `.debug` files stay workflow artifacts for crash reports.

## Control

On the speaker (`adb shell` or ssh):

```sh
/data/pulsar/ctl.sh status    # who runs now: the daemon or the Yandex stack
/data/pulsar/ctl.sh log 100   # log (/tmp/pulsar.log)
/data/pulsar/ctl.sh restart
/data/pulsar/ctl.sh reload    # restart the supervisor too (after supervise.sh was updated)
/data/pulsar/ctl.sh api-key   # whether the API encryption key is set (the key is not printed); see below
/data/pulsar/ctl.sh disable   # restore the Yandex stack, including after a reboot
/data/pulsar/ctl.sh enable
/data/pulsar/pulsar --version
```

The log is in `/tmp` (cleared on reboot) and rotates at 1 MB.

Settings (volume, light, clock, activation phrase, time zone, auto update) are in
`/data/pulsar/state.conf`; after a rollback to `.prev` the speaker reads the same file and plays as
loud.

Local endpointing (fork) is the `local_endpointing=` key in `state.conf`, default `1`. The file
survives an HA update, rollback and reboot, so it need not be set after every install. To turn it
off: set `local_endpointing=0` in `state.conf` with Pulsar stopped (`ctl.sh reload --stop`, edit,
`ctl.sh reload`). The process variable `PULSAR_LOCAL_ENDPOINTING=1`/`0` overrides the file for one
run.

Access to the music feature stream (port 8929) is the `motion_allow=` key in `state.conf`:
comma-separated addresses, empty by default, which allows loopback only. The value is set by the
deploy: `_station-deploy.yml` takes `motion_allow` from `secret/ci/deploy-station` and after install
writes it into the HA text entity `..._motion_allow_list` of the same device as the update entity
(found via `/api/template`) (`ha_firmware_deploy.py --motion-allow`), then waits for the station to
report the same value. The list applies to new connections at once, without a restart. The process
variable `PULSAR_MOTION_ALLOW` overrides the file for one run.

### API encryption

The speaker supports ESPHome API encryption (Noise), like ordinary ESPHome devices. While there is
no key the API runs unencrypted, and a recent Home Assistant creates a key on connect and writes it
to the speaker (`/data/pulsar/api_key`); the connection is encrypted thereafter. To set a key by
hand (base64 of 32 bytes, as in ESPHome) or clear it:

```sh
/data/pulsar/ctl.sh api-key <base64>   # set the key, the daemon restarts; then enter it in HA
/data/pulsar/ctl.sh api-key clear      # remove the key, the daemon restarts
```

After a manual key change or removal HA asks to re-authorize the device. **Note:** daemon versions
without encryption support (and a rollback to such via `.prev`) cannot talk to an HA that already
holds a key: remove the key in the HA device settings, or remove and re-add the device.

## Models: specifics

### Mini 2

The installer installs the armhf build: the kernel is 64-bit, userspace 32-bit.

- The HA voice scenario, playback (including Sendspin), the 6-LED ring, buttons and microphone off
  are verified on an early daemon version ([#9](https://github.com/Morvex885/pulsar/pull/9)). No
  logo or Zigbee.
- Recognition quality is not measured: the Mini 2 has no spotter models of its own and uses the Lite
  2 models.
- The clock and light sensor are not on every speaker: the one from #9 (firmware 0.369) has neither,
  probably a clockless variant: per the [wiki](https://hackalice.me/devices/station-mini2/) the Mini
  2 ships with and without a clock; the one from [#38](https://github.com/Morvex885/pulsar/issues/38)
  (0.372) has one. Brightness adjustment by the sensor on the Mini 2 is not yet verified.

### Mini 3

Experimental profile: what is verified and what is not is in
[docs/mini3.md](https://github.com/Morvex885/pulsar/blob/main/docs/mini3.md). The light sensor is
present; the clock if the panel is found at start.

### Mini

Contributor data ([#35](https://github.com/Morvex885/pulsar/pull/35)). The installer installs the
armhf build.

- No clock, light sensor, hardware MUTE switch, TALK button, volume buttons, logo or Zigbee; so no
  clock entities, "Illuminance" or "Button" event. No "Command right after wake word" either, but
  for a different reason: the Mini's pre-roll is not measured. The ring is 6 LEDs.
- The microphone-off button toggles a software mute: the state is written to disk at once and
  survives a restart. A dialog can be started on the speaker itself only with "Alisa" / "Yandex".
- Volume is software (via HA, voice or Sendspin), on the same dB curve as the softvol of the other
  models: one 5% step is the same ~2.5 dB, so 6% in HA is as quiet as on the Midi.
- The Sendspin pairing code goes only to the log. A USB player and an AirPlay receiver are
  unsupported.

## Monitoring (Prometheus)

The daemon exports metrics in Prometheus text format:

```bash
curl -s http://<speaker-address>:9101/metrics
```

The port is `9101` (the base, as in `pulsar_metrics::DEFAULT_PORT`; `PULSAR_PORT_OFFSET` shifts it
with the station's other ports). It listens on `0.0.0.0`, without auth or TLS: a LAN endpoint for a
home Prometheus, not to be published to the internet. There is no firewall on the speaker; if an
inbound filter appears, allow `tcp/9101` only from the Prometheus address.

Exported (all names prefixed `pulsar_`):

- **Hardware:** CPU load (from `/proc/stat`, the share over the scrape interval), CPU-seconds by
  mode, load average, SoC temperature (`/sys/class/thermal/thermal_zone*/temp`), RAM total/available
  (`/proc/meminfo`), disk `/data` and `/` (`statvfs`), uptime.
- **HA link:** `pulsar_ha_connected`, `pulsar_ha_reconnects_total`.
- **Assistant:** `pulsar_assistant_requests_total{result="ok|error|timeout"}`, histograms
  `pulsar_assistant_wake_to_stt_seconds` (wake → STT start) and
  `pulsar_assistant_wake_to_answer_seconds` (wake → TTS playback start; the answer's own length is
  excluded, the count stops before the player starts, one sample per run).
- **Audio:** `pulsar_playback_started_total`/`_finished_total{kind,result}`,
  `pulsar_alsa_xruns_total`, `pulsar_mute{kind="hw|sw"}`, `pulsar_volume_ratio`.
- **Calls:** `pulsar_call_active`, `pulsar_call_incoming_total`, `pulsar_call_ended_total`, the
  histogram `pulsar_call_duration_seconds`, `pulsar_call_fec_total`, `pulsar_call_plc_total`,
  `pulsar_call_packets_lost_total`, `pulsar_call_underrun_total`, `pulsar_call_overflow_total`.
- **Wake word:** `pulsar_wake_detections_total`, `pulsar_wake_near_total` (rejected by threshold),
  `pulsar_wake_miss_total`, `pulsar_wake_labels_total{label="false|missed"}`, the histogram
  `pulsar_wake_score`, `pulsar_wake_threshold`, `pulsar_wake_model_info{model,version}`.

Counters and histograms are atomic (`Relaxed`); the audio stream and call never block or allocate on
them. The full name catalog is `satellite/crates/pulsar-metrics/src/catalog.rs`; the test
`projects/home/kubernetes/observability/test_prometheusrule.py` checks every metric of the rules and
dashboards against it.

Prebuilt dashboards ("Колонка — железо", "Колонка — Pulsar", named in Russian in Grafana) and alerts
are in `projects/station/observability/`; Flux installs them into the Grafana "Колонка" folder. The
`station` scrape job in Prometheus is described in
`projects/home/kubernetes/observability/values/prometheus.yaml` and takes the address from
`${STATION_IP}`.

## Limits and risks

- Until HA has written the encryption key, the API is open without encryption to anyone on the
  network: add the speaker to HA right after install (or set a key with `ctl.sh api-key`).
- The speaker still uses the firmware's DNS (`unbound`) and NTP, which point at Yandex servers, and
  stays tied to a Yandex account.
- pulsar neither blocks nor tracks Yandex firmware updates: OTA protection is the job of the speaker
  owner and the rooting method. A firmware update can replace the system partition, dropping the
  pulsar autostart (`/etc/init.d/S99zpulsar`) and the changes made by the rooting method. Autostart
  returns on a re-run of the installer, if root access survived.
- Zigbee (experimental): port 6638 without auth, install codes and Green Power unsupported, pulsar
  does not use the Yandex network of Alisa devices; as a router the speaker joins any open network
  — see [Zigbee](#zigbee-midi). Lite 2, Mini 2, Mini 3 and Mini have no Zigbee.
- SSH is root login without a password, trusted networks only (see [SSH](#ssh-optional)).
- Mini, Mini 2 and Mini 3 are contributor data; the Mini's limits are in [Mini](#mini).
- The answer voice is whatever is chosen in HA's TTS; there is no Alisa voice.

## For developers

Building from source is Linux or WSL2 only; tools and versions are in
[docs/development.md, "Build"](https://github.com/Morvex885/pulsar/blob/main/docs/development.md).
The daemon internals, station hardware, Zigbee and the on-speaker test protocol are in
[docs/](https://github.com/Morvex885/pulsar/tree/main/docs); the repository rules and procedures for
developers and agents are in
[AGENTS.md](https://github.com/Morvex885/pulsar/blob/main/AGENTS.md) and
[.agents/skills/](https://github.com/Morvex885/pulsar/tree/main/.agents/skills).

## License

[GNU AGPL-3.0](LICENSE). The Zigbee radio firmware (`radio/`) is based on the Telink Zigbee SDK and,
like it, is under the Apache License 2.0. Third-party libraries downloaded at build time are under
their own licenses: sendspin-cpp, ArduinoJson, noise-c, IXWebSocket, micro-flac, micro-opus,
dropbear, OpenSSH. The installer is written in Rust (crate `pulsar-installer`, binary
`pulsar-install`, AGPL-3.0). `adb` is not in the archives: the installer downloads the Android SDK
Platform-Tools from Google's site, under Google's terms.

## Code notes

Explanations moved from source comments (the code carries no comments, see `AGENTS.md`).

- `.gitattributes` — Imported upstream tree: keep bytes exactly as upstream tracks them. Some fixtures and patches are CRLF, and golden tests compare exact content. The monorepo's core.autocrlf=input must not rewrite this subtree.
- `installer/src/adb.rs` — The device side of the installer: an `adb` process, or a fake in tests.
- `installer/src/cli.rs` — Command line: flags and the usage text. Behaviour is the Go installer's: unknown options and bad choices exit 1, `-h` prints the full usage on stdout and exits 0.
- `installer/src/console.rs` — Keeps a Windows console window that was opened for this process (double-click in Explorer) until Enter, so the output can be read. From a terminal the console is shared.
- `installer/src/deploy.rs` — Deployment: build the payload in a checkout, copy it to `/data/pulsar`, write the boot hook, migrate old `rootkeeper.sh` hooks and verify the restarted daemon.
  - Dropbear is installed by --ssh, in this run or an earlier one: never drop its autostart.
  - Whatever happened in between, / must not stay read-write.
  - Removes the hook lines older installers added to rootkeeper.sh (now in `INIT_PATH`), keeping a backup. Never creates or deletes the file: it belongs to the root method.
- `installer/src/deploy/tests.rs` — Golden tests for the deploy sequence: a fake `adb` records every call exactly like the Go generator did and replays the same answers. It can also return non-zero statuses with output (busybox `diff`, read-only rootfs, failed `ctl.sh`) to keep those paths covered.
- `installer/src/discover.rs` — Finding stations on the network: an mDNS query for Yandex announcements and the `--scan` /24 adb-port probe.
- `installer/src/lib.rs` — `pulsar-install`: finds rooted Yandex Stations on the local network and installs or updates pulsar.
- `installer/src/platformtools.rs` — Android SDK Platform-Tools: find `adb`, or download and unpack Google's archive.
  - Go's exec.LookPath: "." and empty entries do not search the current directory.
  - `filepath.IsLocal` after `filepath.Join` cleaning: a relative path whose `..` never escapes its base. `a/../b` is local, `../b` is not.
- `installer/src/probe.rs` — Model detection: the devicetree codename, the supported userspace ABI and the Mini's board-id + `quasar.cfg` pair. Must agree with `pulsar-model/src/detect.rs` and `satellite/deploy/boot.sh` (see docs/development.md, "Install and station").
  - Userspace ABIs a model's firmware runs, its usual one first; empty = model not supported. The installed binary is build/<arch>/pulsar for the first ABI whose dynamic loader is on the station.
  - The model's first ABI whose loader is on the station (loaders: the words the loader probe printed). `""` = none of the model's ABIs: skip the station.
- `installer/src/scripts.rs` — Pure shell text the installer produces or inspects: the init script, the rootfs guard, `/proc/mounts` parsing and the old `rootkeeper.sh` hooks.
  - `""` if the root filesystem may be written, else the reason it must not be: dm-verity or any device-mapper target (writing under it corrupts the verified image), or /etc not on the filesystem mounted at / together with the firmware.
  - One device command, so the read-write window never spans two adb calls. The ignored HUP lets it finish if adb drops; the dot name keeps rcS's S??* glob from running a partial file. The subshell keeps exit from skipping `sh_raw`'s status echo.
  - The script is shared with other tooling and ends in an endless `while` loop: code after it never runs.
  - Whether `rk` starts pulsar: a hook line before the endless loop (code after it never runs).
- `publish-oci.sh` — Publish the station release as a public OCI artifact in GHCR with ORAS.
  - Verify every layer against the uploaded SHA256SUMS before publishing, so a broken artifact never reaches the registry.
- `radio/Makefile` — Zigbee firmware for the Midi's Telink B91 radio, from the Telink Zigbee SDK (Apache-2.0): router/ (a router in another network) and coordinator/ (network co-processor for pulsar's deCONZ server), both with common/ (board configuration, host-link pieces). Run through build.sh, which fetches the pinned SDK and toolchain and sets SDK / TC. Output: out/zigbee-router.ybl, out/zigbee-coordinator.ybl
- `radio/build.sh` — Builds the Zigbee firmware for the Station Midi's radio: radio/out/zigbee-coordinator.ybl and radio/out/zigbee-router.ybl. Fetches (once) the pinned Telink Zigbee SDK into radio/src/ and applies sdk.patch, and the Telink RISC-V toolchain (32-bit x86 Linux binaries: needs the i386 C library, e.g.
- `radio/common/board_cfg.h` — ****************************************************************************************************** Configuration shared by pulsar's radio firmwares (router/, coordinator/) for the Yandex Station Midi radio: a Telink B91 on the station's /dev/ttyS2, driven by pulsar over zbhci. Based on the Telink Zigbee SDK sample gateway (apps/zigbee/sampleGW).
  - ******************************************************************** ZCL: the cluster modules are compiled because the stock zbhci command code refers to them.
- `radio/common/pulsar_hci.c` — ****************************************************************************************************** Host-link pieces shared by pulsar's radio firmwares. Licensed under the Apache License 2.0 (see board_cfg.h). *****************************************************************************************************
- `radio/common/pulsar_hci.h` — ****************************************************************************************************** Host-link pieces shared by pulsar's radio firmwares. Licensed under the Apache License 2.0 (see board_cfg.h).
- `radio/common/stack_cfg.h` — ****************************************************************************************************** @file stack_cfg.h
  - @brief Security
- `radio/coordinator/app_cfg.h` — ****************************************************************************************************** Zigbee coordinator (network co-processor) for the Yandex Station Midi radio. Licensed under the Apache License 2.0 (see common/board_cfg.h). No ZCL in the chip: the host answers ZCL for the coordinator's endpoints.
- `radio/coordinator/coordinator.c` — ****************************************************************************************************** Zigbee coordinator (network co-processor) for the Yandex Station Midi radio. Licensed under the Apache License 2.0 (see common/board_cfg.h); derived from the Telink Zigbee SDK sample gateway (sampleGateway.c, zb_appCb.c).
  - Stack library (no header): store a network key in material slot i / make slot i the active one. zb_preConfigNwkKey calls these too, but also flags the key as pre-configured (ss_ib.preConfiguredKeyType |= SS_PRECONFIGURED_NWKKEY): the trust center then never …
  - ******************************************************************** APS data: requests in flight are matched to their confirm by (source endpoint, APS counter). The stack confirms only to endpoint 0 and registered endpoints;
  - A Zigbee 3.0 trust center may require a joined device to replace the global link key within 15 s and drop it otherwise; Zigbee 1.2 devices (e.g. Xiaomi) never do. deCONZ does not require it either. BDB restores its default on every init (start, erase).
- `radio/coordinator/version_cfg.h` — ****************************************************************************************************** Image header and flash layout of the coordinator firmware. Licensed under the Apache License 2.0 (see common/board_cfg.h, which also has the radio's flash map). *****************************************************************************************************
- `radio/router/app_cfg.h` — ****************************************************************************************************** Zigbee router for the Yandex Station Midi radio. Licensed under the Apache License 2.0 (see common/board_cfg.h). The endpoint has Basic and Identify servers only: the router forwards, it has no application.
- `radio/router/router.c` — ****************************************************************************************************** Zigbee router for the Yandex Station Midi radio. Licensed under the Apache License 2.0 (see common/board_cfg.h); derived from the Telink Zigbee SDK sample gateway (sampleGateway.c, zb_appCb.c, sampleGatewayEpCfg.c).
- `radio/router/version_cfg.h` — ****************************************************************************************************** Image header and flash layout of the router firmware. Licensed under the Apache License 2.0 (see common/board_cfg.h, which also has the radio's flash map). *****************************************************************************************************
- `radio/ybl.c` — ybl: turns a Telink B91 application binary into the .ybl container the Yandex Station Midi's radio bootloader takes (the format of /system/vendor/quasar/zigbee/gateway.ybl): the image as linked, whose header carries its size at 0x18, followed by the zlib CRC-32 of the image, LE. usage: ybl <in.bin> <out.ybl>
- `satellite/crates/esphome-proto/api.proto` — Vendored reference copy of ESPHome's Native API schema, not compiled: the messages this server uses are written by hand in src/proto.rs (no protoc at build time).
  - DEPRECATED in ESPHome 2026.1.0 - Password authentication is no longer supported. These messages are kept for protocol documentation but are not processed by the server. Use noise encryption instead: https://esphome.io/components/api/#configuration-variables
  - Do not close the connection before the acknowledgement arrives
  - Optional reason the connection is being closed. Older peers that do not send this field will report DISCONNECT_REASON_UNSPECIFIED (0).
  - DeviceInfoResponse max_data_length values: name = 31 (ESPHOME_DEVICE_NAME_MAX_LEN, validated by validate_hostname) friendly_name = 120 (core/config.FRIENDLY_NAME_MAX_LEN) mac_address/bluetooth_mac_address = 17 (MAC_ADDRESS_PRETTY_BUFFER_SIZE - 1, constexpr) …
  - Asks the device for the onboarding wizard that Home Assistant presents when the device is added. The wizard is read once, when the device is added, whereas capabilities are read on every connect, so it is a separate message rather than part of …
  - The wizard, as UTF-8 JSON compressed into a single zstd frame. The device builds it when it is compiled and sends it unchanged, so its size varies with the wizard and its format can grow without new fields here.
  - Deprecated, should be removed in 2027.8 - https://github.com/esphome/esphome/pull/10318
  - Key of the transmitter entity from the request false if the request was refused, not sent, superseded, or never reported
  - Only the subscribed client may change the mode; any other caller -- including one that never subscribed -- is refused with PORT_IN_USE. PROTOCOL is refused with NOT_SUPPORTED when the port has no protocol-aware tap configured.
- `satellite/crates/esphome-proto/src/api_key.rs` — Parsing `api_key`: base64 of 32 bytes, as ESPHome `api: encryption: key`.
- `satellite/crates/esphome-proto/src/entity.rs` — The stable entity table: one [`EntityDef`] per entity, its key, `object_id` and metadata.
- `satellite/crates/esphome-proto/src/frame.rs` — Native API framing. The client's first byte picks the mode: 0x00 plaintext (`[0x00][varint len][varint type][message]`), 0x01 Noise.
- `satellite/crates/esphome-proto/src/lib.rs` — The ESPHome Native API protocol, without I/O.
- `satellite/crates/esphome-proto/src/pb/mod.rs` — ESPHome Native API protobuf messages, hand-written with prost.
- `satellite/crates/esphome-proto/src/session.rs` — One client's protocol state: framing, the Noise handshake and data frames. Pure: the caller feeds bytes and writes the returned bytes out.
- `satellite/crates/esphome-proto/src/tests.rs` — Golden oracles and protocol tests. `proto.txt` and `selftest_raw.txt` are a capture of the C++ reference; the expected bytes are never tuned to the implementation.
  - Fail-closed: a random key could not be obtained, so nobody is let in, even with the config psk (it is zero and known).
- `satellite/crates/pulsar-alsa/src/ffi.rs` — libasound through dlopen: every symbol is resolved once into [`Lib`]; the safe wrappers below are the only callers of those pointers.
  - alsa-lib calls the handler as `(file, line, function, err, fmt, ...)`. It is declared here without the variadic tail: on the AAPCS (arm, aarch64 Linux) and SysV x86_64 ABIs the named arguments of a variadic call are passed exactly like those of a plain call, …
  - The current hw_params ABI: the `__snd_*` alias where the library exports one, else the plain name. # Safety As [`sym`], for both names.
  - Midi firmware images with a 32-bit userland ship a versioned libasound (ALSA_0.9 + ALSA_0.9.0rc4). There the plain names of the hw_params get / set_*_near functions can bind to the ALSA_0.9 compat entries, which take values instead of pointers (period / …
- `satellite/crates/pulsar-alsa/src/lib.rs`
  - Opens the playback PCM with the output gates on. Gates are enabled before the open (a device must never start muted) and again afterwards: dmix turns the amplifier off when its last client closes, so another channel may have closed it between our two calls.
- `satellite/crates/pulsar-arbiter/src/actor.rs` — The UDP actor: broadcast socket, claim copies and the decision window. Peer claims are parsed and ordered by the pure `wire`/`strategy` modules; timers follow the C++ `WakeArbiter` loop.
  - `mine` as sent; None when too long for the C++ arbiter's 128-byte buffer (never sent).
- `satellite/crates/pulsar-arbiter/src/lib.rs` — Wake word arbitration between pulsar stations on one LAN: every station that hears the wake word broadcasts a claim with its level (UDP) and waits a short window for its peers' claims; only the best claim answers. Yandex does the same in its cloud (TSpotterValidation / multiactivation in maind), which is unavailable here.
- `satellite/crates/pulsar-arbiter/src/strategy.rs` — The decision is pure: ordering of claims, the lookback rule and the solo strategy used when the broadcast socket could not be opened.
- `satellite/crates/pulsar-arbiter/src/wire.rs` — The claim datagram, one ASCII line: `pulsar-wake/1 <station> <wake> <busy 0|1> <level %.1f>`. Parsing follows the C++ `sscanf("%15s %31s %15s %d %f")` field limits, so both sides accept and reject the same datagrams (tests/golden/arbiter.txt).
- `satellite/crates/pulsar-audio/build.rs` — Builds the Ricardo microWakeWord detector and its vendored microfrontend.
  - cargo-zigbuild links zig's static libc++; a native Linux build uses libstdc++ and must not ask for libc++.
- `satellite/crates/pulsar-audio/ricardo/microwakeword.cpp` — Ricardo on-device wake word ("Рикардо") for the Rust daemon.
  - Sets the manifest thresholds; call before feeding. The history restarts so the windowed mean never mixes two window sizes.
- `satellite/crates/pulsar-audio/src/engine/ffi.rs` — libyandex_evil.so through dlopen: every symbol is resolved once into [`Lib`]; the wrappers below are the only callers of those pointers.
  - The library's C API as function pointers; the library is never unloaded, so they stay valid for the life of the process.
  - dlopen(path, RTLD_NOW | RTLD_GLOBAL), never unloaded. Err = dlerror text.
  - libyandex_evil.so needs libtflite.so and, on the Lite 2, libiconv.so from its own directory, which is not on the loader's search path: both are loaded first (global, never unloaded), so no LD_LIBRARY_PATH is needed.
  - Never unloaded, also after a missing symbol (as the C++ daemon).
- `satellite/crates/pulsar-audio/src/engine/mod.rs` — Yandex VQE (echo cancellation, beamforming, noise reduction) and phrase spotters from the firmware's libyandex_evil.so. The safe wrappers ([`Lib`], [`Vqe`], [`SpotterConf`], [`Spotter`]) and [`spotter_layout`] are public for ww_offline; `Engine` is the daemon's use of them.
- `satellite/crates/pulsar-audio/src/frontend/capture.rs`
  - Frames to read at once, as the device granted (never more than one VQE chunk).
  - Non-blocking: reads never wait inside ALSA, so a stop never hangs in snd_pcm_readi.
- `satellite/crates/pulsar-audio/src/frontend/mod.rs` — Microphone front-end: ALSA capture (mic + speaker-feedback channels, layout per Model) -> Yandex VQE (AEC / beamforming / noise reduction, per-model preset) -> Yandex phrase spotters (stock models from /system/vendor/quasar/spotter_models): the wake word ("Алиса"/"Яндекс"), the optional on-device «Рикардо» detector, and, optionally, the command model ("стоп", "громче", ...).
- `satellite/crates/pulsar-audio/src/frontend/processing.rs`
  - The FFT window is fed by capture-sized chunks; passing the VQE output frame (512/256) instead disables music analysis on every model (the MIDI regression).
  - The custom detector is active: the stock model id ("alisa", kept for rollback) must not select the rule, or the Ricardo word loses its pre-roll.
- `satellite/crates/pulsar-audio/src/lib.rs` — Microphone front-end of the daemon: ALSA capture -> Yandex VQE -> wake word and command spotters -> 16 kHz stream, and music features of the speaker reference. The Yandex engines come from the firmware's libyandex_evil.so (C API, loaded with dlopen; never copied into the repository).
- `satellite/crates/pulsar-audio/src/ricardo.rs` — Safe wrapper around the C++ microWakeWord detector (`ricardo/microwakeword.cpp`).
- `satellite/crates/pulsar-audio/src/wake_events.rs` — Public facade of contract v1: the implementation lives in `pulsar-wake-events`, with the former paths for the controller and tools here.
- `satellite/crates/pulsar-bt/src/bus.rs` — D-Bus BlueZ and BlueALSA: the `GetManagedObjects` snapshot, signals in receive order with a timestamp and start order, A2DP candidates and the phone volume.
  - Before `GetNameOwner` the sender cannot be verified, but the receive order already matters: signals are marked on receipt, not when the actor handles them. On a queue overflow the state is re-snapshotted.
  - A new pair after the snapshot is not counted as known until the mode is explicitly enabled; removing and re-pairing the same path also makes a new pair.
  - The `settle` barrier confirms that signals are queued but not that they are applied; a brief name-owner change and return between snapshots is checked too.
  - A failure of one adapter flag must not leave the other enabled; AVRCP and the other control calls are bounded by a timeout.
- `satellite/crates/pulsar-bt/src/lib.rs` — Incoming A2DP over the stock BlueZ and BlueALSA, with a managed ALSA output (docs/bluetooth.md, "Audio-output ownership"). `BtAction` is the AVRCP-remote commands to the connected phone: the `bt` action strings and the `org.bluez.MediaPlayer1` methods.
- `satellite/crates/pulsar-bt/src/pcm.rs` — Incoming A2DP output: one ALSA stream for all generations of the session.
  - A generation is unique and at first closed for output; the claim is taken by the stream once, but the generation stays gated until revoked. After a revoke the old admission's queue is void, even if the gate opens again at once.
  - Even a non-blocking `writei` can stall on the dmix semaphore: an already-reserved write cannot be interrupted, but it does not hold the gate.
  - The first buffer after opening is indistinguishable from the continuation of the old stream: it waits for the admission decision, and the second buffer serves to capture without building a queue. A new front replaces the old buffer.
  - On cancellation during `snd_pcm_open` the output is closed without configuration; on an error the remaining frames are not played out. `snd_pcm_recover` on suspend can wait for resume indefinitely, so ESTRPIPE is handled with `prepare`.
- `satellite/crates/pulsar-bt/src/policy.rs` — Permission, the pairing window, known pairs, the owner and the phone start order.
  - A status-source change AVRCP → PCM does not make the old front new. An explicit off and on may return the former admission but cannot displace local music that started after the observed phone start.
- `satellite/crates/pulsar-bt/src/service.rs` — The Bluetooth actor and the controller handle: the capability probe at start, taking over the stock player, phone selection, PCM admission by start order.
  - During the PCM check the adapter may have changed: the rollback snapshot accounts for those signals too, without extending the overall probe window.
  - AVRCP can outlive the A2DP break itself; a new PCM open does not mean a new start of an already-running stream. Only a pause after a confirmed Playing separates a new AVRCP start; the initial Paused may be stale.
  - BlueZ may restart while BlueALSA is unavailable: old confirmations do not prove the adapter is closed to new pairs. The controller gets a front only together with output readiness.
- `satellite/crates/pulsar-bt/src/stock.rs` — Ownership of the stock `bluealsa-aplay`: the `v2` snapshot, the `.pending` marker, the `.pulsar-bt-lock` lock, stopping through the init script and restoring through `ctl.sh bt-restore`.
  - First `.pending`, then the snapshot, then the first mutation: after a failure between steps either there is no snapshot or it can only be restored. A snapshot without an adjacent marker means a confirmed takeover.
  - The flock carries across `exec` as the same open file description; the shell holds it until the end of `stop`, even if Pulsar already exited, and is not killed on timeout: `stop` may still change the system.
  - The BlueALSA plugin registration is looked for in the stock `conf.d` too, included via `<confdir:alsa.conf>`.
- `satellite/crates/pulsar-call/src/codec.rs` — The call codec and uplink upsampling.
- `satellite/crates/pulsar-call/src/config.rs` — Call configuration: the intercom endpoint, device token and CA.
  - The service base without a trailing `/`, for example `https://intercom.example/v1`.
- `satellite/crates/pulsar-call/src/ffi.rs` — The crate's only `unsafe` module: FFI to the firmware build's libopus (`@opus`).
- `satellite/crates/pulsar-call/src/jitter.rs` — The downlink jitter buffer: ordering, loss, adaptive depth and PLC.
- `satellite/crates/pulsar-call/src/lib.rs` — Calling the speaker: the station as the STATION endpoint in the `home.v1.IntercomService`.
- `satellite/crates/pulsar-call/src/machine.rs` — The pure call state machine: no I/O, only input events and decisions.
- `satellite/crates/pulsar-call/src/rtc.rs` — WebRTC media on `str0m` (sans-IO) over one UDP socket.
- `satellite/crates/pulsar-call/src/service.rs` — The call actor: signaling + media + assembling and emitting audio.
- `satellite/crates/pulsar-call/src/signaling.rs` — The intercom signaling client: Connect JSON over HTTP/1.1 (`home-proto`).
- `satellite/crates/pulsar-clock/src/clock.rs` — 4-digit 7-segment clock, one sysfs LED per segment (names per `Model`), and the clock actor.
  - Every 20 ticks (~5 s) all segments are rewritten even if unchanged (sysfs state may be changed by others); animation frames in between do not count.
- `satellite/crates/pulsar-clock/src/clock/tests.rs`
  - Never below the lowest level that still lights while the user wants it on.
- `satellite/crates/pulsar-clock/src/lib.rs` — 4-digit 7-segment clock (sysfs LEDs per `Model`) with its content layers and stock animations, and the ambient light sensor (iio `ltr308als01`).
- `satellite/crates/pulsar-clock/src/light_sensor.rs` — Ambient light sensor: iio device "ltr308als01". Lux = in_intensity_input when present, otherwise (in_intensity_raw + in_intensity_offset) * in_intensity_scale. Gain/integration defaults are set by the firmware (/etc/light-sensor.conf) and left untouched. Polled.
  - strtod's numeric prefix (after leading white space) of a decimal sysfs value; None when there is none. Decimal only: no inf / nan / hex forms, which sysfs never gives.
- `satellite/crates/pulsar-core/BUILD.bazel`
  - Linux-only: the crate uses Linux syscalls/libc ABI. macOS `bazel build //...` skips it through target_compatible_with instead of failing.
- `satellite/crates/pulsar-core/src/ambient.rs` — Ambient-light dimming factor shared by the clock and the LED ring: log-shaped (dark room ~0.02, 10 lx ~0.4, >= 500 lx full), low-pass filtered, with hysteresis so that sensor noise around a step boundary does not make the LEDs flicker between two levels.
- `satellite/crates/pulsar-core/src/compat.rs` — The armhf build targets glibc 2.23 (the Mini's userland), which has no `getrandom` (glibc 2.25), yet Rust's standard library references it. This is the syscall wrapper for every 32-bit ARM binary and test harness (all of them link pulsar-core). On the 2.30 userlands (Lite 2, Mini 2, armhf Midi images) the binary still resolves to this definition, the same syscall as libc's.
- `satellite/crates/pulsar-core/src/fmt.rs` — Number formatting of `state.conf`, byte-compatible with the C++ daemon (`Settings::save` wrote floats with a default ostream, `Settings::load` read them with strtof): C++ and Rust binaries replace each other on the stations and roll back to `.prev`, both reading the same file.
- `satellite/crates/pulsar-core/src/lib.rs` — Shared runtime pieces of the pulsar daemon: logging, the actor supervisor and timers, network helpers, volume curves and small types used across services.
- `satellite/crates/pulsar-core/src/logger.rs` — Pulsar's `tracing` backend with the C++ daemon's behaviour: stderr lines "HH:MM:SS.mmm L file:line msg", collapsing of identical consecutive records, and a bounded sink queue that the ESPHome server streams to API clients (SubscribeLogs).
  - API clients that do not read fast enough lose the oldest lines.
  - Raw write(2), not std's stderr lock: this runs under GLOBAL, and code holding std's stderr lock while logging would otherwise deadlock on the lock order.
- `satellite/crates/pulsar-core/src/runtime.rs` — The process thread's [`Supervisor`]: every actor is spawned through it, and `main` waits on the same instance at teardown.
- `satellite/crates/pulsar-core/src/sys.rs`
  - The "C" locale, created once; null if newlocale failed. Kept as an address: `locale_t` is a raw pointer, and the object is immutable and never freed.
- `satellite/crates/pulsar-core/src/timers.rs` — Per-actor timers keyed by the actor's own enum, with the firing order of the C++ `Loop`: every wake-up takes a snapshot of the due keys and returns them in the order they were last armed; a key cancelled or re-armed by the handling of an earlier key of the same snapshot is skipped. Actors rely on this order where two timers come due on the same tick.
  - Stand-in for a deadline past the end of `Instant`: never, for a daemon.
- `satellite/crates/pulsar-core/src/volume.rs`
  - Raw control value of volume `v` (0..1). Level p = v * top level, piecewise linear through the model's map. With `VolumeCurve::min_step` any audible volume is at least the lowest stock step (the map's second point): the stock firmware never sets the raw values …
- `satellite/crates/pulsar-core/tests/log_sink.rs` — The installed logger end to end: the process-wide sink queue and its notification. One test per binary, since the logger is global.
- `satellite/crates/pulsar-core/tests/own_target.rs` — Tools' own log targets end to end: records of a target registered with `add_own_target` (before or after `init_logger`) reach the sink like pulsar's; others stay foreign. The records come from `log`, so this also covers the `tracing-log` bridge used by third-party crates. One test per binary, since the logger is global.
- `satellite/crates/pulsar-deconz/src/host.rs` — The host's view of the network: what a deCONZ client wrote over the radio's current state, deCONZ's endpoint slots, and the erase-then-form sequence zigpy drives.
- `satellite/crates/pulsar-deconz/src/lib.rs` — The deCONZ coordinator protocol of the Station Midi's Zigbee radio.
- `satellite/crates/pulsar-deconz/src/params.rs` — deCONZ network parameters: the table a ConBee answers, and what the host may write.
- `satellite/crates/pulsar-deconz/src/server.rs` — The Midi's Zigbee radio offered to Home Assistant (ZHA) and Zigbee2MQTT as a network coordinator speaking the deCONZ serial protocol (ConBee/RaspBee) over TCP: ZHA (zigpy-deconz) connects to `socket://<ip>:<port>`, Zigbee2MQTT to `tcp://<ip>:<port>` with adapter "deconz". The port is advertised over mDNS as `_zigbee-coordinator._tcp` (radio_type=deconz), which ZHA discovers by itself.
  - Replies waiting for a client that does not read: beyond this it is dropped (the radio's traffic must not pile up in the daemon's memory).
  - An acceptor provided by the embedder is the listener: do not replace it.
  - A connection, client input, or room to write. Cancel-safe: the write branch reports exactly the bytes it took as `Wrote(n)`, and a cancelled future is never the one that wrote them (the `select!` returns that branch). [`Server::handle`] drains the count.
  - a write error inside flush() must not come back here What was already answered goes out first (C++ wrote every reply at once).
  - seq 0: zigpy numbers its requests 1..255, so this never matches one of them.
  - A host ignoring the "free slots" flag must not fill the radio's queue (or the daemon's memory) with requests.
- `satellite/crates/pulsar-deconz/src/slip.rs` — deCONZ's framing: SLIP (0xC0 ends a frame, 0xDB escapes) with a 16-bit two's complement checksum, LE, after the frame: `[command][seq][status][frame length LE16]...`.
- `satellite/crates/pulsar-deconz/src/types.rs` — APS/NWK values shared by the deCONZ server and the zigbee coordinator: frames, network state, lightweight descriptors, and the two ports between them.
  - A count byte: lists never hold more than the radio's 32 clusters.
- `satellite/crates/pulsar-deconz/tests/server.rs`
  - APS ACK + NWK security (deCONZ)
  - The test client never takes its output: replies pile up until 64 KiB.
- `satellite/crates/pulsar-dsp/src/endpoint.rs` — Experimental local end-of-utterance detector for the voice pipeline.
  - Per-dialog detector. Feed pre-roll chunks with `post_wake = false`, then live chunks with `post_wake = true`. An end is only reported after sustained speech was seen *after* the wake word was handled.
  - Live evidence must itself last: pre-roll may fill [`Self::above`] but never counts here, and five live chunks starting from `Waiting` qualify exactly as five later ones do.
  - The arbitration backlog can exceed the trailing-silence window on a delayed scheduler, so feed it through the same path: an end found there must not be lost.
  - No live speech follows: never end, keep waiting for a command.
- `satellite/crates/pulsar-dsp/src/level.rs` — Signal levels in dBFS: the single place that turns the mean square into decibels and the single place that rounds to 0.1 dB (the station arbitration compares the `%.1f` string).
- `satellite/crates/pulsar-dsp/src/lib.rs` — Pure audio-path DSP: ring buffers, dBFS levels, the FFT spectrum, the endpoint detector and the WAV container. No FFI, no station model, no threads: all covered by host tests, including the golden spectrum data.
- `satellite/crates/pulsar-dsp/src/ring.rs` — One ring buffer for every audio queue: the FIFO capture → processing, the pre-roll ring and the wake-event recording ring. Capacity and chunk size are in elements; old elements are evicted, so memory is bounded regardless of the reader's pace.
- `satellite/crates/pulsar-dsp/src/spectrum.rs` — Music features from the speaker reference channels of the capture (what the station itself plays, after the softvol): 8 bands, loudness, beats. One VQE chunk per call (512 samples at 16 kHz after decimation, 256 on the Mini 3 and Mini); the FFT runs every 512 samples, on the front-end's processing thread.
- `satellite/crates/pulsar-dsp/tests/spectrum_golden.rs` — SpectrumAnalyzer against the C++ analyzer (tests/golden/spectrum.txt): a sine scenario (three tones and noise, then a fade-out), silence (with a quiet tone fading through the silence threshold) and a beat sequence (80 Hz kicks, strong, weak and one too early), on the Lite 2 layout (48 kHz, chunk 1536, 1 speaker channel) and the Midi one (96 kHz, chunk 3072, 4 channels).
- `satellite/crates/pulsar-esphome/src/key.rs` — The Noise key file `api_key` (base64 of 32 bytes, as ESPHome `api: encryption: key`): written by HA auto-provisioning (NoiseEncryptionSetKeyRequest) or `ctl.sh api-key`.
  - Fail-closed without a random key (getrandom failed): every Noise handshake is rejected as a wrong key, and plaintext as "requires encryption" (`has_key`).
  - Reads the key file. No file / empty / zero key means no key. An unreadable file or not base64 of 32 bytes is fail-closed: someone wanted encryption on, there is no fallback to plaintext; a random key lets nobody in until the file is fixed (or removed).
- `satellite/crates/pulsar-esphome/src/lib.rs` — The ESPHome Native API server: exposes the speaker to Home Assistant as an assist satellite, media player and helper entities (port 6053; plaintext until a Noise key is provisioned, then Noise). There may be several clients (HA, a log viewer, probes): states go to every subscriber, the voice pipeline to one owner.
- `satellite/crates/pulsar-esphome/src/server.rs` — The API-server actor: TCP transport (plaintext or Noise by the client's first byte), connection limits and keepalive, the voice-pipeline owner among several clients, the log stream, the encryption key. Entity messages are in `server/entities.rs`, command parsing in `server/commands.rs`.
- `satellite/crates/pulsar-esphome/src/server/commands.rs` — Entity and voice-assistant messages: HA commands, validated as in the C++ server, turn into an `ApiEvent`.
- `satellite/crates/pulsar-esphome/src/server/entities.rs` — Entities: DeviceInfo, ListEntities, typed states (replayed on SubscribeStates, sent to subscribers on publish) and the 60-second diagnostics.
- `satellite/crates/pulsar-esphome/src/server/tests.rs` — The server on a `LocalSet` with clients over `tokio::io::duplex`: the golden C++-reference capture, plaintext and Noise, voice ownership and preemption, backlog, the key, timeouts.
- `satellite/crates/pulsar-esphome/src/server/tests/entities.rs` — Entities: boundary command checks (as the C++ server), subscription and state replay, gating by `Capabilities`, voice events.
  - HA asked for "on" under the hardware mute: the controller publishes the real "off" after every command, so the server must not deduplicate identical states.
- `satellite/crates/pulsar-esphome/src/transport.rs` — Transport and the listening socket behind traits: the server does not know about `TcpStream`, and the tests run on `tokio::io::duplex`.
- `satellite/crates/pulsar-esphome/src/types.rs` — The server's domain types: device, configuration, controller events and entity values. Numeric values are the protocol's (api.proto / aioesphomeapi), as in C++ `api_server.h`.
- `satellite/crates/pulsar-esphome/src/voice.rs` — Voice-pipeline ownership: pure rules, no I/O.
- `satellite/crates/pulsar-esphome/tests/log_stream.rs` — SubscribeLogs end to end through the installed logger and the public API. Alone in its binary: the log sink is process-wide.
- `satellite/crates/pulsar-hw/src/input.rs` — Buttons via evdev (devices matched by name in /proc/bus/input/devices, names per Model). Station Midi: touch keys "awinic_sar", mute switch "mute"; Station Lite 2: touch keys "aw9610x", mute switch "gpio-keys"; Station Mini 3: touch keys "aw933xx", mute switch "gpio-keys";
  - The value file of mute line `gpio` under `dir` (/sys/class/gpio), exported if nobody did. A global GPIO number only names this pin on the kernel it was read from (on the Midi, 475 is Wi-Fi SDIO), so the line is never configured: no `direction`, no `edge` …
  - Stuck-key guard: a release that never arrives must not block later presses.
  - Drops a device for the reopen timer; keys still held will never be released.
  - Resolves when `fd` is readable, Err when the reactor cannot poll it (the device is then closed for the reopen timer); never without a device.
- `satellite/crates/pulsar-hw/src/input/tests.rs`
  - The guard lets the next press through although the release never came.
  - An output is never taken over (nor reconfigured).
- `satellite/crates/pulsar-hw/src/leds.rs` — LED ring (+ logo) of the Station Midi (24 + 6 RGB) and Lite 2 (3 RGB, no logo); layout per Model.
  - Do not leave the last frame lit after the daemon exits.
- `satellite/crates/pulsar-hw/src/lib.rs` — Hardware UI of the supported Yandex Stations (layout per `Model`): the LED ring (+ Midi logo) and the touch / mute buttons. All via framebuffers, sysfs and evdev; no Yandex code.
- `satellite/crates/pulsar-mdns/src/actor.rs` — The responder actor: one UDP socket, rtnetlink and the announcement schedule. The DNS packets themselves are built by the pure `dns` module.
- `satellite/crates/pulsar-mdns/src/actor/tests.rs`
  - Further events of the burst do not push the check back.
- `satellite/crates/pulsar-mdns/src/dns.rs` — DNS wire format of the responder: typed records, the codec and question answering. No I/O and no runtime; the packets are byte-identical to the C++ responder's (tests/golden/mdns.txt).
- `satellite/crates/pulsar-mdns/src/lib.rs` — mDNS (RFC 6762/6763) responder: advertises DNS-SD service instances over IPv4 under one host name. Answers PTR/SRV/TXT/A/ANY queries for each service, its instance and "<host>.local", lists every service type in "_services._dns-sd._udp.local", announces on start, on `add_service`/`set_txt` and when the address or link changes (rtnetlink, with a 30 s poll as fallback), and sends goodbyes when the …
- `satellite/crates/pulsar-media/src/backend.rs` — The firmware GStreamer backend of the player: one playbin per channel, the GLib thread that owns the default main context, and the process-wide one-time GStreamer initialisation.
  - Process-wide GStreamer initialisation: dlopen + gst_init + environment, once. The running player (GLib thread, pipelines, ANNOUNCE output) belongs to the handle and stops with it, but the slot is never released: as before, a process starts at most one player …
  - Claims the one player slot of the process. It is never released: a failed or finished player still means "already started", exactly like the previous static flag.
- `satellite/crates/pulsar-media/src/core.rs` — Audio playback through the GStreamer build bundled with the Yandex firmware into the ALSA playback PCM (`Playback::pcm`: dmix + softvol). Two independent channels: Music - media_player content, can be paused / ducked. Announce - TTS, announcements, earcons; plays over (ducked) music. Decoded by its playbin, played by the ANNOUNCE writer of `pulsar-playback` instead of an alsasink.
  - The GLib thread's machine: GLib dispatches every source of the default main context (bus watches, timeouts, idle commands) on that thread. GStreamer calls made by the machine never dispatch sources themselves, so the borrow is never re-entered.
  - ANNOUNCE never retries, even a 5xx.
- `satellite/crates/pulsar-media/src/gst.rs` — The firmware's GLib and GStreamer (/system/vendor/quasar/libs/libquasar_gstreamer.so), loaded with dlopen and used without headers. Every unsafe call of the player lives here.
  - are never unloaded (the handles live in the static Api).
  - Preload libiconv so libglib.so's DT_NEEDED "libiconv.so" resolves without LD_LIBRARY_PATH. A failed load keeps the libraries already opened (never dlclose: their initialisers may have registered state, e.g. GLib types, that outlives a close).
  - (getenv) on another thread at this moment would race; the daemon calls pulsar_media::spawn() before it starts any other service thread, so none exists yet.
  - TLS backend for souphttpsrc (https://): glib-networking's OpenSSL module is linked statically into libquasar_gstreamer.so; loading it with a NULL module registers it as a static type.
  - its own. The tag is a plain integer, never dereferenced.
- `satellite/crates/pulsar-media/src/lib.rs` — Playback through the firmware's GStreamer (channels Music / Announce; Announce is played by the ANNOUNCE writer of `pulsar-playback`) and the master volume (ALSA "Master Playback Volume", softvol of the model's playback PCM).
- `satellite/crates/pulsar-media/src/mixer.rs` — Master output volume: the softvol "Master Playback Volume" of the model's playback PCM (`Model::playback_pcm`) on card 0 (2 values, 0..255, linear in dB, Midi -60 dB..0 dB; TLV mute=0, i.e. raw 0 is the bottom of the range, not silence), on the stock curve of the model (`Model::volume_map`): volume v is platform level v * top level.
- `satellite/crates/pulsar-media/src/player.rs` — Audio playback through the GStreamer build bundled with the Yandex firmware into the ALSA playback PCM (`Playback::pcm`: dmix + softvol). Two independent channels: Music - media_player content, can be paused / ducked. Announce - TTS, announcements, earcons; plays over (ducked) music. Decoded by its playbin, played by the ANNOUNCE writer of `pulsar-playback` instead of an alsasink.
- `satellite/crates/pulsar-media/tests/mixer_golden.rs` — Mixer curves against golden vectors of the C++ reference (tests/golden/curves.txt; the unit tests of src/player.rs read soup_status.txt and to_uri.txt from the same harness).
- `satellite/crates/pulsar-metrics/src/catalog.rs` — Metric catalog of `pulsar_*`: the names the daemon exports.
- `satellite/crates/pulsar-metrics/src/http.rs` — Minimal HTTP/1.1 endpoint: `GET /metrics` on the LAN interface.
- `satellite/crates/pulsar-metrics/src/lib.rs` — Prometheus metrics of the Pulsar daemon on the station.
- `satellite/crates/pulsar-metrics/src/metrics.rs` — Atomically updated metric state. Every recorder only does relaxed atomic loads/stores, so the audio processing thread and the call loop never block or allocate here.
- `satellite/crates/pulsar-metrics/src/system.rs` — Host metrics from `/proc` and `statvfs`. The parsers are pure so the unit tests run on fixtures; [`Collector`] adds the two reads that need the live system (the CPU delta between scrapes and `statvfs`).
  - `/proc/stat` first `cpu` line. Unknown columns are ignored, so newer kernels do not break the parse.
- `satellite/crates/pulsar-model/src/detect.rs` — Station model detection from devicetree / `quasar.cfg`, and the per-process ALSA settings.
- `satellite/crates/pulsar-model/src/lib.rs` — The hardware description of the supported Yandex Stations: a set of capability structs where a missing device is expressed through `Option` or an enum, not empty strings and zeros.
- `satellite/crates/pulsar-model/src/profile.rs`
  - true: any audible volume is at least the map's second point (the stock firmware never sets the raw values below it).
  - Midi, frontend_probe 2026-10-28, one talker at 1-2 m: "alisa" confirms with event 5 and the 1st-stage hit (event 3) always comes in the same chunk, so it anchors nothing; "yandex" confirms with event 2 and never reports event 3. Both get a fixed length.
  - Lite 2, frontend_probe 2026-10-28, one talker at 1-2 m: both models confirm with event 2 (1st stage) and never report a 1st-stage hit (event 3), so the length is fixed.
  - p3 + q3 form the colon; the rest are auxiliary dots/icons maind never lights for the time.
- `satellite/crates/pulsar-playback/src/announce.rs` — The ANNOUNCE output: one writer thread that plays decoded PCM on the model's playback PCM with the priming / padding / drain policy measured on the stations. The policy itself ([`Announce`]) is generic over [`PcmDevice`], so the tests run it on a fake device; the realtime wrapper ([`Output`]) owns the socketpair, the reader thread and the writer thread.
  - While stalled: tops the device up with silence so it never runs dry.
- `satellite/crates/pulsar-playback/src/call.rs` — Streaming output of the caller's voice: a small buffer instead of the `Announce` policy.
- `satellite/crates/pulsar-playback/src/device.rs` — The playback PCM device port and its ALSA implementation: opening with the output gates on, the hardware/software parameters every first-party writer uses, xrun recovery and the reopen backoff shared by the writers.
- `satellite/crates/pulsar-playback/src/fake.rs` — In-memory [`PcmDevice`] for policy tests: it plays what the writer queues and exposes the operations the tests need to drive (play out, fail the next open / write).
- `satellite/crates/pulsar-playback/src/lib.rs` — The playback output shared by the ANNOUNCE writer (`pulsar-media`) and the Sendspin sink: one PCM device port ([`PcmDevice`]), xrun recovery, the reopen backoff, statistics and the ANNOUNCE priming / padding / drain policy ([`Announce`]).
- `satellite/crates/pulsar-playback/src/stats.rs` — Output statistics of a Sendspin-style writer: frames written, the delay the device reported, xruns and the net rate against wall-clock time.
- `satellite/crates/pulsar-probes/Cargo.toml`
  - Diagnostic binaries only: never linked into the station daemon. Each `src/bin/*.rs` keeps its historical name, which docs, skills and tools/ refer to.
- `satellite/crates/pulsar-probes/src/bin/alsa_abi_probe.rs` — No audio is played: the null PCM exercises ALSA's near/get pointer ABI without hardware. Run on versioned Midi and unversioned Lite 2 firmware after cross-building this tool.
  - alias=no: the library has only the current ABI (unversioned, no __snd_* exports).
- `satellite/crates/pulsar-probes/src/bin/api_selftest.rs` — Self-test harness for the ESPHome API server: runs it with printing event handlers so a real client (aioesphomeapi, tools/esphome_check.py, Home Assistant) can be pointed at it. No mDNS: HA does not discover it.
- `satellite/crates/pulsar-probes/src/bin/frontend_probe.rs` — Runs the microphone front-end without the daemon (stop the service first: the capture device has one user) and prints its events, plus once a second: VQE chunks, audio chunks, music frames, the captured rate and how far the processing thread is behind (FIFO).
- `satellite/crates/pulsar-probes/src/bin/hw_probe.rs` — Hardware probe, run with the daemon stopped. usage: hw_probe leds [state_ms=2000] cycle LED states, effects, music styles (synthetic music at 30 fps), dump sysfs; ring dark after exit hw_probe input [seconds=15] print buttons and the mute switch hw_probe clock [state_ms=2000] time, number, timer, levels, animations, text, face, code, music levels;
  - The handles do not report whether their device opened (the daemon does not need it): the ring's framebuffer, first sysfs LED or I²C bus, and any clock segment, stand in for C++ open().
- `satellite/crates/pulsar-probes/src/bin/lan_probe.rs` — Probe of the LAN services next to a running daemon: use alternative arbitration ports and the `_pulsartest._tcp` service type only (docs/stations.md).
- `satellite/crates/pulsar-probes/src/bin/player_probe.rs` — Player/Mixer probe. Run with the daemon stopped. usage: player_probe <music_uri> <announce_file> <http_base> [https_url] 0. Mixer: set_volume(v) / mute / unmute with v = min(current volume, 0.2), each read back with amixer; playback below runs at v (0.2 = raw 82 on the stock curve, the port's test cap). Nothing plays while the master is muted (raw 0).
  - try_lock: a panic while the lock is held must not deadlock the hook; a poisoned lock still holds the values to write back.
- `satellite/crates/pulsar-probes/src/bin/sendspin_probe.rs` — A Sendspin player without the daemon, for tools/sendspin_server.py (run with the station service stopped). usage: sendspin_probe [port=18928] [name=pulsar-test] [seconds=120] [state_dir=/tmp/pulsar-test/sendspin]
- `satellite/crates/pulsar-probes/src/bin/update_probe.rs` — Update probe: checks the OCI source and updater without the daemon. usage: update_probe versions a release_newer() table for several describe strings (no network) update_probe check [owner/repo | ghcr.io/owner/name] the latest release and its layers as the daemon sees them update_probe download <title> [repo] downloads the latest release's layer and checks its digest update_probe install --binary <path> …
- `satellite/crates/pulsar-probes/src/bin/ww_offline.rs` — Offline evaluation of a stock spotter model on a recording made on the device: raw capture WAV (S16, layout of the detected model, e.g. `arecord -D hw:0,1 -c 8 -r 48000` on the Lite 2, or `frontend_probe --record`) -> Yandex VQE -> spotter. The spotter channel layout is derived from the model like the daemon does.
- `satellite/crates/pulsar-probes/src/bin/zigbee_probe.rs` — Zigbee probe: the Midi's radio without the daemon. usage: zigbee_probe [port] the coordinator (pulsar's coordinator firmware must be in the radio) and its deCONZ server (default 6639; the daemon serves 6638), for zigpy / Zigbee2MQTT zigbee_probe info the running firmware (0x0900) zigbee_probe flash <image.ybl> write a radio firmware image The daemon must not run its Zigbee role at the same time: …
- `satellite/crates/pulsar-probes/tests/update_probe.rs` — `update_probe` against the C++ probe: tests/golden/versions.txt is the stdout of C++ `update_probe versions` (tag rust-port-base, host build zig c++).
- `satellite/crates/pulsar-sendspin/BUILD.bazel`
  - The C ABI over sendspin-cpp (shim/sendspin_shim.cpp), only for the stations. zig links its libc++ statically; the former Makefile added the same link-lib after the static sendspin libraries to keep the static link order.
- `satellite/crates/pulsar-sendspin/build.rs` — Compiles the C shim over sendspin-cpp and links the library statically when the former Makefile provided its per-arch build (PULSAR_SS_SRC, PULSAR_SS_BUILD). Bazel host builds do not set them and leave cfg `sendspin_ffi` unset; the station Bazel build sets the cfg and links the `cc_library` shim in crates/pulsar-sendspin/BUILD.bazel instead of running this script.
  - zig links its libc++, libc++abi and libunwind statically (see docs/architecture.md, "C++ linking (sendspin-cpp)"). cc already emits this library right after the shim, that is before the sendspin libraries;
- `satellite/crates/pulsar-sendspin/shim/sendspin_shim.cpp` — See sendspin_shim.h. Policy (formats, pairing, visualizer layout, persistence, ALSA output) lives in the Rust service; this file only maps the C ABI onto sendspin-cpp.
  - Every listener and provider of the client. The callbacks are Rust functions and never unwind. The overrides the library calls on its main loop thread run inside ss_loop / ss_start / ss_destroy, whose catch(...) takes anything they throw (e.g.
  - sendspin-cpp is compiled with -Dfprintf=pulsar_filtered_fprintf: its host log writes every line with fprintf(stderr, ...), and this redirects them through the Rust redactor first, so a pairing PSK id or an SP: token never reaches the daemon log.
- `satellite/crates/pulsar-sendspin/shim/sendspin_shim.h` — C ABI over sendspin-cpp's SendspinClient with the player, metadata, controller and visualizer roles, for the Rust service (src/ffi.rs mirrors every declaration here; both sides assert the struct layouts). No C++ exception leaves an ss_* function: each one catches everything and returns its failure value.
- `satellite/crates/pulsar-sendspin/src/actor.rs` — Main-loop event handling and the service actor. The callbacks of sendspin-cpp run on its main loop thread; [`EventHandler`] is their single handler: it applies the sink request, logs the event, publishes the protocol state and records the stream edges whose 1 s hold the actor applies.
- `satellite/crates/pulsar-sendspin/src/event.rs` — sendspin-cpp's main loop events as the service receives them from the shim, and the sink request each one makes inside its callback.
- `satellite/crates/pulsar-sendspin/src/ffi.rs` — Bindings of shim/sendspin_shim.h and a safe `Client` over them. Every unsafe block of the crate is here.
  - One sendspin-cpp client with all its roles. Not `Send`: every call (and the drop, which stops the library and joins its threads) happens on the thread that created it, which is the library's main loop thread. The listener is never called back into from here.
- `satellite/crates/pulsar-sendspin/src/gain.rs` — Software duck gain of the Sendspin output: a linear ramp over 80 ms for a full-scale change, applied per frame to 16-bit PCM (the only depth the player advertises). Float operations in the order of the C++ sink, so both produce the same samples.
  - Scales `frames` interleaved S16_LE frames of `data` into `out`, ramping from `gain` toward `target` one step per frame (`rate` must not be 0). Samples round to nearest even, as lrintf.
- `satellite/crates/pulsar-sendspin/src/lib.rs` — Native Sendspin player (Music Assistant's synchronized streaming protocol) on the official sendspin-cpp client library, through the C shim in `shim/`. Roles: player (own ALSA sink on the playback dmix), metadata, controller (transport commands), visualizer (8 log bands 40 Hz–7.6 kHz, loudness, beats → `MusicFrame`).
- `satellite/crates/pulsar-sendspin/src/proto.rs` — Plain protocol values shared by the actor and the C ABI layer (no FFI types here, so the actor builds and its tests run on the host).
- `satellite/crates/pulsar-sendspin/src/secrets.rs` — Redaction of pairing secrets in log lines. The sendspin-cpp host log writes directly to stderr (`fprintf`). Only the Bazel station build compiles sendspin-cpp, and it does so with `-Dfprintf=pulsar_filtered_fprintf`, so the shim passes every line through [`redact`]. The legacy `build.rs` path links prebuilt sendspin libraries made elsewhere and does not filter them;
- `satellite/crates/pulsar-sendspin/src/service.rs` — The Sendspin player service: one sendspin-cpp client in server-initiated mode (the library listens on ws://<ip>:<port>/sendspin; the controller advertises `_sendspin._tcp` over mDNS).
  - The operator pairs with the six-digit code; the provisioning PSK never enters a log.
- `satellite/crates/pulsar-sendspin/src/sink.rs` — ALSA output of the Sendspin player on the model's playback PCM (dmix, mixed with the GStreamer channels). `configure` / `release` run on the runtime thread (stream start / end), `write` on the library's sync task; the PCM is opened lazily by `write`, so the runtime thread never blocks on it.
  - No stream yet (or the device is closed): start the first frame at the new gain instead of ramping down from 1.0. A desktop/phone volume change before playback is immediate.
  - A request that arrived while `io` was held (request()'s try_lock failed) must not wait for the next write: a release may be the last event, and the device would stay open.
- `satellite/crates/pulsar-sendspin/src/state.rs` — Reported stream state. Music Assistant ends and restarts the stream on every seek / skip (~10 ms apart); a stop or pause comes with group state "stopped" (just before or just after the stream end, seen on a Midi). A stream end without it is held this long, so a restart does not flap the HA media state and the music displays. The audio itself stops at once (the sink is released on every end).
- `satellite/crates/pulsar-sendspin/src/store.rs` — Identity and pairing storage behind [`IdentityStore`]. The file implementation keeps the C++ daemon's exact format (one file per persistence key, raw bytes, the `unpaired_access` switch), so a pairing made by either binary keeps working under the other; the in-memory one is for tests.
- `satellite/crates/pulsar-sendspin/src/stub.rs` — Build without sendspin-cpp (host `cargo test`, clippy of the station targets): same API, `spawn` always fails, so no handle ever exists.
- `satellite/crates/pulsar-sendspin/src/visualizer.rs` — Accumulates the server's visualizer stream (loudness and beat on the drain thread, spectrum frames too) into the `MusicFrame` the LEDs and the clock consume.
- `satellite/crates/pulsar-ui/src/clock.rs` — Clock content layers and their priority: pairing code > volume > voice > update > one-shot > timer > temporary layer > text/face > music levels > time. The pure part of `pulsar-clock/src/clock.rs`: no tokio or sysfs.
- `satellite/crates/pulsar-ui/src/clock_fx.rs` — Pure rendering of the 7-segment clock animations: the stock voice / ringing / player / boot patterns and the music level meter. The stock envelopes were measured from the Lite 2's /system/vendor/quasar/ledpatterns/clock/*.binscled.zst (the Midi ships only ringing, the same); nothing of those files is used at run time.
- `satellite/crates/pulsar-ui/src/font.rs` — Glyphs of the 7-segment clock (bit i = segment 'a' + i), text layout and the static content drawn from glyphs: numbers, the time, timer countdowns, pairing codes, faces.
- `satellite/crates/pulsar-ui/src/led_fx.rs` — Pure rendering of the LED ring / logo content: voice states, one-shots, effects and music styles. Colours are "perceptual" 0..1 values; the LED output squares them (gamma 2).
  - Anything but "Blue" is the stock violet: an unknown key in `state.conf` must not change the look.
- `satellite/crates/pulsar-ui/src/led_fx/tests.rs` — Golden frames of the C++ renderer (`hw/led_fx.cpp` of tag rust-port-base, compiled on the x86_64 host with `zig c++ -std=c++20 -O2 -mfma` and a one-off harness: clang's default -ffp-contract=on then fuses the same `a * b + c` sites as the station builds). Each line of tests/golden/led_fx.txt is `<kind> <params> | r g b ...` with every channel as the hex bits of its f32.
- `satellite/crates/pulsar-ui/src/leds.rs` — Composition of the LED-ring layers (+ Midi logo): layer priority, fades, time and the RGB frame. The pure part of `pulsar-hw/src/leds.rs`: no tokio, sysfs or output.
  - Global cap: never drive LEDs above 80 % PWM.
  - Idle is never drawn: voice_shown() is false.
- `satellite/crates/pulsar-ui/src/lib.rs` — The pure station-UI domain: rendering and layer composition of the LED ring and the 7-segment clock, without tokio, sysfs, I/O or `pulsar-model`.
- `satellite/crates/pulsar-ui/src/music.rs` — The shared music source for the ring and clock: Sendspin takes priority over the speaker, and frame "freshness". Both implementations used to duplicate this in `pulsar-hw/src/leds.rs` and `pulsar-clock/src/clock.rs`.
- `satellite/crates/pulsar-ui/src/types.rs` — UI domain types instead of strings: ring effects, clock and ring music styles, clock faces, case color. String parsing is via [`FromStr`], the option lists are [`Effect::ALL`], [`MusicStyle::ALL`], [`ClockMusicStyle::ALL`], [`ClockFace::ALL`].
- `satellite/crates/pulsar-update/src/actor.rs` — The update actor: commands from the handle, one check or install at a time, events to the controller. The job is a separate supervisor task with its own `CancellationToken`.
- `satellite/crates/pulsar-update/src/error.rs` — An update error with a `fatal` flag: auto update no longer installs a fatal release (bad checksum, binary does not start), while a network error deserves a retry. Home Assistant sees the error text, so it is kept verbatim.
- `satellite/crates/pulsar-update/src/http.rs` — The update HTTPS client on reqwest: rustls with the ring provider and roots from the firmware CA bundle. HTTP/1 only; the body is read into memory with a limit. The error is typed, the response status separated from transport.
- `satellite/crates/pulsar-update/src/installer.rs` — The installer: downloads and verifies assets, tries the new binary and swaps files atomically. The filesystem and running `--version` are here, the network behind `ReleaseSource`.
- `satellite/crates/pulsar-update/src/lib.rs` — pulsar updates from the OCI artifact in GHCR: the "Firmware" entity in Home Assistant finds the latest release, reads the version and layer digests from the manifest, downloads `pulsar-<arch>.bin`, checks the layer digest, `SHA256SUMS` and start (`--version`), then swaps the installed binary (the previous one stays as `.prev`).
- `satellite/crates/pulsar-update/src/source.rs` — The release source: an OCI image in GHCR. An anonymous pull token, the `latest` manifest, layers by the `org.opencontainers.image.title` annotation.
  - `https://ghcr.io/` or a local test server.
- `satellite/crates/pulsar-update/src/test_server.rs` — A local HTTPS server for the client and installer tests: rustls with a test CA from tests/data. The files are baked into the test binary (`include_str!`), so there is no CARGO_MANIFEST_DIR / runfiles ambiguity.
- `satellite/crates/pulsar-update/src/version.rs` — The release version: the `vMAJOR.MINOR.PATCH` tag and the `git describe` build string (`v1.2.3-4-gabc1234`, `v1.2.3-dirty`) or a bare hash without tags.
- `satellite/crates/pulsar-wake-events/src/capture.rs` — Audio windows of wake events, inside the audio processing thread: a ring of the `VQE_OMNI_WITH_GAIN` stream (the detector's input), the hit / near-miss events of the Ricardo detector and the user-reported miss. Finished buffers leave through a bounded channel; this module never touches files and only allocates when an event starts or finishes.
  - Recording switched off (or the detector stopped): pending windows are discarded, the ring must not keep the audio either.
- `satellite/crates/pulsar-wake-events/src/contract.rs` — The wake-event contract v1: the `<id>.json` sidecars, `stats.json` and the model manifest.
- `satellite/crates/pulsar-wake-events/src/lib.rs` — Wake-event recording for the Ricardo detector (contract v1): the audio windows of confirmed hits, near-misses and user-reported misses, their WAV + JSON sidecars, retention and stats.
- `satellite/crates/pulsar-wake-events/src/logic.rs` — Pure decisions of wake-event recording: ids and UTC text, retention, the near-miss peak and window sizes. No I/O here, so every rule of the contract is unit-tested next to it.
- `satellite/crates/pulsar-wake-events/src/writer.rs` — The wake-event writer thread: WAV + sidecar files, `stats.json`, the in-memory index, retention and the labels the controller asks for. All blocking file work of the feature lives here, off the audio thread.
  - A dry-run hit never reaches the controller: its outcome is final here.
  - The hit's window finishes 1 s after the confirming chunk; an outcome of a dialog that never started (arbiter_lost, a quick cancel) comes earlier.
- `satellite/crates/pulsar-wake-events/tests/contract_golden.rs` — Byte compatibility of contract v1: `golden/contract_v1.txt` is the output of the former hand-written JSON writer (taken from `git show HEAD` before the switch to serde) on a set of fixtures, including the number format, field order, escaping and the trailing newline.
- `satellite/crates/pulsar-zbhci/src/bytes.rs` — Byte order helpers for the Zigbee radio and deCONZ protocols: Zigbee and pulsar's 0x0Axx radio messages are little endian, stock zbhci fields big endian. Readers take at least as many bytes as they decode; callers check the length first.
- `satellite/crates/pulsar-zbhci/src/frame.rs` — Framing of the Midi's Zigbee co-processor: Telink zbhci.
  - The length field is 16 bits; payloads never come near it (the radio takes 0xF9).
  - Normal frames carry at most 0xF9 bytes; only the crash report is longer. A stray 0x55 with a bogus length must not hold back the frames behind it.
- `satellite/crates/pulsar-zbhci/src/lib.rs` — Transport of the Station Midi's Zigbee co-processor: Telink zbhci framing and the serial link with its stop-and-wait ACKs, retries, hardware reset and boot detection.
- `satellite/crates/pulsar-zbhci/src/link.rs` — The serial link to the Midi's Zigbee co-processor: zbhci framing, stop-and-wait ACKs, retries and the reset/boot lines.
  - Opens the tty and hardware-resets the chip; [`LinkEvent::Boot`] follows once its application runs. Must run inside the tokio runtime (the tty is registered with its reactor);
  - Handlers never touch the codec or rx (only the reset pulse's timer clears them).
  - Spontaneous restart (watchdog or crash): what is in flight never gets its ACK.
  - never leave the radio held in reset
- `satellite/crates/pulsar-zbhci/src/link/tests.rs` — Test harness of the link: an in-memory radio on a duplex, recording reset/boot lines and a pseudo-terminal for the real tty path.
  - A tty whose other end is gone (pty master closed: hangup, EIO) must not spin: reading stops, timers go on (the ACK times out), then next() just waits. Run on its own thread so a regression fails on the deadline instead of hanging the test run.
  - A real tty through Link::open: an empty non-blocking read with VMIN = VTIME = 0 returns 0 bytes, which must not count as a hangup. Input arriving in separate chunks keeps being read; only closing the pty's master ends reading, once, without spinning.
- `satellite/crates/pulsar-zigbee/src/coordinator.rs` — Zigbee coordinator on pulsar's coordinator firmware (radio/coordinator, a network co-processor): the chip runs the stack and the trust center, the host chooses the network (PAN ID, extended PAN ID, key, channel, coordinator IEEE address, frame counter) and gets every APS frame, ZDO included.
  - deCONZ options: 0x01 APS security, 0x02 NWK security (always on here; APS bit 0x02 would turn it off), 0x04 APS ACK, 0x08 fragmentation; the rest are APS tx options as they are.
  - [dst mode][dst][dst ep][src mode][src 2|8][src ep][profile][cluster][lqi][rssi] [security][length][asdu]
- `satellite/crates/pulsar-zigbee/src/flasher.rs` — Writes an application image into the Midi's Zigbee radio through its resident bootloader ("Yandex Bootloader v1.0.02": boot line held while reset is pulsed, then a text menu on the same UART at 115200: "1. upload ybl", "2. run", prompt "BL > "; the image goes over XMODEM, 128-byte blocks, CRC-16 or checksum as the receiver asks). This is maind's own update path (ncp_manager.cpp updateFirmware);
  - Never write menu keys or an image into a regular file.
  - Blocking (~25 s for an image), with no way to stop it: run it off the runtime thread, with nothing else holding the tty. `progress` gets 0..1. Errors are logged.
- `satellite/crates/pulsar-zigbee/src/flasher/tests.rs`
  - Nothing reached the radio: the closed slave reads as EIO (or end), never as data.
- `satellite/crates/pulsar-zigbee/src/lib.rs` — The Station Midi's Zigbee radio in one of its roles, and the orchestration around it.
- `satellite/crates/pulsar-zigbee/src/roles.rs` — The radio's roles: `state.conf` `zigbee_role=` value, Home Assistant select option and firmware family (top byte of the image version, `radio/*/version_cfg.h`).
  - pulsar leaves the radio alone (whatever firmware it has keeps running); the default, so an install never writes the radio on its own.
  - `state.conf` value → mode. Anything else, including "coordinator" (Yandex's gateway firmware, which pulsar no longer drives), is `Off`: the radio is never written without a choice in HA.
- `satellite/crates/pulsar-zigbee/src/router.rs` — The Midi's radio as a Zigbee router in somebody else's network (Zigbee2MQTT, ZHA, ...): it runs pulsar's router firmware (radio/router), which joins and leaves on command and otherwise forwards on its own. Over zbhci: 0x0045 -> 0x8045 network info, 0x0002 network steering (join), 0x0005 leave + factory new; unsolicited 0x8906 joined, 0x8920 `[event][status]` (1 started: status 0 = on a network;
- `satellite/crates/pulsar-zigbee/src/service.rs` — The Midi's Zigbee radio in one of its roles: off: pulsar leaves the radio alone (whatever firmware it has keeps running); the default, so an install never writes the radio on its own; coordinator: pulsar's coordinator firmware (radio/coordinator, installed next to the daemon), a deCONZ coordinator for ZHA and Zigbee2MQTT (Coordinator + DeconzServer);
  - Firmware identification and the deCONZ host do not change the status by themselves (what they change goes through changed()).
  - A flooding LAN client must not starve the other actors.
- `satellite/crates/pulsar-zigbee/src/test_util.rs`
  - Reset / boot files that do not exist: the link boots at once without driving anything.
- `satellite/crates/pulsar/src/controller/call.rs` — Calls in the controller: a call to the speaker is an "intercom", the speaker answers itself.
- `satellite/crates/pulsar/src/controller/entities.rs` — HA connection and entities, buttons, the light sensor, Zigbee and updates (controller.cpp "HA connection", "entities", "updates"). `Publisher` keeps the entity-facing state and publishes it; HA option texts are parsed here only.
  - The button's latch cuts the microphones in hardware: there is nothing to switch on, and HA must not stay "on" after asking for it.
  - Privacy: a mute must not be undone by a power cut right after it. A failed write is logged and stays pending; the mute itself is in effect either way.
  - A write cut short by a power loss must not unmute the station.
  - An install that ended without a new binary, or never started: HA sees the update entity idle again, the clock shows the time.
- `satellite/crates/pulsar/src/controller/logic.rs` — Decisions of the controller that depend only on their inputs (controller.cpp), kept apart for the host tests.
  - The volume to start with and whether it was migrated from `volume=` of an earlier build (then persisted). `volume2=` is authoritative; `volume=` keeps the raw level of the pre-curve mapping (`from_legacy`), or of the stock curve for `volume_curve=2`.
- `satellite/crates/pulsar/src/controller/logic/tests.rs`
  - Neither: the mixer's volume, never above 0.3.
  - A build whose version does not parse never updates itself.
  - The button never sets the software mute.
- `satellite/crates/pulsar/src/controller/media.rs`
  - "Announcement volume", 0..1: a floor on the model curve for spoken announcements and TTS answers only. Speech gain is `max(curve(announce), curve(master))` capped at unity; on hardware-volume models that is always the master (see `announce_gain`).
  - Announce channel gain: mute zeroes it, speech is never ducked; earcons and the timer ring stay on the master volume. While speech plays, ducked music is held at least 12 dB under the speech gain (`music_gain`).
- `satellite/crates/pulsar/src/controller/mod.rs` — Glue between Home Assistant (ESPHome API), the microphone front-end, playback and the hardware UI (C++ controller.cpp). Voice-satellite behaviour follows OHF linux-voice-assistant (satellite.py). The controller owns its state and every service handle; the services report through channels, which `run` serves one event at a time (no re-entrant hooks as in C++).
  - Updates: releases of this fork on GitHub, never upstream. The first check waits for the network after boot; auto_update stays off by default, so a custom binary is not replaced silently;
  - Loop timers of the C++ controller. Intended difference: C++ armed an independent timer on every call, so with two error rings pending update_ui ran at the earlier deadline (and again at the later one);
  - Ends a LISTENING / PROCESSING phase HA never advances.
  - Next event of an optional channel; never ready without one.
  - Wake→TTS-start latency, once per wake run. `None` for a run opened without a wake word and for every TTS start after the first: a follow-up answer in the same run must not add a second sample, and playback time is deliberately excluded (the sample is taken …
- `satellite/crates/pulsar/src/controller/ports.rs` — The controller ports: what it calls on the services, and nothing more.
- `satellite/crates/pulsar/src/controller/session.rs` — The voice session: the dialog with Home Assistant, follow-up, the TTS report, announcements and earcons (controller.cpp "voice pipeline"). A phase with data instead of a set of flags.
- `satellite/crates/pulsar/src/controller/tests.rs` — Scenario tests of the controller on fake ports: the real `Controller`, `Store` and `select` take no part, only the domains and port calls.
  - The first sample is taken when playback starts; later TTS starts in the same run (a follow-up answer) must not add another.
- `satellite/crates/pulsar/src/controller/voice.rs` — Voice pipeline, wake word arbitration, announcements and local voice commands (controller.cpp "voice pipeline", on_command).
  - The wake word works as a stop word while ringing. A ringing station takes the turn so that its neighbours do not start a dialog.
  - Everything after this point is live post-wake speech held during the decision; the detector must not treat it as pre-roll evidence.
  - The cut answer's completion never closes its dialog (the id changes below), so its sidecar gets the outcome here.
  - HA applies AnnounceFinished by forcing idle: an answer's report must not arrive over the new dialog's listening state.
  - Without it a run HA never ends (lost connection state, a hung agent) would leave the ring listening, the microphone streaming and the wake word ignored.
  - Announcements do not take over the dialog phase, and their end leaves any dialog alone. HA cancels its own running pipeline before it announces (assist_satellite async_internal_announce), so a dialog still active here is either ending (its RUN_END or the …
- `satellite/crates/pulsar/src/controller/wake.rs` — Wake-word arbitration between stations: claim, the decision window and the lost turn (controller.cpp "wake arbitration", `docs/voice.md`, "Arbitration between stations").
- `satellite/crates/pulsar/src/controller/wiring.rs` — Controller assembly: loading settings, the service spawn order and building `Deps`.
- `satellite/crates/pulsar/src/crash.rs` — Crash report straight to stderr (the log file), same format as the C++ daemon: everything in the handler is async-signal-safe (no allocation, no std::io). The deployed binary is stripped; resolve the addresses with `addr2line -f -e build/<arch>/pulsar.debug` (non-PIE: addresses are absolute).
- `satellite/crates/pulsar/src/main.rs` — pulsar: Home Assistant voice satellite for Yandex Stations (Midi, Lite 2, Mini 2, Mini). usage: pulsar [--version | state_file]
- `satellite/crates/pulsar/src/settings.rs` — `state.conf`: one `key=value` per line. Byte-compatible with the C++ daemon (controller.cpp `Settings`), so a binary rolled back by supervise.sh, or rolled forward, reads what the other wrote: numbers as C++ ostream writes them (`%g`, 6 significant digits) and reads them (`strtof`), booleans `0` / `1`, `zigbee_flash_failed` in lowercase hex without `0x`.
  - Dry run of the Ricardo detector: record, never answer (the "Wake: тестовый режим" setting, Russian in `state.conf`).
  - The C++ `Settings::load` loop: lines split at '\n' only (a '\r' stays in the value), the key up to the first '='; unknown keys and lines without '=' are skipped.
  - A store over `values` that never read `path` (tests).
- `satellite/crates/pulsar/src/settings/tests.rs` — The fixtures in tests/golden/settings/ are taken from the C++ reference (rust-port-base): Settings::load and Settings::save from controller.cpp, moved unchanged into a temporary host harness built with `zig c++ -std=c++20 -O2`. save_*.conf is `save` of the values below; load_*.out is `load` of load_*.in then `save`. Edited by hand since: `wake_preroll` (after `clock_music`; 0 in load_odd.in);
  - A write that fails half-way (here ENOSPC from /dev/full behind the temporary name) must not be renamed over the good file.
- `satellite/crates/pulsar/src/version.rs` — Set by the release build: the VERSION file and HEAD's commit date (`--define=pulsar_version`, `--define=pulsar_build_time` via satellite/version.bzl); defaults are "unknown".
- `satellite/deploy/asound.conf` — Mini: dmix over hw:0,0 so GStreamer's two channels and Sendspin can share the speaker. Selected through ALSA_CONFIG_PATH by the daemon (Model::apply_env) when this file exists; includes the firmware's normal config first so hw:, ctl. and /etc/asound.conf definitions keep working.
- `satellite/deploy/boot.sh` — Boot hook, started in background by /etc/init.d/S99zpulsar (written by pulsar-install), which rcS runs after the firmware's S97quasar / S99quasar (onboot.sh: adbd, quasar in background). Stations set up by older installers may also start it from /data/quasar/rootkeeper.sh. If /data/pulsar/enabled exists: stop the Yandex stack started by onboot.sh and run pulsar under a restart loop.
  - Never stop the Yandex stack when there is nothing to replace it with.
  - Once per boot: two hooks (S99zpulsar and a leftover rootkeeper.sh line) may start this at the same time, and both would pass the pidof checks below before either supervisor exists. Never removed: releasing it before the exec would reopen that window;
  - never two supervisors Supported models only (see satellite/crates/pulsar-core/src/model.rs); anything else keeps the Yandex stack. The first-generation Mini has no yandex,* compatibility entry: the Amlogic S420 board id alone is not Yandex-specific, so …
- `satellite/deploy/ctl.sh` — pulsar control: enable | disable | restart | reload | rollback | status | log | api-key | bt-restore enable - stop the Yandex stack, run pulsar now and on every boot disable - stop pulsar, start the Yandex stack again (also after reboot) reload - restart the supervisor and the daemon (after supervise.sh was replaced);
  - `rollback` installs `.prev` after restoring stock Bluetooth; `bt-restore` restores the adapter flags and the stock player after pulsar stops. The snapshot cannot be read before the lock: another restore may have replaced it already. Without `flock` a new takeover is forbidden, but a station with no snapshot needs no restore. The stock init script checks both the exe and the process name; both flag writes address one BlueZ instance, even if the name was hijacked.
- `satellite/deploy/dist.sh` — Assembles the release archive for one host OS: pulsar-install, both daemon builds, the Midi radio's firmware images, dropbear and the device scripts in the repository layout (pulsar-install finds them next to itself). Usage: satellite/deploy/dist.sh <out.zip|out.tar.gz> <pulsar-install binary> (needs: bazel build ...:station_binary for both arches copied to satellite/build/<arch>; radio/build.sh;
- `satellite/deploy/supervise.sh` — Keeps pulsar running while /data/pulsar/enabled exists. Log: /tmp/pulsar.log (tmpfs, rotated at 1 MB, one .1 kept).
  - An old `ctl.sh` does not guarantee the player is restored on `disable` or rollback, so a takeover is allowed only under the `pulsar-bt-owner-lock/2` protocol. The inode pinned to this boot is started (the name `pulsar` is needed for `pidof`); on a binary swap the snapshot is not re-bound to another inode, and a new `boot_id` does not apply the previous boot's flags. No stack starts until ownership is restored; on `disable` `ctl.sh` decides whether to start the stock stack.
- `satellite/deploy/test-bt-ownership.sh` — An isolated test of the Bluetooth-ownership protocol for `ctl.sh`, `supervise.sh` and `tools/station.sh` without a station: fake `stat`, `readlink`, init script and `/proc` simulate another UID, a crash loop, rollback, old scripts and interrupted operations.
- `satellite/station_binary.bzl` — Strips the station binary and keeps a separate debug file.
- `satellite/version.bzl` — Build-time version environment for the station binary.
- `ssh/build.sh` — Builds static (musl) dropbear + OpenSSH sftp-server with zig into ssh/out/<arch>/ for aarch64 (Station Midi) and armhf (Station Lite 2). Usage: ssh/build.sh (host tools: zig >= 0.13, curl, make; ZIG=/path/to/zig to override)
- `ssh/start.sh` — Starts dropbear SSH on port 22 (root, blank password allowed: -B). Installed to /data/dropbear; started at boot by /etc/init.d/S99zpulsar (written by pulsar-install). Independent of adbd: never touches adb.
- `tools/deconz_read.py` — Read-only deCONZ client for pulsar's coordinator (docs/stations.md, "Zigbee radio").
- `tools/esphome_check.py` — ESPHome API check harness for pulsar (aioesphomeapi, see requirements.txt).
- `tools/ha_firmware_deploy.py` — Install a published pulsar release on a station through Home Assistant.
- `tools/sendspin_server.py` — Sendspin test server for pulsar.
- `tools/station.sh` — Station helper (docs/stations.md). Never commit station addresses. PULSAR_TAG: free-form tag of the work holding the lock (one word, no spaces).
- `tools/test_ha_firmware_deploy.py`
  - The token value must never appear on stdout/stderr.
