# Home Assistant, voice, music

Runtime: HAOS VM `100` and K3s VM `101`.

| Path | Contents |
|---|---|
| `ha-voice/` | HA intents, scripts, dashboard, Assist, alarms |
| `deploy/` | K3s chart for GigaAM, Whisper, Piper, voice-proxy |
| `observability/` | dashboards; Prometheus/Loki/Alloy values live in `projects/home/kubernetes/observability/` |
| `tts/puriso/` | Piper Puriso voice model and install |
| `tools/tts-lab/` | TTS evaluation and installer |
| `e2e/` | opt-in live E2E (HA, the assistant through HA, scheduler voice, Wyoming, K3s runtime) |
| `scripts/` | `verify.sh`, `test-e2e.sh` |
| `configs/` | PVE Wi-Fi driver and network examples from the old nettop |

## Current loop

- HAOS `192.0.2.28:8123` with the MA and Matter add-ons (versions in
  `docs/STATE.md`).
- K3s: GigaAM `10305`, Whisper `10300`, Piper `10200`, voice proxy `8643`.
- Voice pipeline «Рикардо» (the wake word name): GigaAM, local intents,
  `conversation.assistant` (voice-proxy to agent-host), Puriso.
- Station: Pulsar (version in `docs/STATE.md`), ESPHome `6053`,
  Sendspin `8928`.

More: [`docs/STATE.md`](../../docs/STATE.md),
[`docs/OPERATIONS.md`](../../docs/OPERATIONS.md),
[`docs/KUBERNETES-OPERATIONS.md`](../../docs/KUBERNETES-OPERATIONS.md),
[`docs/REBUILD.md`](../../docs/REBUILD.md),
[`ha-voice/README.md`](ha-voice/README.md),
[`agent-host deployment`](../home/kubernetes/agent-host/README.md),
[`tts/puriso/README.md`](tts/puriso/README.md),
[`TROUBLESHOOTING.md`](TROUBLESHOOTING.md).

## Boundaries

- HA does not own the Pulsar firmware or the BLE gateway.
- The assistant does not own alarm or timer state; local intents must work
  without an LLM.
- MA/Spotify is a separate live source; one account is one stream slot.
- Secrets and real addresses live only in `secrets/`.
