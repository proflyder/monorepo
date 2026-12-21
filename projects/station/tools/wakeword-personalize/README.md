# Wake word personalization from private recordings

An offline pipeline: labelling, training from scratch, collecting on-device wake
events, comparison, calibration and a model-only deploy. Only an explicit
`deploy.py` changes the speaker; nothing else touches Pulsar, HA or the live
model. Private WAV, labels, metrics and weights stay in `local-data/wakeword/`
(entry point `local-data/wakeword/README.md`) and in a private WSL run
directory; none of it is committed. The model, the v28 recipe, data and results:
[`docs/WAKE-WORD.md`](../../../../docs/WAKE-WORD.md).

## Inputs and the split

- WAV + JSON from `voice-recorder` (PCM16 mono 16 kHz, block, train/test,
  exclusion, interruption, SHA256). A file changed after recording is rejected.
- A long positive track is not a single positive: `align.py` picks candidates by
  energy and transcribes fragments with GPU ASR. ASR is an aid: `prepare.py`
  puts unconfirmed intervals into `review_regions` and does not promote them to
  positives. A negative label needs confirmed content, not an ASR text or the
  detector's own prediction.
- Test recordings take no part in training or checkpoint selection. In a train
  track the start is train, the end is val, with a time guard between them
  (`validation_boundary`/`validation_guard`). Background is split by whole takes.
  Augmentation happens only after the split; validation uses the raw PCM.
- A test set, once viewed, becomes a regression set, not a blind test.
  `mined_events` (false triggers for targeted hard-negative mining) come only
  from the training negative track.

## Environments

- `transcribe.py`/`align.py` use a separate GPU ASR venv (`faster-whisper`,
  NumPy, SciPy, CUDA/cuDNN); a public ASR model is downloaded and recordings
  never leave for the cloud. `prepare.py` runs on standard Python.
- `finetune.py`/`evaluate.py` use the existing microwakeword-trainer
  environment with its checkpoint, `mww_features` and local mmap/GPU/export
  patches; versions in `artifacts/wakeword/ricardo-v1/requirements.lock.txt` and
  `provenance.txt`. A GPU is required; a CPU fallback is forbidden.
- On WSL copy the whole tools directory (`finetune.py` needs `registry.py`
  beside it). When tarring from macOS, strip AppleDouble/xattrs.
- `PRIVATE_RUN`, `TRAINER` are private paths; copy WAV and JSON into
  `PRIVATE_RUN/recordings/` in advance. A run directory is not reused after
  training; new training means a new run and a new registry version. Train under
  a separate lock/tmux, with no second process.

## Labelling and evaluation

```sh
python transcribe.py --run "$PRIVATE_RUN" --model small
python align.py --run "$PRIVATE_RUN" --model small
python prepare.py --recordings "$PRIVATE_RUN/recordings" \
  --alignments "$PRIVATE_RUN/segmented" --asr "$PRIVATE_RUN/asr" \
  --output "$PRIVATE_RUN/manifest.json"
python evaluate.py --model "$TRAINER/ru_ricardo_mww.tflite" \
  --recordings "$PRIVATE_RUN/recordings" --output "$PRIVATE_RUN/baseline.json"
python compare.py --manifest "$PRIVATE_RUN/manifest.json" \
  --baseline "$PRIVATE_RUN/baseline.json" --candidate "$PRIVATE_RUN/candidate.json" \
  --output "$PRIVATE_RUN/comparison.json"
```

Replay models threshold 0.9, window 10, a 100-frame warm-up and a reset after a
trigger with a 10 ms step. On the speaker audio arrives in VQE chunks and the HA
controller arbitrates wake, so raw detector events are not the number of
assistant launches. `compare.py` matches one hit to one confirmed target within
a tolerance and sums takes of the same manner. `evaluate.py --cutoff/--window`
explores the threshold offline without touching the live detector. Hard
negatives are not mixed with everyday FP/h.

## Wake events from the speaker

Event format and the HA buttons: `docs/WAKE-WORD.md`, "Wake events and FP/h".
This is the only source of real everyday false positives.

