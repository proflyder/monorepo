# Wake word «Рикардо»

Model, data, training and install. Status: `STATE.md`; tool commands:
`projects/station/tools/wakeword-personalize/README.md`; the event recording
contract: `projects/station/pulsar/RICARDO.md`.

## Model

- On-device microWakeWord. Since 2026-12-18 the active model is the v32
  ensemble (`v32-ens-v28-s1-20261218`, SHA256 `5a229186…3f376626c3`), threshold
  `0.88`, window `8`, installed as a stopgap. Before it: v28
  (`v28-station-scratch-sel14-20261112`, SHA256 `a039ed2d…e05efb6e`), `0.9`/`10`.
  Pulsar pre-roll is `PrerollRule::Fixed(8)`.
- Next candidate: v33 (`v33-w192-kd-s7-20261218`, SHA256 `d7161445…e2d481c65`,
  profile `wakeword-v33.json`), one w192 network distilled from v32, `0.90`/`8`.
  Not installed; see "One model instead of the ensemble" and `PENDING.md`.
- The active profile is `projects/station/configs/wakeword-personal.json`
  (SHA256 and the model path in the private registry). Weights and provenance
  live in `local-data/wakeword/model-registry/ricardo/` (link
  `local-data/model-registry/ricardo/`), outside Git; `active.json` is the last
  install, `index.json` the version list.
- Rollback chain: `wakeword-v28.json`, `wakeword-v27.json`, `wakeword-v24.json`
  (best known reference), `wakeword-v22.json`, `wakeword-baseline.json` (the
  original v1; the model itself is in `artifacts/wakeword/ricardo-v1/`).
- A model-only install is not acceptance: `active.json` keeps
  `live_voice_acceptance=pending` until a live voice check.

## Where the data lives

Everything private is in `local-data/wakeword/`, outside Git. Entry point:
`local-data/wakeword/README.md`; paths and recipe: `HANDOFF.md` next to it.

| What | Where |
|---|---|
| recorder clips and sidecars | `local-data/wakeword/recorder/` |
| datasets, contexts, labels | `local-data/wakeword/datasets/` |
| station wake event snapshots | `local-data/datasets/station-events/` |
| candidates, epoch weights, provenance | `local-data/wakeword/model-registry/ricardo/` |
| manifest staging, features, experiment reports (v30 to v33) | `local-data/wakeword/experiments/` |
| install and rollback logs | `local-data/wakeword/deployments/` |
| training (GPU) | private WSL directory; path in `HANDOFF.md` |

Augmentations are stored as features and are reproducible from recipes and
seeds; the synthetic features of the original model and the extra voice exist
only on WSL.

## Evaluation sets

- Speaking style validation: 32 blocks from personal recordings (relaxed 3,
  normal 9, whisper 8, quiet 4, commands 6, sharp 2), each style must be
  recognised at the chosen threshold/window; continuous replay of whole tracks.
- Station val/test: confirmed false `hit`s and `near` misses from
  `station-events`, split by UTC day (70/15/15). Test days never take part in
  epoch selection. Six `near` events in which GigaAM hears the wake word are
  excluded (test is 200 clips).
- Regression: 164 confirmed wake-ups from the old test set (seen many times, so
  not a blind test), 35 of them quiet.
- Hard negatives (test): a separate track of tricky words and background,
  157,184 s; never mixed into the household FP/h.

The offline evaluator reproduces the station detector exactly, including the
reset after a trigger. Offline numbers do not replace live acceptance.

## What works and why

- Train from scratch only (decision 56). Fine-tuning from existing weights
  lowered recall even with a small LR and frozen BatchNorm.
- Base recipe (v28/v29): `finetune.py --from-scratch`, config
  `ricardo-w128.yaml` (MixedNet pointwise 128x4, first conv 64, stride 3,
  context 204x40), `--extra-features` with the Puriso2 synthetic voice,
  `--extra-manifest` with station events, `--feature-mode continuous
  --no-freeze-batchnorm`. The batch mixes personal positives, original and
  Puriso synthetic positives, personal background, personal hard negatives,
  station false triggers, and original and Puriso synthetic negatives.
- Epoch selection: every style not worse than the reference, then minimum FP on
  station-val plus ambient-val, then more matches, then the earlier epoch. Test
  runs once after selection.
- The v29 recipe depends heavily on the seed: early stopping on `val_loss`
  stopped runs at epoch 13 to 44 of 150 with the LR still near 90 % of its
  start. A full cosine schedule and the last epoch remove most of that spread.
  Because of this, single runs cannot be compared; v30 and v31 were judged
  against a lucky v29 seed.
