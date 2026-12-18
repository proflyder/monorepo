# Персонализация wake word по приватным записям

Offline pipeline: разметка, обучение с нуля, сбор станционных wake-событий,
сравнение, калибровка и model-only deploy. Станцию меняет только явный
`deploy.py`; остальное не трогает Pulsar, HA и текущую модель. Личные WAV,
разметка, метрики и веса остаются в `local-data/wakeword/` (точка входа —
`local-data/wakeword/README.md`) и в приватном run-каталоге WSL; в Git не
коммитятся. Модель, рецепт v28, данные и результаты —
[`docs/WAKE-WORD.md`](../../../../docs/WAKE-WORD.md).

## Входные данные и разделение

- WAV + JSON из `voice-recorder` (PCM16 mono 16 kHz, блок, train/test,
  исключение, прерывание, SHA256). Изменённый после записи файл отклоняется.
- Длинная положительная дорожка — не один позитив: `align.py` выделяет
  кандидаты по энергии и распознаёт фрагменты ASR на GPU. ASR — помощник:
  `prepare.py` кладёт неподтверждённые интервалы в `review_regions`, они не
  становятся позитивами автоматически. Отрицательная метка требует
  подтверждённого содержимого, не одного ASR-текста и не предсказания самого
  детектора.
- Test-записи не участвуют в обучении и выборе checkpoint. В train-дорожке
  начало — train, конец — val, между ними временной guard
  (`validation_boundary`/`validation_guard`). Фон делится целыми дублями.
  Аугментация — только после разделения; validation использует исходный PCM.
- Однажды просмотренный test становится регрессионным набором, а не слепым
  тестом. `mined_events` (ложные срабатывания для адресного hard-negative
  mining) берутся только с обучающей отрицательной дорожки.

## Окружение

- `transcribe.py`/`align.py` — отдельный GPU ASR venv (`faster-whisper`,
  NumPy, SciPy, CUDA/cuDNN); скачивается публичная ASR-модель, записи в
  облако не уходят. `prepare.py` — стандартный Python.
- `finetune.py`/`evaluate.py` — существующее окружение microwakeword-trainer
  с checkpoint, `mww_features` и локальными патчами mmap/GPU/export; версии —
  `artifacts/wakeword/ricardo-v1/requirements.lock.txt` и `provenance.txt`.
  GPU обязателен, fallback на CPU запрещён.
- На WSL копировать весь каталог инструментов (рядом с `finetune.py` нужен
  `registry.py`). При tar-передаче с macOS отключать AppleDouble/xattrs.
- `PRIVATE_RUN`, `TRAINER` — приватные пути; в `PRIVATE_RUN/recordings/`
  заранее копируются WAV и JSON. Run-каталог после обучения не
  переиспользуется; новое обучение — новый run и новая registry version.
  Обучение — под отдельным lock/tmux, без второго процесса.

## Разметка и оценка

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

Replay моделирует порог 0.9, окно 10, warm-up 100 кадров и сброс после
срабатывания с шагом 10 мс. На станции звук идёт чанками VQE, а
HA-controller арбитрирует wake, поэтому raw detector events не равны числу
запусков ассистента. `compare.py` сопоставляет один hit одному
подтверждённому target с заданным допуском и суммирует дубли одной манеры.
`evaluate.py --cutoff/--window` исследует порог offline, не меняя живой
детектор. Сложные негативы не смешиваются с бытовым FP/ч.

## Wake-события со станции

Формат событий и кнопки HA — `docs/WAKE-WORD.md`, «Wake-события и FP/ч».
Это единственный источник настоящих бытовых false positives.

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

- `collect` тянет каталог одним `ssh host tar -cf - .` (busybox, без rsync) в
  неизменяемый снимок по UTC с `SHA256SUMS`; уже полученные `id`+SHA256
  пропускаются, неизвестная схема sidecar отклоняется, sidecar без аудио не
  принимается. `--prune-labeled` — единственное удаление на устройстве и
  только для локально проверенных файлов с явной или финальной меткой.