```sh
python station_events.py collect --host 192.0.2.13 --ssh-key PRIVATE_KEY \
  --dest local-data/datasets/station-events
python station_events.py review --events local-data/datasets/station-events
python station_events.py label --events local-data/datasets/station-events \
  --id EVENT_ID --label false        # false | true | missed
python station_events.py report --events local-data/datasets/station-events \
  --output PRIVATE_RUN/station-report.json
python station_events.py to-manifest --events local-data/datasets/station-events \
  --output PRIVATE_RUN/station-manifest.json
```

- `collect` pulls the directory in one `ssh host tar -cf - .` (busybox, no
  rsync) into an immutable UTC snapshot with `SHA256SUMS`; already-fetched
  `id`+SHA256 are skipped, an unknown sidecar schema is rejected, a sidecar
  without audio is not accepted. `--prune-labeled` is the only on-device
  deletion and only for locally reviewed files with an explicit or final label.
- Default label: a new `hit` arrives with `label=true`, `label_source=default`.
  It becomes final `--grace-hours` (24 by default) after `labeled_utc`; until
  then the event counts as unlabelled. `label` writes a local `labels.json` and
  overrides the station label both ways (`--label false` and back to
  `--label true`); `review` prints suspicious `hit`s (`empty_stt`/`cancelled`)
  without an explicit label.
- `report` counts listening hours (`stats.json` deltas), confirmed FP/h,
  suspected/h, near-miss/h and dry-run FP/h separately by `model_sha256`, and
  the real positives: explicit `true`, final default and not-yet-final
  (`real_positives`).
- `to-manifest`: `label=false` hits and `near` → hard negatives (the whole
  clip); a near within ≤15 s before a hit, or a "missed" without a label, is not
  taken (`--no-near-negatives` drops all near); unlabelled `empty_stt`/`cancelled`
  are taken only with `--include-suspected` (risking real requests); a `hit`
  with an explicit or final `true` → a positive targeted at `pre_ms − 0.18 s`
  (the feature window ends at the trigger), `station_positive=true`; a default in
  the grace window is skipped; `missed` → `review_regions` only. UTC days are
  hashed into train/val/test 70/15/15; both train and val days are needed or
  `finetune.py` stops.

## Training

From scratch only (`--from-scratch`, decision 56 in `docs/DECISIONS.md`):
fine-tuning from weights hurt recognition. `--from-scratch` forbids
`--base-weights`; BatchNorm trains, every epoch is saved.

```sh
python finetune.py --trainer "$TRAINER" --run "$PRIVATE_RUN" \
  --from-scratch --steps 15000 --learning-rate 0.001 \
  --config "$PRIVATE_RUN_V27/ricardo-w128.yaml" \
  --extra-features "$PRIVATE_EXTRA_FEATURES" \
  --extra-manifest "$PRIVATE_RUN/station-manifest.json" \
  --feature-mode continuous --no-freeze-batchnorm \
  --model-name NEW_MODEL --version NEW_REGISTRY_VERSION
python evaluate.py --model "$PRIVATE_RUN/NEW_MODEL_mww.tflite" \
  --recordings "$PRIVATE_RUN/recordings" --output "$PRIVATE_RUN/candidate.json"
```

- `--config` is an absolute path (the script changes the working directory).
  `--pointwise-filters 128,128,128,128` and `--first-conv-filters 64` change the
  width; the number of widths must match `repeat_in_block`. The streaming
  contract does not change: export must give `int8[1,3,40]` → `uint8[1,1]` or it
  is rejected. Parameters and export shape go in `training-provenance.json`.
- `--extra-features` is `positive/negative_{train,val}.npy` of extra synthetic
  voice; its negatives are mandatory so timbre does not become a wake-word cue.
- `--extra-manifest` merges station events into the manifest by unique `id`;
  false ones go in a separate bucket, positives into the shared
  `real/train_pos`. Batch shares are `mixture_buckets` in `finetune.py`.