- v32 is an ensemble: one tflite with two branches (v28 and a v29-recipe model,
  `--seed 1`), output is the mean probability (`ensemble_export.py`). The
  signature is the station one (int8 [1,3,40] to uint8 [1,1]), so Pulsar treats
  it as a normal model. v28 holds regression, quiet speech and hard negatives;
  the v29 member removes station false triggers.
- v33 distils v32 into one w192 network (274k parameters, 365 KB; the owner
  approved the width because one network is cheaper than two branches).
  Teacher v28 plus the v32 member, `--distill-alpha 0.7`, `--distill-keep-hard`,
  12,000 steps without early stopping, last epoch. `--distill-keep-hard` is
  required: without it the teacher softens labels on hard negatives to about
  0.45 and the student gets more false triggers. Distilling into w128 passed
  the bar on 1 seed of 4; w192 on 3 of 4.
- Bar for a single model: station test at most 2, validation about 0 + 2,
  regression 164, quiet 35, hard negatives at most 9, on at least 3 of 4 seeds
  at one threshold/window chosen on validation.

| Offline check | v28 0.9/10 | v32 0.88/8 | v33 seed 7 0.90/8 |
|---|---|---|---|
| style validation | 32/32 | 32/32 | 32/32 |
| station-val + ambient-val | 7 + 3 | 0 + 2 | 0 + 2 |
| station test (of 200) | 14 | 0 | 0 |
| confirmed false in test (of 27) | 9 | 0 | 0 |
| station train (of 706) | 33 | 4 | 0 |
| regression 164 / quiet 35 | 164 / 35 | 164 / 35 | 164 / 35 |
| hard-negative test events | 14 | 9 | 8 |

Cost on x86, one thread: 4.2 µs per call for v28, 7.5 for v32, 5.4 for v33. On
the station v32 added about 1 % of a core to Pulsar's 38 %. Trigger latency
after the end of the word: v32 p50 110 ms, p90 170 ms (v28: 150 and 230).

## What did not work

- New synthetic positives raise station false triggers at any share (v30, v31).
  Qwen3-TTS (VoiceDesign voices and clones, filtered by GigaAM and a stress
  filter) at 5, 10 and 20 % of positive slots added FP; 20 % tripled them. The
  likely reasons: clean TTS versus the post-AEC station signal teaches "a clean
  TTS voice looks positive", and a wider positive class pulls in similar
  negatives. Seed spread (16 versus 27 FP for one recipe) is as large as the
  effect, so effects under about 10 FP are invisible in one run.
- Station positives with 32 augmented variants each crowd out personal whisper;
  8 variants is the most that keeps it.
- An acute accent in TTS text («Рика́рдо») gives the right stress but GigaAM then
  recognises only 12 % of clips (67 % without it), so stress goes into the voice
  description instead.
- English Piper `libritts_r` with phoneme input for «Рикардо»: GigaAM does not
  recognise most clips (957 empty of 2,400), and 421 close clips at 5 % of
  positives added ambient false triggers. English [ɹ], r-coloured vowels and the
  final diphthong make it a different word for the detector; Italian and
  Spanish are closer but none has the soft [rʲ].
- TTS neighbour negatives (`tts_neighbors.py`, 6,200 Piper clips over 28
  words) at 12.5 % lower hard negatives of a single model to 8 to 12 but do not
  lower station FP and cost one regression wake-up on one seed. The words that
  wake the hard-negative track: «петарда», «пикадо», «рекорды», «авокадо»;
  «пикато» on ambient-val is the only ambient FP source for every model.
- Calibrating v28 alone (window 11 to 12, threshold 0.91 to 0.93) cuts station
  test to 3 to 5 but loses one regression wake-up and one style.
