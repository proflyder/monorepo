# SRV1. agent-host: watch, tracks, Telegram

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are relative to `solutions/agent-host/crates/agent-host/`

## SRV1-14. A track with two pull requests closes when the first one merges

- P3, bug, size S
- Where: `src/tracks/github.rs:289-301`
- Problem: Only the first `github:` source of a track is checked, so its merge closes the track while the other pull request is open.
- Fix: Check every pull request source and close the track only when all of them are finished. S

## SRV1-15. Worker reports can reopen a closed track or leave it "running"

- P3, bug, size S
- Where: `src/tracks/worker.rs:320-338`, `src/tracks/worker.rs:541-560`
- Problem: Closing a track does not stop its worker, and the worker's next report sets the track back to an open status. Separately, a worker that goes idle with an empty answer yields no change, so its card shows it as running forever.
- Fix: Do not change the status of a closed track, and offer to stop its worker. Treat an empty idle answer as "finished without a report". S

## SRV1-19. Two constants have no production use

- P3, dead-code, size S
- Where: `src/watch/mcp.rs:15`, `src/tracks/worker.rs:27`
- Problem: `RUN_TOOL` is not used anywhere. `WORKER_CHOICES` is used only by `tests/tracks.rs:1277`.
- Fix: Delete `RUN_TOOL` and list the choices in the test. S