- `--no-synthetic-positives` drops the original Piper synthetic positives from
  the batch, validation and calibration; their share goes to real positives
  (private tracks and station `hit`s). To drop synthetics entirely, also omit
  `--extra-features`. How many real positives are collected: `station_events.py
  report`.
- `--feature-mode continuous` extracts features from the full track, then cuts
  windows; `reset` is only for comparing with the old mode.
- Selection by `val_loss` is preliminary: after export every epoch is run
  through continuous validation against the active model, and the test set once,
  after selection.
- `--synthetic-features DIR` replaces the original `mww_features`
  (`synthetic_features.py` builds it). `--quiet-far-share`, `--far-rir-dir`,
  `--background-dir`, `--quiet-gain-db` make a share of the augmented variants of
  the private positives quiet and far (RIR, attenuation, background); at `0` the
  behaviour is unchanged.
- `--qwen-features DIR --qwen-share F` give a share `F` of all positive batch
  slots to `DIR/positive_train.npy` features (Qwen3-TTS), taken from the
  synthetic positives; rounded to a whole slot. `--seed` sets the TensorFlow and
  batch-sampling seed (42 by default).
- Spread between seeds of one recipe is larger than the effect of most data
  changes (v32: 1+3 … 11+5 FP on validation). Compare a candidate on at least
  two seeds; to install, train several seeds and take the best on validation.
- `--neighbor-features DIR --neighbor-share F` is the same for negatives:
  `DIR/negative_train.npy` of neighbour words takes a share `F` of all negative
  slots, from the synthetic negatives.

## Rebuilding the synthetic positives

v30 tools; results and conclusions in `docs/WAKE-WORD.md`, "v30 training".

```sh
python asr_screen.py PRIVATE_WAV_DIR --output PRIVATE/asr.jsonl --workers 8
python stress_check.py PRIVATE/pass.json --output PRIVATE/stress.jsonl --margin 1.0
python qwen_positives.py --models PRIVATE_QWEN_MODELS --output PRIVATE/qwen \
  --design 7000 --batch 16 --clone-refs PRIVATE/clone-refs.txt --clones-per-ref 10
python far_rirs.py --output PRIVATE/far-rirs --count 300
python synthetic_features.py --trainer "$TRAINER" --config ABS/ricardo-w128.yaml \
  --output PRIVATE/synthetic-features --train PIPER.txt:2 QWEN.txt:4 \
  --val PIPER_VAL.txt QWEN_VAL.txt --negatives-from "$TRAINER/training/output/ru_ricardo/mww_features" \
  --far-rir-dir PRIVATE/far-rirs --background-dir "$TRAINER/training/augmentation/background"
python manifest_audit.py --personal-manifest RUN/manifest.json \
  --station-manifest RUN/station-manifest.json --recordings RUN/recordings \
  --station-asr PRIVATE/station-asr.jsonl --station-positives PRIVATE/station-positives.json \
  --positive-recordings RUN/recordings --output NEW_RUN
```

- `asr_screen.py` runs GigaAM v3 CTC int8 on CPU with the server's
  preprocessing (soxr resample, int16, 1 s of silence on each edge). The wake
  word is the token "рикардо" or "рекардо" after ё→е (the Russian wake name as
  the ASR hears it). JSONL is appended; finished files are skipped.
- `stress_check.py` runs MMS_FA alignment of `rikardo`; verdict `a`, `i`/`o`
  (when it outweighs "а" by at least `--margin`) or `uncertain`. Filter only
  `i`/`o`. Needs torchaudio with CUDA.
- `qwen_positives.py` runs Qwen3-TTS VoiceDesign and clones
  (`x_vector_only_mode`). `--spelling plain` by default: an acute accent hurts
  recognition. `--max-new-tokens` is required for batch generation; without it
  generation can run away. The split is sha256 of the id or reference name.
- `synthetic_features.py` cuts windows like `train_mww.py` (17-frame step,
  mean ≥ 0.5 plus the central window), val is the central window only. Negatives
  are symlinks to the originals.