- Also no gain: averaging late-epoch weights, focal loss (alone or with KD),
  EMA, SWA, positive weight 2.0, warm start from v28/v29 (the seed stops
  mattering but the start model's errors become systematic), a second
  distillation round from a student ensemble, epoch choice among the last 10.
- The owner's final vowel is a reduced «а»: MMS_FA gives «а» 78 %, «о» 13 % on
  personal recordings, 48 % and 29 % on station hits.

Not tried: a conv-attention head, a cascade verifier, station channel
simulation.

## Alternatives reviewed (2026-12)

- microWakeWord stays: no other option has a confirmed advantage for Russian on
  an armhf station. openWakeWord's ready models are CC BY-NC-SA 4.0 and its HA
  docs say it is English-only for lack of many-speaker models; Picovoice
  Porcupine closed its free tier; phoneme open-vocabulary engines are
  English-only. livekit-wakeword 2.x (Apache-2.0) wins its own English
  benchmark but its runtime on the station is unchecked; its encoder idea and a
  phoneme verifier like ZP-KWS (arXiv 2606.20106) are the candidates for a
  second cascade stage.
- TTS for voice diversity: Qwen3-TTS and VoxCPM2 (open weights, Apache-2.0,
  Russian listed) are the only useful ones. Piper `en_US-libritts_r` and Kokoro
  have many voices under permissive licences but are English-domain. F5-TTS,
  XTTS-v2 and Silero have non-commercial licences that also bind the output.
  The ElevenLabs use policy forbids training models on its output.
- Quiet and far speech come from augmentation (shoebox RIRs at 2 to 5 m, gain
  -30 to -10 dB, background -62 to -48 dBFS), not from TTS styles.
- The long-term target is training on real wake-ups only (see below).

Literature: ensemble distillation for KWS without CPU growth,
[Tucker et al., Interspeech 2016](https://www.isca-archive.org/interspeech_2016/tucker16_interspeech.html);
distillation for low-data wake words, [Ghosh et al., 2022](https://arxiv.org/pdf/2207.03331);
the patient and consistent teacher, [Beyer et al., CVPR 2022](https://arxiv.org/abs/2106.05237).

## Wake events and FP/h

With `wake_event_recording=1` in `state.conf` Pulsar writes the same PCM the
detector hears into `/data/pulsar/wake-events/` (schema 1): `hit` is a trigger
(3 s before, 1 s after), `near` a peak below threshold, `miss` the "did not
hear" button (30 s before). `stats.json` holds listening hours, counters and
`model_sha256`; `report` groups FP/h by model.

HA entities on the speaker device: the button «Wake: ложное срабатывание»
("false trigger", `button.iandeks_stantsiia_midi_wake_lozhnoe_srabatyvanie`,
marks the last hit within 10 minutes as `false`), the button «Wake: не
услышала» ("did not hear", `button.iandeks_stantsiia_midi_wake_ne_uslyshala`),
and the switches «Wake: запись событий» (event recording) and «Wake: тестовый
режим (без ответа)» (dry run, writes `outcome=dry_run`). Press "did not hear"
within about 20 s so the attempt is still in the window.

Default labels: each new `hit` is written with `label=true`,
`label_source=default` and counts as correct until the owner presses "false"
(Home app speed dial, `script.wake_false_alarm`, the station button, 10-minute
window; later locally `station_events.py label --label false`, undo with
`--label true`). A default label becomes final after 24 h (`--grace-hours`);
until then tools treat the event as unlabelled. Events from before default
labels stay unlabelled and never become positives.

The goal is to train on real wake-ups only. `to-manifest` turns final `true`
hits into positives targeted at the trigger moment; `finetune.py
--no-synthetic-positives` (without `--extra-features`) drops synthetic data
from the batch, validation and calibration; `report` prints "Real positives
for training: N". Switch once there are enough real positives for both train
and val days.

The main metric is confirmed FP per listening hour, separate from suspected
(empty STT or cancel) and near misses. Loop: `collect`, `review`/`label`,
`report`, `to-manifest`, training, `calibrate`, `deploy.py`.

## Building Pulsar

```bash
bazel build -c opt --platforms=//platform/bazel/zig:armhf_linux \
  --define=pulsar_version="$(tr -d '[:space:]' < projects/station/pulsar/VERSION)" \
  //projects/station/pulsar/satellite:station_binary
```

Build on Linux/WSL2. Output: `bazel-bin/projects/station/pulsar/satellite/pulsar`
and `pulsar.debug`. The shared profile model goes into `satellite/wakewords/`
per its README; personal weights never go there, they ship through the
model-only deploy.

## Install and rollback

- Model: `deploy.py` (`wakeword-personalize/README.md`, model-only deploy and
  rollback); local endpointing stays on (`local_endpointing=` in `state.conf`).
- Binary: `pulsar.prev` (`OPERATIONS.md`); `ctl.sh disable` returns to `maind`,
  `enable` to Pulsar.

## Acceptance

- Wake word, then an HA answer; «Рикардо, стоп» reaches HA and does not mute
  music locally.
- Empty STT after a wake is a silent cancel; music duck/resume still works.
- Recall, FP in silence and noise, and latency are measured on the live
  microphone; synthetic data does not replace that.