- Метка по умолчанию: новый `hit` приходит с `label=true`,
  `label_source=default`. Она становится финальной через `--grace-hours`
  (24 по умолчанию) от `labeled_utc`; до этого событие считается
  неразмеченным. `label` пишет локальный `labels.json` и перекрывает метку
  станции в обе стороны (`--label false` и обратно `--label true`);
  `review` печатает подозрительные `hit` (`empty_stt`/`cancelled`) без
  явной метки.
- `report` считает часы прослушивания (дельты `stats.json`), подтверждённые
  FP/ч, подозрительные/ч, near-miss/ч и dry-run FP/ч отдельно по `model_sha256`,
  а также реальные позитивы: явные `true`, финальные default и ещё не
  финальные (`real_positives`).
- `to-manifest`: `label=false` hits и `near` → hard negatives (весь клип);
  near за ≤15 с до hit или «не услышала» без метки не берётся
  (`--no-near-negatives` убирает все near); неразмеченные
  `empty_stt`/`cancelled` берёт только `--include-suspected` (риск настоящих
  обращений); `hit` с явной или финальной `true` → позитив с целью
  `pre_ms − 0.18 с` (окно признаков кончается на моменте срабатывания),
  `station_positive=true`; default в grace window пропускается;
  `missed` → только `review_regions`. Дни UTC делятся
  хешем на train/val/test 70/15/15; нужны и train-, и val-дни, иначе
  `finetune.py` остановится.

## Обучение

Только с нуля (`--from-scratch`, решение 56 в `docs/DECISIONS.md`):
дообучение от весов ухудшало распознавание. `--from-scratch` запрещает
`--base-weights`; BatchNorm обучается, каждая эпоха сохраняется.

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

- `--config` — абсолютный путь (скрипт меняет рабочий каталог).
  `--pointwise-filters 128,128,128,128` и `--first-conv-filters 64` меняют
  ширину; число ширин должно совпадать с `repeat_in_block`. Потоковый
  контракт не меняется: экспорт обязан дать `int8[1,3,40]` → `uint8[1,1]`,
  иначе отклоняется. Параметры и форма экспорта —
  `training-provenance.json`.
- `--extra-features` — `positive/negative_{train,val}.npy` дополнительного
  синтетического голоса; его негативы обязательны, чтобы тембр не стал
  признаком wake word.
- `--extra-manifest` объединяет станционные события с manifest по
  уникальному `id`; ложные идут отдельным bucket, позитивы — в общий
  `real/train_pos`. Доли батча — `mixture_buckets` в `finetune.py`.
- `--no-synthetic-positives` убирает исходные синтетические позитивы Piper
  из батча, validation и калибровки; их доля уходит реальным позитивам
  (личные треки и станционные `hit`). Для полного отказа от синтетики не
  передавать и `--extra-features`. Сколько реальных позитивов накоплено —
  `station_events.py report`.
- `--feature-mode continuous` извлекает признаки из полной дорожки, затем
  режет окна; `reset` — только для сравнения со старым режимом.
- Выбор по `val_loss` предварительный: после экспорта все эпохи прогоняются
  непрерывной validation против активной модели, test — один раз после выбора.
- `--synthetic-features DIR` заменяет исходный `mww_features` (собирает
  `synthetic_features.py`). `--quiet-far-share`, `--far-rir-dir`,
  `--background-dir`, `--quiet-gain-db` делают долю аугментированных
  вариантов личных позитивов тихими и дальними (RIR, ослабление, фон);
  при `0` поведение прежнее.
- `--qwen-features DIR --qwen-share F` отдают долю `F` всех позитивных
  слотов батча признакам `DIR/positive_train.npy` (Qwen3-TTS), забирая их
  у синтетических позитивов; округление до целого слота. `--seed` задаёт
  seed TensorFlow и выборки батчей (по умолчанию 42).
- Разброс между seed одного рецепта больше эффекта большинства изменений
  данных (v32: 1+3 … 11+5 FP на validation). Кандидата сравнивать минимум
  на двух seed; для установки обучать несколько seed и брать лучший по
  validation.
- `--neighbor-features DIR --neighbor-share F` — то же для негативов:
  `DIR/negative_train.npy` слов-соседей занимает долю `F` всех негативных
  слотов, забирая их у синтетических негативов.

## Пересборка синтетических позитивов

Инструменты v30; результаты и выводы — `docs/WAKE-WORD.md`, «Обучение v30».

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

