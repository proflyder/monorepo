# Puriso on the existing Piper

Status: `docs/STATE.md`; commands: `docs/OPERATIONS.md`.

Source: https://huggingface.co/dhammagift/piper-ru-puriso, checkpoint revision
`4f826cf39157118a2854f0b825917c1f83a342e7`. The ONNX and ONNX JSON files are
unchanged from that revision. Wyoming voice ID **`ru_puriso2-medium`**,
language **`ru`**, 22050 Hz mono. It uses the stock Piper phonemizer; RUAccent
is not needed to reproduce the sample the owner accepted.

Checkpoint licenses per the author: CC BY-NC-SA 4.0 and OpenRAIL-M.
Attribution: Puriso voice by Dhamma.Gift, based on Piper ruslan and
Supertonic M1. Model card: [MODEL_CARD.md](MODEL_CARD.md).

## Installing the weights

On the node that holds the Piper data dir:

```bash
python3 projects/home-assistant/tools/tts-lab/install_puriso.py --data-dir /srv/k3s/volumes/piper
python3 projects/home-assistant/tools/tts-lab/install_puriso.py --data-dir /srv/k3s/volumes/piper --verify-only
```

The script downloads only the two files of the pinned revision, checks SHA256
and restarts nothing; `--verify-only` checks downloaded files offline. In the
Piper private values (K3s runtime) set `PIPER_VOICE=ru_puriso2-medium`, then
after the files and a backup are in place restart only the Deployment:

```bash
mise run kubectl -- -n home-assistant rollout restart deploy/piper
```

In the HA pipeline «Рикардо»: engine `tts.piper`, language `ru`, voice
`ru_puriso2-medium`. Apply through the UI or WebSocket API; never edit a live
`.storage` by hand.

For an explicit `tts.speak`: `language: ru`, `options: {voice:
ru_puriso2-medium}`. The alarm keeps the ESPHome endpoint
`media_player.iandeks_stantsiia_midi_media_player`.

## Rollback to Irina

Set the pipeline back to `tts_language: ru_RU`, `tts_voice:
ru_RU-irina-medium`, set `PIPER_VOICE=ru_RU-irina-medium` in the private values
and restart Piper. In `schedule_announce` remove the new `language/options` or set
Irina with `ru_RU` explicitly, then reload scripts. Keep the Irina weights.
Check a local intent through TTS and the satellite's final state.

Rollback needs no HA, station or STT restart. Do not restore an old
`.env`/`scripts.yaml` wholesale from a backup over later changes: apply the
specific edits or diff first.
