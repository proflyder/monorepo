# Open work

Open items only. Facts: `STATE.md`; commands: `OPERATIONS.md`. Priority: P1 is
security, reliability and recoverability; P2 is infrastructure checks and
improvements; P3 is acceptance and new work.

## P1: security and reliability

- [ ] **ha-config-sync reload: live check.** Since #587 it logs every reload and
      verifies that new scripts and rest commands appear. After the next merge
      that adds a script, check that it works without a manual `script.reload`.

- [ ] **Fields that only the old `helm` manager owns.** Flux does not remove
      them. A stale `spec.configMaps` kept Alertmanager from starting after a
      restart on 2026-12-24 and was removed by hand. Next: list the managed
      fields of the objects that were installed with `helm` before Flux and
      remove what the charts no longer set. Only the heartbeat reports an
      Alertmanager that does not start.

- [ ] **Slow image pulls take services down.** On 2026-12-24 a pull took 12 to 14
      minutes on a slow link. `mcp-gateway` (`Recreate`) stops before the new
      image is pulled, so chat and alert delivery were down that long. Two
      HelmReleases timed out after 8 minutes and rolled back with no retry.
      Next: pull images before the switch and let failed upgrades retry.

## P2: infrastructure checks and improvements

- [ ] **`pulsar-motion:stream_test` was flaky on CI.**
      `streams_frames_to_a_listener_then_stop` counted frames by wall clock; on a
      busy runner the hub idle-flushed and sent a 2-frame packet instead of 5
      (run 50761635342). The test now runs in lockstep (feed one period, wait
      for its 10 frames). Close after a week of green CI without reruns.