- `manifest_audit.py` excludes station recordings (silence, clipping edges, long
  zeros, clipping > 5%, GigaAM hearing the wake word, SHA256 duplicates,
  overlap), adds station positives (`--station-positive-variants`, 8 by default)
  and `exclude_intervals` for background containing the wake word. Writes
  `audit-report.json`.
- Run GPU jobs (Qwen, MMS_FA, training) strictly one at a time: under parallel
  load the WSL host hit a BSOD 0xD1.

## Neighbour negatives and the ensemble

v32 tools; results in `docs/WAKE-WORD.md`, "v32 experiment".

```sh
python tts_neighbors.py --kind negative --voice PRIVATE_VOICES/en_US-libritts_r-medium.onnx \
  --voice PRIVATE_VOICES/es_ES-davefx-medium.onnx --voice "$TRAINER/training/piper_models/ru_RU-irina-medium.onnx" \
  --output PRIVATE/neighbors --per-speaker 8 --max-speakers 600 --workers 28
python asr_screen.py PRIVATE/neighbors --output PRIVATE/neighbors-asr.jsonl --workers 14
python synthetic_features.py --negatives-only --trainer "$TRAINER" --config ABS/ricardo-w128.yaml \
  --output PRIVATE/neighbor-features --train NEIGHBORS_WITHOUT_WAKE.txt:3
python finetune.py ... --neighbor-features PRIVATE/neighbor-features --neighbor-share 0.125
python ensemble_export.py --trainer "$TRAINER" \
  --member REGISTRY/v28-station-scratch-sel14-20261112/config.json:REGISTRY/v28-station-scratch-sel14-20261112/weights/epoch-014-selected.weights.h5 \
  --member REGISTRY/MEMBER/config.json:REGISTRY/MEMBER/weights/epochs/epoch-NNN.weights.h5 \
  --positives RUN/training-output/MODEL/mww_features/positive_train.npy --output PRIVATE/ensemble.tflite
```

- `tts_neighbors.py` runs Piper (`piper-tts` package, CPU). Russian voices read
  the neighbour words as text, the rest as phonemes in `[[ ]]` (words that
  falsely woke the model on the hard-negative track, plus similar names).
  `--kind positive` renders "Рикардо" (the Russian wake name) as phonemes for
  non-Russian voices, the final vowel mostly [ə]/[ɐ] as the owner says it. A
  multi-speaker model yields `--max-speakers` speakers at `--per-speaker` clips,
  a single-speaker one 25x more clips per voice. `clips.json` keeps the text,
  speaker and prosody.
- `asr_screen.py` drops, before features, the negatives in which GigaAM hears
  the wake word.
- `synthetic_features.py --negatives-only` writes only `negative_train.npy`
  (windows as for positives), no val and no symlinks.
- `finetune.py --neighbor-share` takes a share of all negative batch slots from
  the original synthetic negatives (as `--qwen-share` does for positives).
- `ensemble_export.py` builds streaming models from member weights, averages
  their output in one Keras model and quantizes it like `train_mww.py` (int8 in,
  uint8 out, the first 500 positives as the representative set). The result is a
  plain tflite with the station signature: Pulsar and `evaluate.py` treat it as
  one model. Members must match in stride and spectrogram length. Branches run
  sequentially, so the call cost grows with the member count. The ensemble's
  threshold and window are recalibrated (`calibrate.py`) and written to its
  `<stem>.json`.

## Distillation and the full schedule

Single-model tools after v32; results in `docs/WAKE-WORD.md`, "One model instead
of the ensemble".

```sh
python finetune.py ... --from-scratch --steps 12000 --learning-rate 0.001 --no-early-stopping \
  --pointwise-filters 192,192,192,192 \
  --teacher REGISTRY/TEACHER_A/config.json:REGISTRY/TEACHER_A/weights/epochs/epoch-NNN.weights.h5 \
  --teacher REGISTRY/TEACHER_B/config.json:REGISTRY/TEACHER_B/weights/epochs/epoch-NNN.weights.h5 \
  --distill-alpha 0.7 --distill-keep-hard
```

