# Ricardo wake word: first trained model (baseline v1)

This is the historical baseline and the fallback profile
(`projects/station/configs/wakeword-baseline.json`). The installed model is
v28; its weights and provenance are private, and its facts, data and recipe are
in `docs/WAKE-WORD.md`. The v1 threshold and window match the current ones
(0.9/10). v1 never had a live acceptance test; the personal versions are
trained on the owner's recordings.

Trained on 26–27 October 2026 (about 2 h 17 min on WSL).

## Result

- ru_ricardo_mww.tflite: 86,240 bytes (84.2 KiB), streaming INT8.
- Input [1, 3, 40], int8; output [1, 1], uint8.
- ru_ricardo_mww.json: threshold 0.9, sliding window 10.
- `tensor_arena_size=20000` in the manifest comes from the exporter and was not
  measured for TFLite Micro; check it before installing on a microcontroller.

## Data and training

About 90 thousand clips were synthesized with four Piper RU voices.
After augmentation: 450,000 positive train windows, 30,000 val;
87,487 negative train, 9,721 val, including 22,208 HF background windows before the split.
Training: batch 128, 2 epochs of 4,199 steps (8,398 steps in total; the
trainer rounds the requested 10,000 down to whole epochs).
The best weights of the second epoch were kept.

## Metrics: synthetic Keras validation only

- Accuracy: 99.15%.
- Precision: 98.95%.
- Recall: 99.94%.
- Loss: 0.0342.

These are not measurements of the finished streaming detector on a real voice,
and not a false wakes per hour figure. The Keras classification threshold
differs from the final threshold 0.9 with smoothing. Quality has to be checked
on independent real WAVs, then on the Station Midi microphones with VQE.

## Files and reproducibility

This directory keeps the model, manifest, checksums, config,
training-metrics.csv, requirements.lock.txt, provenance.txt and trainer-local.patch.
The full data, the Keras model and the weights stay in the private WSL training
directory (`training/output/ru_ricardo/`); its current path, access and runs
are in `local-data/wakeword/HANDOFF.md`.

Publishing the model needs a separate licence check of the voices and data.