- [ ] **`code-index:cli_tests` failed once on CI.**
      `adding_from_a_subdirectory_or_a_worktree_registers_the_project_once`: `git
      worktree add` could not open `.git/worktrees/linked/locked` (PR #660). A
      guess is a background `git gc` or `prune` after the commit. Next: turn off
      `gc.auto` and `maintenance.auto` in the test's `git` helper and repeat it
      under load.
- [ ] **`pulsar/satellite:bt_ownership_test` under heavy load.** #610 fixed the
      `supervisor did not start` race. Under extreme CPU load one run of 24
      still failed with `test pulsar not running`: the daemon may miss the 2 s
      wait in `station.sh`. Close after a week of green CI without reruns.
- [ ] **Built-in HA intents: live check.** #587 closed the Russian collisions for
      music, volume and timers in the templates. Say a few of those phrases to
      the speaker and check that our intents answer.
- [ ] **Command repair: live check.** Say a few commands after the wake word and
      look at the `command_repair` outcomes in the voice-proxy log. How often the
      wake word leaks into the text on the real speaker is unknown. "Turn on"
      plus a misheard PC name may be taken by the built-in HA media search
      before it reaches the repair.
- [ ] **Voice path leftovers.**
      - `script.reload` from `ha-config-sync` during a ring stops `alarm_loop`,
        and the alarm goes silent. The alarm guard should cover script reloads,
        not only restarts.
      - If the announce script call times out, the phrase can be spoken twice.
      - HA does not report `announcing` for this player, so the idle check on
        that state never matches.
      - List item numbers in a streamed answer can be spoken.
- [ ] **agent-host-personal: refused egress to `*.oaiusercontent.com`.** The log
      shows one burst at the start of a CLI session: seven regional hosts, all
      refused in the same millisecond. Turns succeed, so the allowlist stays
      closed; open it only if a feature turns out to need these hosts.
- [ ] **Spotify junk matches: live check.** Since #587 `music_queue_build` rejects
      weak matches as `low_confidence`. Ask for a queue with a nonsense title
      and check that it is reported as missed.
- [ ] **CLI agent login on CT 103.** `gh` is logged in. The CLI agent is not, and
      is needed only for agents that run on the bb server itself. Next: log it in
      as user `bb` before the first such run.
- [ ] **Bulb.app keeps the system audio permission: live check.** #592 signs it
      with a local certificate. Create the certificate on the Mac
      (`solutions/bulb/engine/README.md`, macOS signing), reinstall, and check
      that the permission survives the next reinstall.

- [ ] **Volume claim `secrets-gateway-state`.** Nothing mounts it any more.
      Owner: delete it in the cluster by hand.
- [ ] **Rest of the audit.** Open findings are in [`AUDIT.md`](AUDIT.md). Three
      wait for a decision by the owner: SRV2-12, AND3-19, AND5-21. APP2-06
      (alert rules) and APP1-15 (GPU tests) can be done at any time.
- [ ] **With the next change under `platform/deploy*`.** Such a change releases
      every service image, so these wait for one: CI1-24, and `CURRENCY_WEBHOOK_URL`,
      which `platform/deploy-rs/src/render.rs` renders and nobody reads.
- [ ] **With the next Pulsar change.** Each merge there is a release, so these
      wait: CI1-04, STA2-10, and `RICARDO.md`, which still describes the removed
      `deploy-station` job.
- [ ] **bb-home-dispatcher.** Status rows have no `idempotencyKey`, and a worker
      start that was interrupted is marked as failed.
- [ ] **Scheduler order and bulk enable.** Commands due in the same second run in
      the order of their ID hash. Enabling many alarms at once is rejected when
      one of them is in the past.

## P3: acceptance and new work

### Android: VPN home

- [ ] **Acceptance of the built-in VPN on the phone.** The client (#373, #375,
      #377) and `/v1/vpn/profile` (#372) are merged. Check: profile issuance at
      home, WireGuard away from home, fallback to OpenConnect with `51820/udp`
      closed, auto-connect, the QS tile, always-on. Details:
      `projects/mobile/android/README.md` (VPN).
- [ ] **Native OpenConnect (libopenconnect over JNI) instead of the external
      client.** Build `libopenconnect` (LGPL) and its dependencies (GnuTLS +
      nettle/gmp or OpenSSL, libxml2, zlib, lz4; stoken optional) for
      `arm64-v8a` with the NDK toolchain as Bazel `cc_library`/foreign rules, a
      thin JNI bridge (`setupTunFd`, `obtainCookie`, `makeCstpConnection`,
      `mainloop`, `setClientCert`, login form callbacks) and our own
      `VpnService` handing it the tun fd. It plugs in as another `VpnTransport`
      under `transport/<protocol>/` plus a `@Binds @IntoSet` line in
      `VpnBindings`; the `.p12` password would then be stored encrypted next to
      the container. Estimate 3 to 5 days, mostly the hermetic C build and
      licences.

### Station and voice

- [ ] **Rare voice repeats left after #622.** Found by reading the code only.
      Home Assistant may resend a phrase if it loses the connection to
      `voice-proxy` before the answer; a finished agent answer may be announced
      twice if the HA call times out after it ran. Next: a request ID from HA
      to the chat store, if `voice_route` logs ever show a repeat.
- [ ] **Home Assistant announcements during a call.** They play over the call.
      Next: decide whether to hold them until the call ends.
- [ ] **Intercom: lost client.** The server can take up to about 15 minutes to
      notice a client that vanished without closing its stream.
- [ ] **BLE gateway: raw Wi-Fi key.** A key of 64 hex digits is written in quotes,
      so it is read as a passphrase. Write it without quotes.
- [ ] **Timers and resume on the station.** A paused timer can stay on the clock
      after a reconnect (STA4-08). A refused resume is only logged, and the end
      of a Sendspin queue counts as a pause (STA4-13).
- [ ] **Ducking at the wake word: live check.** With `nearest_answers` on, music
      now ducks when the claim starts. The setting is on on the home speaker: say
      the wake word over music and listen for the duck. The restore after a lost
      claim needs a second speaker.
- [ ] **Acceptance of `v0.5.1020` (upstream `v0.6.2`).** Check the HA switches
      "Wake sound" and "Clock colon blink" (keys 42/43) and, live, «Рикардо,
      стоп» in a wake word dialogue (goes to HA) and from the button (cancels
      locally). Later releases are installed, so `pulsar.prev` is not the build
      before this change; the rollback is a revert in `develop`.
- [ ] **Pre-roll 256 ms.** The current build uses `PrerollRule::Fixed(8)`;
      the baseline was n=3 and the first syllable may be clipped. Next: a live
      check of «Рикардо, отмена», «который час», «сколько времени» and other
      phrases. Rollback: `pulsar.prev`.
- [ ] **Local endpointing: live test.** The rule was chosen on recordings mixed
      with music and speech, not on the speaker. Under 10 minutes, volume and
      music set by the owner, silence after each phrase:
      1. Quiet room: three wake commands, three answers to a question, one of
         them a single word.
      2. Two phrases with a half-second pause in the middle.
      3. A normal wake word, then a quietly spoken answer.
      4. Own music with vocals: two wake commands, two follow-up answers.
      5. Music or TV from another device: the same four.
      6. No answer to a question: the dialog closes by itself.

      Read the `listening ended by` lines. Accept if no phrase is cut and at
      least 9 of 10 runs in parts 1 and 4 end within 1.6 s of the last voice.
      Part 5 is information only. Rollback: `local_endpointing=0`.
- [ ] **Earcon in the stream HA hears.** The wake sound goes to HA with the
      microphone audio and may start its speech detector on silence. The station
      ignores that audio, HA does not. Next: measure how often HA reports speech
      during the earcon, then consider muting it; a fast command could lose its
      start.
- [ ] **Better input for the end of speech.** The detector uses VQE output 6
      with the microphone gain. Next: record outputs 5 to 8 together in a probe
      while music plays and check whether another one separates the owner from
      the music better.
- [ ] **Wake word v33: CPU and live acceptance.** The speaker has run v33 (one w192
      network distilled from v32, 0.90/8) since 2026-12-18. Next: measure Pulsar
      CPU and compare misses and false hits with v32. Rollback:
      `wakeword-personal.json` (v32), then `wakeword-v28.json`.
- [ ] **Two-stage verifier.** Try a second stage over the wake word on
      confirmed false hits; compare FP/h and recall without worsening current
      acceptance.
- [ ] **Wake-free commands: live check.** Pause music and say «продолжи»
      ("continue"): the spotter now also runs while the speaker's music is
      paused, for 10 minutes. Watch for false resumes from speech in the room
      in that time, and check that «продолжи» does nothing after it. Say «назад» ("back") on both the MA and Spotify Connect
      routes. MA 2.10.8 and 2.10.9 sources offer `previous` over Sendspin, so
      the old failure is unexplained. The log shows whether the command was
      `sent` or `handed over to Home Assistant`; if it is `sent` and the track
      stays, look at the MA log.
- [ ] **Cancel in LISTENING/PROCESSING/SPEAKING.** Quiet API checks passed,
      including voice proxy v6 and free follow-up. Next: a voice check of a
      repeated wake during LISTENING/PROCESSING/SPEAKING and that «Рикардо,
      стоп» stops an alarm.
- [ ] **Live acceptance of expiry to STOP.** Unit, store, bridge, HA template
      and the live no-op guard are checked; a real 15-minute ring has not
      happened. Next: start a loud ring, wait for
      `SCHEDULER_RING_WINDOW_SECONDS` (900 s) and check source/volume/resume
      restore without an HA timer.
- [ ] **Music/MA.** Phone-to-speaker transfer, MA Liked Songs sync and «включи
      любимое» ("play favourites") with an empty playlist.
- [ ] **Phone Bluetooth pairing.** `bluetoothctl devices` on the station is
      empty; HA `bluetooth` is in `setup_retry`; the station adapter is not
      reachable from the HAOS VM. Next: pair on the station, not through HA;
      four presses can drop Wi-Fi.
- [ ] **Personal assistant provider quota.** No fallback on 429. Next: pick a
      local or alternative fallback and check behaviour on provider errors.
- [ ] **Assistant down.** Local timers, alarms and volume must work without the
      LLM. Next: stop agent-host-personal and run local commands and an alarm.
- [ ] **BLE gateway: 3 presses without nRF Connect.** The voice commands to turn
      the gateway on/off are checked. Next: check the physical 3 presses and the
      log entry.
- [ ] **Live acceptance of the voice profile on the speaker.** Quiet checks
      passed: work to agent-host-work, personal plus agent mode to the active
      thread, fail-closed without the personal instance, the profile card in
      Android, ring colour by profile. Next (owner): speak in the work profile
      and confirm the answer came from agent-host-work; then personal without
      agent mode (agent-host-personal, speaker session) and with it; check the
      Blue/Violet colour change and that a work phrase never reaches the
      personal instance.

### Station: install and drift protection

Each stage is its own PR with its own checks; software facts are in
`STATION-SOFTWARE.md`.

- [ ] **One installer.** Extend `pulsar-install` (or add `station-install`) to
      an idempotent install of the whole manifest: versions, sha256,
      permissions, start order, `--dry-run` and a report; the only entry for the
      BLE gateway, dropbear, guard, block, configs and rootfs edits, with manual
      `adb push` as the emergency path. Done when a rerun changes nothing and
      the audit stays `OK`.
- [ ] **One supervisor.** Remove the overlap of `rootkeeper.sh`,
      `supervise.sh` and `S99*`: one supervisor with a declarative process list
      (adbd, ble-gateway, guard, block) and health checks; Pulsar stays under
      its own `supervise.sh` for now. Done when every process comes up after a
      reboot without a second cycle or races.
- [ ] **Guard and gateway visibility in HA.** Publish egress guard state
      (chains, counters), BLE gateway (running, auto, error) and rootkeeper to HA
      as read-only sensors with an alert when they vanish; control stays with
      `ctl.sh`/`start.sh`. Done when a stopped guard/gateway or missing ADB
      raises an alert.
- [ ] **Rootfs edits outside OTA.** Formalise `/system/vendor/quasar` and
      `/etc`: snapshot of originals, version of the applied set, a check after a
      firmware update, rollback; never put these files back into Pulsar OTA.
      Done when new firmware cannot silently break the fortress and the audit
      shows a clear DRIFT.
- [ ] **Drift acceptance.** Make `station-audit --fail-on drift` a regular
      check (scheduled and after updates) and add expected versions from CI to
      the report. Done when the audit is green on the live speaker and in the
      recovery report.

### Scheduler and Android

- [ ] **Home control.** Interactive check of filters and user confirmation of
      actions; HyperOS blocks automated taps. Next: agree a window and check on
      a real phone without touching production devices unannounced.
- [ ] **First test crash in Crashlytics.** App Distribution works
      (`android-distribute` in PR CI). Next: `adb shell am crash
      dev.proflyder.home` and a Crashlytics report.
- [ ] **Live call to the speaker.** The client and the station `pulsar-call`
      (#231) are ready; needs an on-device check: microphone, Opus, AEC, routes,
      lock screen, cancel/hang-up. No live calls have been made.
- [ ] **Incoming calls.** The contract is symmetric and `Watch` already sees an
      incoming `RINGING`, but the UI and `addNewIncomingCall` are a stub (calls
      are rejected).
- [ ] **Push and "find my phone": live acceptance.** The server is rolled out
      (`secret/k8s/home-assistant/phone-push`). Next: grant the three
      permissions on the phone, open the app and check "where is the phone"
      with the screen on, off, in the background and with the app killed, plus
      the "found it" stop and the one-minute auto-stop.
- [ ] **Android Secrets screen.** secrets-gateway and the `secrets.<domain>`
      route are rolled out; the client passes Robolectric tests. Next: enroll
      the phone with a one-time code, pass biometrics, reveal, update, rollback
      and soft delete on a real OpenBao path.
- [ ] **Android acceptance.** The other screens on a real device; then decide
      on an offline cache and a generic task UI.
- [ ] **View model tests stop their coroutines.** The tests of `features/nodes` end
      `viewModelScope` before `Dispatchers.resetMain()`. Check the other features
      that replace the main dispatcher.

### Agent hub

- [ ] **Hub on real machines.** The checks that need one are listed in
      `projects/home/e2e/agent-hub/README.md`.
- [ ] **First agent node.** CT 104 is installed; self-check, reboot, failed update,
      removal and a new installation passed. Next: join the relay, provider
      sign-in, clients; then update it to the version with `agents`, set
      `["codex"]` and run a Codex command through T3. Not tried yet: Chromium inside the T3 unit, T3 with only `CLAUDE_CODE_OAUTH_TOKEN`, a real GitHub App.
- [ ] **Assistant on a node without Claude.** The assistant instance may run only
      Claude, so on a Codex-only node it cannot be enabled. The Codex sandbox needs
      user namespaces, which this instance forbids. Decide: allow them there, run
      Codex without its own sandbox, or keep the assistant on nodes with Claude.
      This concerns only the Linux node.
- [ ] **One provenance check for all installers.** `release-provenance` serves
      the wallpaper engine and the node package. The code-index README and
      `solutions/windows-logon-provider/fetch.sh` rely on `gh attestation
      verify`, and the Windows applier has an own PowerShell check. Decide whether they should use the crate.
- [ ] **Relay isolation check.** Check from inside the relay pod that LAN hosts
      and other services are unreachable, and from outside the LAN that both
      ports are closed.
- [ ] **Relay on a real network.** `hub-transport` and `hub-relay` are tested on
      loopback only. Next: check reconnect times over Wi-Fi and WireGuard with
      packet loss, and that the relay sees source addresses behind its service;
      otherwise all guards share one failure limit.
- [ ] **Mac node.** The owner installed 0.1.64 on 2026-12-27; an agent created files
      (`projects/home/node/MAC.md`). Not checked: Codex there, sleep of the
      computer with an open grant, the notification at the end of a turn, access away
      from home, a forced failed update and `remove`.
- [ ] **Windows node.** The owner installed 0.1.66 on 2026-12-27; Codex and a second agent
      created files, and an approval from the phone works
      (`projects/home/node/WINDOWS.md`). Not checked: sleep of the computer with an open
      grant, the notification at the end of a turn, access away from home, a forced
      failed update and `remove`.
- [ ] **Assistant on an owner-run node.** The assistant part of the Mac and Windows nodes
      is tested with a fake T3. Next, on the Mac: switch it on, enrol one assistant,
      start a task in a new working copy and in the project folder, open the access
      from the phone, restart the Mac, revoke.
- [ ] **Copies of T3 threads.** The receiver is in `projects/home/backup/t3` and is not
      installed. Next: the sender in `mac-node`, the OpenBao path, `admin:t3-backup-install`,
      a first copy, a restore with the real key by the owner, then the alerts. The copy of
      the bb server stays until that restore has worked. The Windows node has no copy.
- [ ] **Guard on a real node.** `hub-guard` is tested on macOS with a relay on
      loopback. Next: run it on Linux under its systemd unit, suspend a laptop
      with an open stream, and enrol a phone with real key attestation. The node
      key is a file; a TPM needs a second `Signer`.
- [ ] **Try the T3 Code adapter against a real server.** `adapters/t3-adapter` is
      tested only with a fake built from the v0.1.17 source. Next: run `tasks`
      in a lab, check sign-in, a restart with an open approval, a launch in a
      new worktree and the lookup of a launch by `clientRequestId`.
- [ ] **Assistant over the agent hub.** Both assistants and the gateway use the Mac
      node; start, result, a second message and stop work there. Next: delete the bb code of
      both services. Also give the model the list of projects: it
      sees them only in the refusal of an unknown name.
- [ ] **Update of an owner-run node misses new folders.** After an update from a version
      without the assistant part, `self-check` fails and the installer ends with an error
      until `assistant on` creates `assistant/`. The update must create the planned folders.
- [ ] **Connector on the real PC.** `hub-connector-windows` is compiled and
      linted for Windows, but its system part has never run. Next: check that the
      TPM key cannot be exported, that Windows Hello creates an ES256 key, that a
      foreign program and a second user are refused, the tray, and the stock app
      at a `127.0.0.x` address. The test for cookies of two nodes does not run on
      macOS; it runs on Linux in CI.
- [ ] **Delivery of the connector.** CI builds the two programs and publishes
      nothing. Decide on installation, start at logon, updates and a code
      signature. A separate Windows account for the connector would keep its
      files away from other programs of the user; decide whether that is worth
      the installation work.
- [ ] **Android client on a real phone.** Not proven without a device and a guard:
      the TLS exporter and hybrid group of the system Conscrypt, access at home with the
      VPN down, the owner check under the own VPN, the time T3 Code needs after the VPN
      or network returns, the end of a dead stream within 30 s, separate T3 Code sessions on `127.0.0.2` and
      `127.0.0.3`, an `agenthub1:` QR code in vendor cameras, invalidation of the
      approval key by a new fingerprint, an enrolment that goes on for minutes with
      the screen off, the tap on an agent notification and the access question.
      Request `ACCESS_LOCAL_NETWORK` before the app targets API 37.
- [ ] **T3 Code after a long outage.** T3 waits up to 5 minutes between attempts and a
      returning VPN does not wake it, only its own return to the foreground or a change
      from offline to online does. The hold in the connector shortens this wait but cannot
      end one already begun. Next: ask T3 upstream to reset the pause on a network change,
      or decide whether Home should notify that the machine is in reach again.
- [ ] **Host rule in the connector.** Decide whether the connector accepts only its
      own address as `Host`. It needs HTTP parsing outside the app-neutral core.
- [ ] **Audit anchors outside the node.** A node administrator can cut the end of
      the audit log. Decide whether the guard sends record hashes to the relay;
      that would be an added message in `hub.tunnel.v1`.

### Infrastructure

- [ ] **Logon provider `1.4.x` on the Windows PC.** The PC has `1.3.15`;
      release `1.4.62` (DLL `HomeKompLogon.dll`) is in GHCR. Next (owner):
      install per `solutions/windows-logon-provider/README.md` and check logon
      and unlock with a pass.
- [ ] **Logon provider: abandoned requests.** The provider should withdraw a
      request it no longer waits for. This needs a DLL change and a check on
      Windows.
- [ ] **Station loses the LAN after a reboot.** The router is online, but
      ARP/ADB/ESPHome are unreachable and BLE Wi-Fi times out; a cold power
      cycle fixes it. Next: collect read-only diagnostics
      (`projects/station/scripts/NETWORK-DIAGNOSTIC.md`); do not change the
      firmware without them.
- [ ] **Voice stage latency: live check.** Pulsar exports
      `pulsar_assistant_stage_seconds` by STT, intent and TTS. Next: after the
      release reaches the speaker, ask one question and check that all three
      stages appear in Prometheus and on the "Колонка — Pulsar" dashboard.
- [ ] **Secure Boot PK `DO NOT TRUST - AMI Test PK`.** Decide only with
      physical access and a plan.
- [ ] **Midi factory/recovery image and raw dump.** Agree on a read-only dump
      from a spare station.