- `asr_screen.py` — GigaAM v3 CTC int8 на CPU с предобработкой сервера
  (resample soxr, int16, по 1 с тишины по краям). Wake word — токен
  «рикардо» или «рекардо» после ё→е. JSONL дописывается, готовые файлы
  пропускаются.
- `stress_check.py` — MMS_FA alignment `rikardo`; вердикт `a`, `i`/`o` (при
  перевесе над «а» не меньше `--margin`) или `uncertain`. Фильтровать только
  `i`/`o`. Нужен torchaudio с CUDA.
- `qwen_positives.py` — Qwen3-TTS VoiceDesign и клоны (`x_vector_only_mode`).
  `--spelling plain` по умолчанию: акут ухудшает распознавание.
  `--max-new-tokens` обязателен для пакетной генерации, без него бывают
  бесконечные генерации. Сплит — sha256 от id или от имени референса.
- `synthetic_features.py` режет окна как `train_mww.py` (шаг 17 кадров,
  среднее ≥ 0.5 плюс центральное окно), val — только центральное окно.
  Негативы — symlink на исходные.
- `manifest_audit.py` исключает станционные записи (тишина, обрезка,
  длинные нули, клиппинг > 5%, GigaAM слышит wake word, дубли SHA256,
  перекрытие), добавляет станционные позитивы
  (`--station-positive-variants`, по умолчанию 8) и `exclude_intervals`
  для фона с wake word. Пишет `audit-report.json`.
- GPU-задачи (Qwen, MMS_FA, обучение) запускать строго по одной: при
  параллельной нагрузке WSL-хост уходил в BSOD 0xD1.

## Негативы-соседи и ансамбль

Инструменты v32; результаты — `docs/WAKE-WORD.md`, «Эксперимент v32».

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

- `tts_neighbors.py` — Piper (пакет `piper-tts`, CPU). Русские голоса
  читают слова-соседи текстом, остальные — фонемами в `[[ ]]` (слова,
  которые ложно будили модель на hard-negative дорожке, плюс похожие имена).
  `--kind positive` — «Рикардо» фонемами для не-русских голосов, конечный
  гласный в основном [ə]/[ɐ], как у владельца. Многодикторная модель даёт
  `--max-speakers` дикторов по `--per-speaker` клипов, однодикторная — в 25
  раз больше клипов на голос. `clips.json` хранит текст, диктора и просодию.
- `asr_screen.py` перед признаками отсеивает негативы, в которых GigaAM
  слышит wake word.
- `synthetic_features.py --negatives-only` пишет только `negative_train.npy`
  (окна как у позитивов), без val и symlink.
- `finetune.py --neighbor-share` забирает долю всех негативных слотов батча
  у исходных синтетических негативов (как `--qwen-share` у позитивов).
- `ensemble_export.py` строит из весов членов стриминговые модели, усредняет
  их выход в одной Keras-модели и квантует как `train_mww.py` (int8 вход,
  uint8 выход, первые 500 позитивов — representative set). Результат —
  обычный tflite с сигнатурой станции: Pulsar и `evaluate.py` работают с ним
  как с одной моделью. Члены должны совпадать по stride и длине
  спектрограммы. Ветки выполняются последовательно, цена вызова растёт
  пропорционально числу членов. Порог и окно ансамбля подбираются заново
  (`calibrate.py`) и записываются в его `<stem>.json`.

## Дистилляция и полное расписание

Инструменты одиночной модели после v32; результаты — `docs/WAKE-WORD.md`,
«Одна модель вместо ансамбля».

```sh
python finetune.py ... --from-scratch --steps 12000 --learning-rate 0.001 --no-early-stopping \
  --pointwise-filters 192,192,192,192 \
  --teacher REGISTRY/TEACHER_A/config.json:REGISTRY/TEACHER_A/weights/epochs/epoch-NNN.weights.h5 \
  --teacher REGISTRY/TEACHER_B/config.json:REGISTRY/TEACHER_B/weights/epochs/epoch-NNN.weights.h5 \
  --distill-alpha 0.7 --distill-keep-hard
```