- `--no-early-stopping` runs the whole cosine schedule. With a `val_loss` stop
  (patience 8) v29 runs cut off at epoch 13-44 of 150, at a learning rate around
  90% of the start, and the result depended on the seed. The last epoch is
  taken; the threshold and window are calibrated separately.
- `--teacher CONFIG:WEIGHTS` (repeatable) is a teacher ensemble. In tf.data,
  after SpecAugment, the teachers label the same augmented batch; the student
  target is `(1 - alpha) * y + alpha * p_teacher`, where `p_teacher` is the mean
  teacher probability. Teachers may be of a different width, each built from its
  own `config.json`. Validation stays on hard labels.
- `--distill-keep-hard` keeps label 0 on real hard negatives and station false
  events (`hard_train_neg`, `station_train_neg`); the teacher softens the rest.
  Such examples carry a label offset of `KEPT_HARD_OFFSET` in the batch;
  `teacher_targets` removes it before mixing.
- `--focal-gamma` is binary focal loss; probabilities are lower, the working
  threshold around 0.75-0.80. `--ema` keeps exponential-moving-average weights,
  saved and validated. `--init-weights` is the `--from-scratch` recipe but from
  given weights instead of random init.

## Calibration

```sh
python calibrate.py --model PRIVATE_MODEL_DIR/ru_ricardo_mww.tflite \
  --positives PRIVATE_RUN/recordings --events local-data/datasets/station-events \
  --output PRIVATE_RUN/calibration.json --manifest PRIVATE_MODEL_DIR/ru_ricardo_mww.json
```

A `(cutoff, window)` table: recall on positives and FP/h on confirmed station
false hits. Take the lowest FP/h with recall no worse than the current 0.9/10.
`--manifest` changes only `micro.probability_cutoff` and
`micro.sliding_window_size`.

## Version registry

The registry is `local-data/model-registry/ricardo/` (Mac) and
`TRAINER/training/model-registry/ricardo/` (WSL, the `finetune.py` default;
`--registry`/`--version` override). `index.json` lists versions, `VERSION.json`
holds provenance and inventory, `SHA256SUMS` the checks. A version is immutable;
Mac↔WSL sync is manual and does not replace a backup.

```sh
python registry.py --registry PRIVATE_REGISTRY --version VERSION --verify
python registry.py --registry PRIVATE_REGISTRY --version NEW_VERSION \
  --from-dir PRIVATE_EXPORT_DIRECTORY --metadata PRIVATE_METADATA_JSON
```

## Model-only deploy and rollback

Profiles are `projects/station/configs/wakeword-*.json` (SHA256 and the path in
the private registry; rollback order in `docs/WAKE-WORD.md`).

```sh
mise run secrets:exec -- -P station exec -- python3 \
  projects/station/tools/wakeword-personalize/deploy.py --ha-url http://192.0.2.28:8123
mise run secrets:exec -- -P station exec -- python3 \
  projects/station/tools/wakeword-personalize/deploy.py --ha-url http://192.0.2.28:8123 \
  --profile projects/station/configs/wakeword-v27.json
```

The HA token is in the fnox `station` profile (`HA_TOKEN_FILE`); station access
is `local-data/voice-recorder/connection.json`. Deploy refuses while an alarm or
voice pipeline is active. It saves the current model/manifest pair in
`/data/pulsar/backups/model-*`, changes only it, runs `ctl.sh reload`, checks HA
Assist, MA and the hashes, and rolls back on failure. The restart runs without
`PULSAR_LOCAL_ENDPOINTING=1`; restore it after deploy:
`PULSAR_LOCAL_ENDPOINTING=1 /data/pulsar/ctl.sh reload`. On a network failure,
read the log in `local-data/wakeword/deployments/` rather than starting a second
deploy. `active.json` records the last choice; installing does not replace live
acceptance by voice.

## Checks

```sh
python3 -m unittest discover -s projects/station/tools/wakeword-personalize -p 'test_*.py' -v
```

No TensorFlow/GPU or infrastructure.
