# Open work

Open items only. Facts: `STATE.md`; commands: `OPERATIONS.md`. Priority: P1 is
security, reliability and recoverability; P2 is infrastructure checks and
improvements; P3 is acceptance and new work.

## P1: security and reliability

- [ ] **Flux does not pick up develop after a merge.** On 2026-12-20
      GitRepository `flux-system` sat on a revision before #578 until a manual
      reconcile; `app-station-updater` waited for `flux-image-policies`. Check
      the `deploy-now` Receiver and intervals so rollouts need no manual step.
- [ ] **agent-host session auto-compaction does nothing.** On both instances
      every session is skipped with `context window unknown`; context grows
      without compaction.
- [ ] **`agent-host compact` panicked in rustls.** CLI subcommands did not
      install a crypto provider (`rustls-no-provider` in reqwest). After the fix
      ships, run `agent-host compact --config /etc/agent-host/agent.yaml --all
      --dry-run` in the pod and check the `window` column: `gpt-6.3-astra`
      should show 258400.
- [ ] **ha-config-sync does not make new scripts available.** After #575 the
      files were applied (`drift 2`), but `script.music_queue_build` appeared
      only after a manual `script.reload` and `rest_command.reload`, although
      `sync.yaml` lists the reload.

## P2: infrastructure checks and improvements

- [ ] **`pulsar-motion:stream_test` was flaky on CI.**
      `streams_frames_to_a_listener_then_stop` counted frames by wall clock; on a
      busy runner the hub idle-flushed and sent a 2-frame packet instead of 5
      (run 50761635342). The test now runs in lockstep (feed one period, wait
      for its 10 frames). Close after a week of green CI without reruns.
- [ ] **Built-in HA intents grab phrases from the speaker.** With the satellite
      bound (it has a media_player) the built-in media intent took «включи …
      плейлист» ("play … playlist") and failed with `failed_to_handle` (fixed for
      playlists in #579). Check our other phrases against the built-in intents.
- [ ] **The «Представься» smoke check writes into live assistant sessions.**
      Each deploy adds it to the personal instance's dialogue history. It needs
      its own session or a marker that keeps it out of history.
- [ ] **Egress to `*.oaiusercontent.com` is closed for agent-host-personal.**
      The log shows constant `egress_denied`; find out what the assistant
      cannot download (files, images) and decide on the allowlist.
- [ ] **The Spotify queue accepts junk matches.** For a nonsense query Spotify
      returns a random track and `music_queue_build` treats it as found. Needs a
      title-to-query similarity check.
- [ ] **Mac: the wallpaper engine sees one of two screens after #572.** Waiting
      for the owner to confirm both screens are on.
- [ ] **CT 103 after #576.** Update the copies of the `bb-home-dispatcher`
      plugin and `bb-dispatch`, remove `dispatcherThreadId` and `compactAt` from
      the plugin config, delete the work dispatcher thread and
      `BB_DISPATCHER_THREAD_ID` from `flux-app-settings`.
- [ ] **WireGuard from outside.** The server on CT 102 works (`51820/udp`,
      checked from the LAN) and the scheduler VPN API is merged (#372). Owner:
      forward `51820/udp` on the router (`projects/home/proxmox/vpn/README.md`),
      then check that `wg-peer-sync` gets no 404 (`journalctl -u wg-peer-sync`)
      and connect from the phone over mobile data.
- [ ] **`gh` and CLI agent login on CT 103.** Needed only for agents that run
      on the bb server itself; threads on the Mac work without it. Log in `gh`
      and the CLI agent as user `bb` before the first such run.
- [ ] **Bulb.app on macOS loses the system audio recording permission.** The
      build is ad-hoc signed, so after a rebuild and reinstall its code identity
      changes, TCC resets the screen and system audio permission, and system
      audio capture does not start. The build and `bulb-engine install` can sign
      with a local certificate; create it on the Mac
      (`solutions/bulb/engine/README.md`, macOS signing), reinstall, and check
      that the permission survives the next reinstall.
- [ ] **`pulsar/satellite:bt_ownership_test` flaked once on CI.** It failed on
      run 50766122700 (job 156657533262) and passed on rerun; the log shows only
      script output and `Terminated`. Find the race. Close after a week of green
      CI without reruns.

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

- [ ] **Roll the computed-version Pulsar onto the speaker.** `v0.6.51` is
      published; the speaker runs `v0.5.1020`. Next: let `station-updater`
      install it (or press `input_button.station_firmware_update`) and check
      `installed_version`.
- [ ] **Acceptance of `v0.5.1020` (upstream `v0.6.2`).** Check the HA switches
      "Wake sound" and "Clock colon blink" (keys 42/43) and, live, «Рикардо,
      стоп» in a wake word dialogue (goes to HA) and from the button (cancels
      locally). Rollback: `pulsar.prev` plus `ctl.sh reload`.
- [ ] **Pre-roll 256 ms.** The current build uses `PrerollRule::Fixed(8)`;
      the baseline was n=3 and the first syllable may be clipped. Next: a live
      check of «Рикардо, отмена», «который час», «сколько времени» and other
      phrases. Rollback: `pulsar.prev`.
- [ ] **Local endpointing.** On by default and persistent (`state.conf`), but
      thresholds are not calibrated. Next: a live check of «Рикардо, отмена»
      and a repeat, normal pauses, continued conversation and the earcon; then
      calibrate onset/release/trailing.
- [ ] **Wake word v33.** The v32 ensemble (0.88/8) has been a stopgap since
      2026-12-18. Candidate v33 (one w192 network distilled from v32, 0.90/8)
      passes the offline bar on 3 of 4 seeds (`WAKE-WORD.md`). Next: the owner
      installs it with `deploy.py --profile
      projects/station/configs/wakeword-v33.json`, then measure Pulsar CPU and
      check live. Rollback: `wakeword-personal.json` (v32), then
      `wakeword-v28.json`.
- [ ] **Two-stage verifier.** Try a second stage over the wake word on
      confirmed false hits; compare FP/h and recall without worsening current
      acceptance.
- [ ] **Wake-free commands.** «продолжи» ("continue") is not recognised by the
      local spotter; «назад» ("back") fails because MA has no previous
      transport. Next: extend the local set or fall back to HA.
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
- [ ] **Recurring generic task schedules.** `EnqueueTask` is one-shot. Next: add
      `SCHEDULE_KIND_TASK` and recurrence tests.

### Infrastructure

- [ ] **Logon provider `1.4.x` on the Windows PC.** The PC has `1.3.15`;
      release `1.4.62` (DLL `HomeKompLogon.dll`) is in GHCR. Next (owner):
      install per `solutions/windows-logon-provider/README.md` and check logon
      and unlock with a pass.
- [ ] **Station loses the LAN after a reboot.** The router is online, but
      ARP/ADB/ESPHome are unreachable and BLE Wi-Fi times out; a cold power
      cycle fixes it. Next: collect read-only diagnostics
      (`projects/station/scripts/NETWORK-DIAGNOSTIC.md`); do not change the
      firmware without them.
- [ ] **Voice pipeline latency instrumentation.** Wake to answer before TTS
      start is measured (#301); there is no STT/intent/TTS breakdown yet.
- [ ] **Secure Boot PK `DO NOT TRUST - AMI Test PK`.** Decide only with
      physical access and a plan.
- [ ] **Midi factory/recovery image and raw dump.** Agree on a read-only dump
      from a spare station.
