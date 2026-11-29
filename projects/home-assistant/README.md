# Home Assistant / голос / музыка

Runtime: HAOS VM `100` + K3s VM `101`.

## Где что

```text
ha-voice/      HA intents/scripts/dashboard, Assist, alarms
deploy/        K3s chart для GigaAM/Whisper/Piper/voice-proxy
observability/ dashboards, Prometheus/Loki/Alloy
tts/puriso/    Piper Puriso model/install
tools/tts-lab/ TTS evaluation/installer
e2e/           opt-in live e2e (HA, ассистент через HA, scheduler voice, Wyoming, K3s runtime)
scripts/       verify.sh, test-e2e.sh
configs/, patches/  PVE/Wi-Fi-драйвер и сетевые примеры (прежний неттоп)
```

## Текущий контур

- HAOS: `192.0.2.28:8123`; add-ons MA и Matter (версии — `docs/STATE.md`).
- K3s: GigaAM `10305`, Whisper `10300`, Piper `10200`,
  voice proxy `8643`.
- Pipeline «Рикардо»: GigaAM → local intents → `conversation.assistant` (voice-proxy → agent-host) → Puriso.
- Станция: Pulsar (версия — `docs/STATE.md`), ESPHome `6053`, Sendspin `8928`.

## Документы

- [`../../docs/STATE.md`](../../docs/STATE.md)
- [`../../docs/OPERATIONS.md`](../../docs/OPERATIONS.md)
- [`../../docs/KUBERNETES-OPERATIONS.md`](../../docs/KUBERNETES-OPERATIONS.md)
- [`../../docs/REBUILD.md`](../../docs/REBUILD.md)
- [`ha-voice/README.md`](ha-voice/README.md)
- [`../home/kubernetes/agent-host/README.md`](../home/kubernetes/agent-host/README.md)
- [`tts/puriso/README.md`](tts/puriso/README.md)
- [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md)

## Границы

- HA не владеет прошивкой Pulsar и BLE gateway.
- Ассистент не владеет alarm/timer state; локальные intents должны работать без LLM.
- MA/Spotify — отдельный live-source; один аккаунт = один stream-slot.
- Секреты и реальные адреса — только в `secrets/`.
