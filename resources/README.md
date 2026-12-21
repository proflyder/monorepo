# Resources: external projects and artifacts

Snapshots of third-party projects and artifacts. **Do not run any of this on
the workstation without a separate task and a backup.** Compatibility and current state: [`../docs/STATE.md`](../docs/STATE.md);
recovery: [`../docs/REBUILD.md`](../docs/REBUILD.md).

| Path | What | Status |
|---|---|---|
| `yandex-station-repo/` | `apkg` + aarch64 packages (340 MB) | reference/candidate |
| `yaff/` | YAM/`.yap`/Midi support | reference |
| `spotiya/` | Spotify Connect Mini 2/armv7 | incompatible with Midi |
| `ya-station-root-shell/` | eMudhra MITM root (Mini 2/Lite) | reference |
| `airplay2-station/` | AirPlay 2 (Mini 3 test) | reference |
| `airplay-fix/` | AirPlay patch for Mini 3 | incompatible |
| `spotify-autostart/spotify.sh` | librespot fragment | broken, do not run |
| `yse/` | Midi package manager | waiting for source |
| `telemetry-yandex-station-privacy.sh` | vibe-coded telemetry script | reference, do not run |

Pulsar and sound pairing moved to `projects/station/`:
`pulsar/` (Pulsar sources in the monorepo) and `resources/quasar-connect-bot/`.

## v3rt3p / Quasar backend

Not here: source and compose are in `archive/legacy/v3rt3p-stack/` +
`repos/` (`UPSTREAM.md`). Recovery only, not an active runtime.

## Rule

Install nothing on the quarantined station without agreement. Every test runs
on a spare speaker, with a backup. Mini 2 rollback and guide:
`archive/legacy/mini2/`, **not for Midi**.