- `--no-early-stopping` проходит всё косинусное расписание. С остановкой по
  `val_loss` (patience 8) прогоны v29 обрывались на 13–44 эпохе из 150, при
  learning rate около 90% от начального, и итог зависел от seed. Берётся
  последняя эпоха, порог и окно калибруются отдельно.
- `--teacher CONFIG:WEIGHTS` (повторяемый) — учитель-ансамбль. В tf.data
  после SpecAugment учителя размечают тот же аугментированный батч, цель
  студента `(1 - alpha) * y + alpha * p_teacher`, где `p_teacher` —
  среднее вероятностей учителей. Учителя могут быть другой ширины, каждый
  строится по своему `config.json`. Validation остаётся с жёсткими метками.
- `--distill-keep-hard` оставляет метку 0 на реальных hard-негативах и
  ложных событиях станции (`hard_train_neg`, `station_train_neg`); учитель
  смягчает остальное. В батче такие примеры помечены смещением метки на
  `KEPT_HARD_OFFSET`, `teacher_targets` снимает его перед смешиванием.
- `--focal-gamma` — бинарная focal loss; вероятности ниже, рабочий порог
  около 0.75–0.80. `--ema` — веса с экспоненциальным средним, сохраняются
  и валидируются EMA-веса. `--init-weights` — рецепт `--from-scratch`, но
  с готовых весов вместо случайной инициализации.

## Калибровка

```sh
python calibrate.py --model PRIVATE_MODEL_DIR/ru_ricardo_mww.tflite \
  --positives PRIVATE_RUN/recordings --events local-data/datasets/station-events \
  --output PRIVATE_RUN/calibration.json --manifest PRIVATE_MODEL_DIR/ru_ricardo_mww.json
```

Таблица `(cutoff, window)`: recall на позитивах и FP/ч на подтверждённых
станционных false hits. Брать наименьший FP/ч при recall не ниже текущей
0.9/10. `--manifest` меняет только `micro.probability_cutoff` и
`micro.sliding_window_size`.

## Реестр версий

Реестр — `local-data/model-registry/ricardo/` (Mac) и
`TRAINER/training/model-registry/ricardo/` (WSL, по умолчанию для
`finetune.py`; `--registry`/`--version` переопределяют). `index.json` —
список версий, `VERSION.json` — происхождение и инвентарь, `SHA256SUMS` —
проверки. Версия неизменяема; синхронизация Mac↔WSL ручная и не заменяет
бэкап.

```sh
python registry.py --registry PRIVATE_REGISTRY --version VERSION --verify
python registry.py --registry PRIVATE_REGISTRY --version NEW_VERSION \
  --from-dir PRIVATE_EXPORT_DIRECTORY --metadata PRIVATE_METADATA_JSON
```

## Model-only deploy и откат

Профили — `projects/station/configs/wakeword-*.json` (SHA256 и путь в
private registry; порядок отката — `docs/WAKE-WORD.md`).

```sh
mise run secrets:exec -- -P station exec -- python3 \
  projects/station/tools/wakeword-personalize/deploy.py --ha-url http://192.0.2.28:8123
mise run secrets:exec -- -P station exec -- python3 \
  projects/station/tools/wakeword-personalize/deploy.py --ha-url http://192.0.2.28:8123 \
  --profile projects/station/configs/wakeword-v27.json
```

HA token — профиль fnox `station` (`HA_TOKEN_FILE`), доступ к станции —
`local-data/voice-recorder/connection.json`. Deploy отказывается при активном
будильнике или голосовом pipeline. Он сохраняет текущую пару model/manifest
в `/data/pulsar/backups/model-*`, меняет только её, делает `ctl.sh reload`,
проверяет HA Assist, MA и хэши, при неуспехе откатывается. Перезапуск идёт
без `PULSAR_LOCAL_ENDPOINTING=1` — после deploy вернуть его:
`PULSAR_LOCAL_ENDPOINTING=1 /data/pulsar/ctl.sh reload`. При сетевом отказе
смотреть журнал в `local-data/wakeword/deployments/`, а не запускать второй
deploy. `active.json` фиксирует последний выбор; установка не заменяет живую
приёмку голосом.

## Проверки

```sh
python3 -m unittest discover -s projects/station/tools/wakeword-personalize -p 'test_*.py' -v
```

Без TensorFlow/GPU и инфраструктуры.
