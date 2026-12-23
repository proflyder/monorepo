# VOI1. Voice path in Home Assistant

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Path shorthand: `HV` = `projects/home-assistant/ha-voice`, `VP` = `solutions/voice-proxy/crates/voice-proxy/src`,
`CS` = `solutions/ha-config-sync/crates/ha-config-sync/src`. Home Assistant (HA) source was read at tag 2026.10.4;
`docs/STATE.md` names 2026.11.0 as the running version.

## VOI1-27. Documentation that no longer matches the code

- P3, docs, size S
- Where: `HV/README.md` (HA configuration), `solutions/voice-proxy/README.md:48`, `projects/home-assistant/observability/README.md`
- Problem: The secrets list says every key is required but omits `station_base_url`, `spotify_token_payload`, `spotify_play_url` and `spotify_liked_payload`, so an HA rebuilt from it does not load its config. The same section says `input_text` does not restore state; it does, unless `initial` is set. The voice-proxy README says 180 s per upstream request, but it is a read timeout that restarts with every chunk, so a slow stream has no total limit. The observability README omits the `openbao` namespace from the collected logs.
- Fix: Correct the four statements, and add a test that compares `!secret` names with the README list. S
