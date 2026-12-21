# Artifacts and recovery assets

**Rule:** only what is needed to reproduce or recover belongs here.
TTS research is not recovery-critical; Mini 2 lives in `archive/legacy/mini2/`.
Apart from `wakeword/ricardo-v1/`, everything below is local and not in Git.

| Path | What | Why |
|---|---|---|
| `alice-mitm-bootstrap-2026-10-21.tar.gz` | full bootstrap kit (Bun proxy, certs, source) | stage 1: get ADB back after a factory reset |
| `desktop-originals/alice-mitm-bootstrap-20261026.tar.gz` | legacy source archive | Mac/Quasar recovery |
| `ssh/dropbear`, `ssh/dropbearkey` | static ARM32 binaries | SSH on the station |
| `pcap/station.pcap` | TLS capture | bootstrap diagnostics |
| `firmware/yandexmidi-…zip` | official **Station 2** firmware | **NOT for Midi**; do not flash |
| `wakeword/ricardo-v1/` | baseline v1: model, manifest, config, metrics and dependencies | reproduction and rollback |
| `reference/jarvis.zip` | third-party on-device wake word | reference |
| `prior-session/codex-session-…md` | transcript of an earlier session | historical; **contains secrets** |
| `tts-research-2026-10-26/`, `tts-samples/` | TTS research and samples | research, not recovery |
| `desktop-originals/TTS-voices-20261026.zip` | first TTS voice set | research |
| `desktop-originals/TTS-voices-README.txt` | description of that set | research |

## Important

- `firmware/yandexmidi` is **Station 2**, not the Midi `cucumber`; the firmware
  is not compatible. There is no verified factory or recovery image for Midi.
- Mini 2 downgrade and rollback moved to `archive/legacy/mini2/`; **never run
  them on Midi**.
- `alice-mitm` and `prior-session` are sensitive; see `docs/SECURITY.md`
  (private data).
- Personal models v2+ and their weights are not here: they live in the private
  registry `local-data/wakeword/model-registry/ricardo/` (outside Git); rollback
  profiles are `projects/station/configs/wakeword-*.json`, facts are in
  `docs/WAKE-WORD.md`.
- The full recovery order is in `docs/REBUILD.md`.
