# tts-lab: voice listening tests

A lab tool for comparing TTS voices before replacing Piper in the live loop. It
installs nothing on the station and does not change HA.

## Samples

Samples live in `artifacts/tts-samples/` (a local private directory at the
repository root):

- `index.html`: the player, open it in a browser;
- `piper/`: the old `ru_RU-irina-medium` and the male Denis/Dmitri/Ruslan;
- `silero-v5-cis/`: 10 male Silero v5 CIS base voices, a short and a long
  text, plus stress variants of «Рикардо» (the wake word name).

Listen on the speaker itself through HA `tts.speak` and on headphones.

## Generating

```bash
cd projects/home-assistant/tools/tts-lab
python3 -m venv .venv
. .venv/bin/activate
pip install torch silero soundfile
python generate_samples.py
```

The model `v5_cis_base_nostress.pt` (87 MB, MIT) downloads to
`~/.cache/tts-lab/`; override with `--model` or `TTS_LAB_CACHE`.

## License

`v5_cis_base_nostress` is MIT (`LICENSE_CIS` in the Silero repository).
`v5_5_ru`/`v5_6_ru` are CC BY-NC: fine for home use, not for commercial use.

## Tried and rejected

Candidates for replacing Piper Puriso; their samples and scripts are not kept.
Requirements: Russian, CPU only (VM with 8 vCPU), local, Wyoming/HA.

| Candidate | Result |
|---|---|
| NVIDIA Nemotron Speech / Magpie TTS | No Russian (12 languages: ar, de, en, es, fr, hi, it, ja, ko, pt, vi, zh); needs a GPU. Nemotron/Parakeet ASR know Russian, but that is STT. |
| Chatterbox (NIM) | Russian exists but is weak; third-party model, 44 GiB VRAM in NIM. |
| ESpeech TTS-1 RL-V2 (Apache-2.0) | Voice cloning; RTF 1.4 to 2.1 on CPU, slower than real time. |
| XTTS v2 (CPML, non-commercial) | Russian, RTF about 0.8 to 0.9 on M3 Pro, no stress control; the owner rejected it. |
| Pocket-TTS (Kyutai) | No Russian; gated weights. |
| xVASynth | Windows only; Russian voices are community-made and weak. |
| Qwen3-TTS (Apache-2.0) | Russian, but 1.7B on CPU takes about 40 s per phrase; not run. |
| Supertonic 3 (OpenRAIL-M) | Russian, 99M, ONNX, RTF 0.18 to 0.29 on 4 threads (M3 Pro). Voices M1-M5/F1-F5; the owner liked M3. No Wyoming wrapper; not adopted. |

The owner found all samples unsatisfactory (Supertonic M3 was "not bad").
Puriso is Piper Ruslan distilled from Supertonic M1; Piper can be fine-tuned
on another teacher voice the same way (the result stays non-commercial,
CC BY-NC-SA).

## Puriso

Status: `docs/STATE.md`. Install and rollback:
`projects/home-assistant/tts/puriso/README.md`. `install_puriso.py` downloads
the pinned weights and config and checks SHA256; it does not touch HA.
