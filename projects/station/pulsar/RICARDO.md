# Ricardo profile of the Rust Pulsar fork

This fork is the Ricardo Rust profile of Pulsar for the Station Midi
installation. The code lives in the monorepo at `projects/station/pulsar/`; releases are
CI-computed versions `v0.6.NNN` (manual `v0.5.10NN` before) published to GHCR (see «Релизы и деплой»), and the station runs the
latest such release, the current one is recorded in the monorepo `docs/STATE.md`.

Base: `Morvex885/pulsar` `v0.9.0` (history keeps the earlier merges since `v0.5.4`).
Deliberate deviations from upstream are listed below.

## Upstream merge и Cargo.toml

Pulsar — член единого корневого Cargo workspace: у `projects/station/pulsar/satellite`
нет своего workspace `Cargo.toml`, `Cargo.lock`, `crate-universe.lock` и
`rust-toolchain.toml`. Upstream-патч (`git diff vA..vB` →
`git apply -3`) применяется как обычно, но его правки манифестов переносятся
вручную:

- версии и фичи из upstream `[workspace.dependencies]` добавляются или
  обновляются в корневом `/Cargo.toml`; манифесты крейтов остаются с
  `{ workspace = true }`;
- общий `[workspace.package]` (edition 2024, лицензия) и `[workspace.lints]`
  — тоже в корне; upstream-правки `[profile.*]` мапятся на `release`/`station`
  в корневом файле, а реальные флаги артефактов задаёт Bazel;
- после переноса — `cargo metadata` (пересобрать `/Cargo.lock`),
  `CARGO_BAZEL_REPIN=1 bazel build ...` (пересобрать `/crate-universe.lock`) и
  обычный PR.

## What this profile keeps

- ESPHome Native API satellite and Sendspin / Music Assistant endpoint.
- Spotify Connect and phone → speaker transfer through the existing HA/MA
  routing.
- Native Yandex VQE, stock command spotter (`стоп`, `громче`, `тише`,
  `пауза`, `продолжи`, `дальше`, `назад`).
- The stock «Алиса» / «Яндекс» spotters as a rollback path; the HA API still
  advertises them, but the default is `ricardo`.
- Hardware mute, action button, ring, clock, volume curve, timer/alarm
  announcements and duck/resume.
- Bluetooth speaker mode on the Midi (upstream #96, deviations below).

## What is changed for this installation

| Area | Change |
|---|---|
| Wake word | New on-device «Рикардо» detector, same microWakeWord model as the deployed fork build; `wake_word=ricardo` is the default. The station runs the private v28 (`projects/station/configs/wakeword-personal.json`, model-only); versions, data and the from-scratch recipe — [docs/WAKE-WORD.md](../../../docs/WAKE-WORD.md). |
| Pre-roll | The wake event carries 256 ms (8 chunks) of VQE-cleaned audio taken from the shared 1.024 s ring (upstream `wake_preroll` rule `Fixed(8)` for the `ricardo` id), so «Рикардо, включи свет» does not lose its first syllables. The upstream `WakePreroll` switch and `wake_preroll=` key control it. |
| Silent cancel | `stt-no-text-recognized` is treated as a cancel, not as an error ring. |
| Repeated wake | A wake word heard during LISTENING / PROCESSING ends that dialog (`voice_request_stop`) and starts a new one with the wake earcon; during SPEAKING the answer is cut and the new dialog starts. A station that loses wake arbitration does not cut its answer. Late events of a replaced started run are dropped (its RUN_END is treated as stale). |
| `стоп` | The local command spotter is off during LISTENING/PROCESSING/arbitration. «Рикардо, стоп» reaches HA, which stops the alarm and restores the music. |
| `отмена` | Recognized after the wake word as the request, it is an HA custom intent (`StationCancel`) with no speech and no side effects: no TTS answer and no fallback to the conversation agent. The stock command model has no «отмена», so a mid-call «отмена» without a repeated wake word is not detected locally. |
| Local commands | The command spotter runs only while something plays and outside a voice request, matching the deployed fork profile rather than upstream's always-on behavior. |
| Nearest station | Default `nearest_answers=false`: this installation has one station and the 250 ms arbitration window only adds latency. It can be turned back on in HA. |
| Zigbee | Runtime initialization is disabled (`FEATURES.zigbee = false` in `satellite/crates/pulsar/src/controller/wiring.rs`); the radio and the `zigbee-*.ybl` assets are left untouched. |
| Wake sound / Clock colon blink | Upstream `v0.6.2` entities «Wake sound» (`wake_sound=`) and «Clock colon blink» (`clock_colon_blink=`), both on by default. Upstream numbers them 39/40, but those keys belong to the fork's «Follow-up duration» and «Громкость объявлений» (announce volume), so here they are 42/43; HA keeps its registry by key, so the fork's existing entities do not move. |
| Wake sound (v0.7.0) | Upstream #91: the start earcon also plays on a follow-up turn and after `start_conversation`, unless an announcement or a closing earcon is still playing. The upstream «no reply» cancel earcon on `stt-no-text-recognized` / listen timeout is not taken: such a turn stays silent (see «Silent cancel»). |
| Assist slot phrase | Upstream #95: `VoiceAssistantRequest.wake_word_phrase` is the selector label of the active model (`logic::wake_word_phrase`: «Алиса», «Яндекс», «Рикардо»), the same string HA shows, so HA picks the matching Assist slot instead of the first pipeline. The fork keeps its fixed wake-word list `alisa` / `yandex` / `ricardo` with Russian labels. |
| Not taken from v0.7.0 | Activation phrases from firmware models (#69, #90 and the wake-model part of #94/#95): the fork's list is fixed and its default is the custom `ricardo` detector, which the dynamic list does not know. ESPHome deferred config replies after FIN (#94) depend on that handshake. Lite 1 (#92) and Station 2 panel indication (#86): models outside this profile. Upstream's Mini 2 Bluetooth notes and its `KEY_PLAYPAUSE` button (#96) are not taken: Midi only. |
| Bluetooth speaker mode | Upstream #96 (continuing #89), ported by hand: new crate `pulsar-bt` (incoming A2DP over stock BlueZ/BlueALSA, one phone, 2-minute pairing window, AVRCP), the upstream `supervise.sh` / `ctl.sh` ownership protocol (`pulsar-bt-managed/1`, `pulsar-bt-owner-lock/2`, snapshot `.pulsar-bt-owner.<boot_id>`, `ctl.sh rollback` / `bt-restore`) and its shell test `satellite/deploy/test-bt-ownership.sh`, unchanged. Deviations: entity keys are 44 (switch «Bluetooth speaker»), 45 (text sensor «Bluetooth»), 46 (action `bt`) because upstream's 41–43 are the fork's «Microphone gain», «Wake sound» and «Clock colon blink». The voice trigger is the HA STT text «включи / выключи блютуз» in a dialog opened by the wake word (`ricardo` by default, fixed list), handled locally and silently cancelled (`logic::stt_bluetooth`), because the fork's command spotter is off during a dialog; upstream's command-model phrase, its post-wake window and the `pulsar-bt/1` arbitration claim for stations without Assist are not taken, so the voice path needs Assist. The Sendspin hand-off keeps the fork's Sendspin: the start order is taken when the controller sees the stream start (not in the sink callback), and Bluetooth taking over releases the sink, sends Pause to the group and leaves the group if Pause is refused. The fork's `bluetooth_enabled` key is appended to `state.conf`; older binaries ignore it. Bluetooth needs the installer's new scripts; an update from HA replaces only the binary and keeps Bluetooth stock until then. Device acceptance with a phone is pending. |
| Local endpointing | `local_endpointing=` in `state.conf`, default `1`, appended after `bluetooth_enabled=`; older binaries ignore it. The process variable `PULSAR_LOCAL_ENDPOINTING` (`1`/`0`) overrides the file for one run. Before this key the setting lived only in the process environment and every update, rollback or reboot turned it off. |
| Announce volume | `announce_volume` number «Громкость объявлений» (0–100 %, step 5, default 0 %): a floor on the model curve for `assist_satellite.announce` and TTS answers only, not the timer ring, earcons or music. Speech plays at `max(curve_gain(announce), curve_gain(master))`, never above unity channel gain (`clamp_gain`), so it is never quieter than the master. On hardware-volume models (Midi) the PCM path cannot exceed the master, so speech plays at the master and the floor has no audible effect; on software-volume models it can lift speech up to full scale. While speech plays the ducked music is held at least 12 dB under it (`MAX_MUSIC_UNDER_SPEECH`; the 0.15 duck already gives 16.5 dB), using the existing ramps. No gain above unity, so no limiter. Persisted in `state.conf`; older files keep their saved value. |
| Звонок | Новый крейт `pulsar-call` (WebRTC на `str0m`) и отдельный канал вывода `Call`: звонок на колонку — интерком, станция отвечает сама. Спотеры и музыка на время звонка выключены, мут глушит только uplink, кнопка действия сбрасывает. Без провижининга (`/data/pulsar/intercom_*`) модуль выключен, поведение станции не меняется. |
| HA media state | `MediaState::Announcing` is published to Home Assistant as `PLAYING`: HA 2026.10's ESPHome media player knows only NONE/IDLE/PLAYING/PAUSED/OFF/ON and raises `KeyError: MediaPlayerState.ANNOUNCING` in its state subscription, losing the update. Pulsar's internal ANNOUNCING (ducking, announcement callbacks, `media_player` entity state) is unchanged; only the wire value differs. |
| Assist response gain (not taken) | Upstream #106 and #119 (number «Assist response gain», a dB boost for TTS answers with a look-ahead peak limiter) were ported in v0.9.0 and removed again. The fork already sets speech with «Громкость объявлений» on the volume curve, as a floor capped at unity channel gain; a second dB control multiplied on top of that duplicated the control. Key 48 stays retired and is not reused. Older `state.conf` files with `speech_gain_db=` load fine: the key is ignored and dropped on the next save; the previous binary reads a file without it as 0 dB. The announce writer is the pre-v0.9.0 one (gain ≤ 1 scaling) plus the `Ok(0)` stop when the device accepts no frames. |
| Thinking sound (v0.8.0/v0.9.0) | Upstream #108 with the louder cues of #118: select «Thinking sound» (Off, Triplet, Knock, Bamboo, Radar, Pixel, Rise; default Off), key 49 (upstream 46 is the fork's `ACTION_BT`), `thinking_sound=` appended to `state.conf`. The first cue plays 3 s after HA's `intent-start`, then every 3 s until the answer, an error, run end or the end of the dialog; it never replaces anything already queued on the announce channel (`play_idle_announce`) and the answer replaces it. Changing the selection outside a dialog plays it once as a preview with music ducked. The fork also skips the cue during a call. The six WAVs (`satellite/crates/pulsar/assets/thinking-*.wav`, synthesized upstream, no voice) are embedded in the binary and served through a `memfd`; they are the only tracked `.wav` files (`PUBLIC_MEDIA_ASSETS` in `platform/quality/audit_repository.mjs`). |
| Not taken from v0.7.1–v0.9.0 | `pulsar-meta` for firmwares without `stat` (#102, #103): the Midi has `stat`, and the fork's deploy scripts (BusyBox-safe since #474) and its Rust installer differ from upstream's Go installer and new `satellite/deploy/station/` layout. Release notes in the HA update entity and the notes/version check before install (#105, #107): notes come from GitHub Releases and `SHA256SUMS`, which the fork's GHCR OCI update source does not publish. The Home Assistant custom integration `custom_components/pulsar`, HACS add-on, `pulsar_alisa` and its music, weather, currency and skill features (#109, #114, #115, #116): a separate HA component, outside the satellite, and the music part targets upstream's Music Assistant setup. Localization of the installer, logs and probes, the language select and the English README (#111, #112, #113): a refactor across every crate the fork has split differently, and this installation is Russian only. English time parsing in `speech_numbers` (#114): the fork does not have that module. |
| Updates | `UPDATE_REPO=ghcr.io/proflyder/pulsar-firmware` (public OCI package in GHCR, published by the monorepo), `auto_update=false` by default. The upstream repository is never an update source. |
| Hardware | Midi remains the tested target. Lite 2 / Mini 2 code is still compiled by upstream but is not part of this profile's acceptance. |

### Отличие от upstream #44 (стоп-слово в тексте STT)

Upstream разбирает готовый текст STT: если в нём только стоп-слова, диалог, открытый
wake word, завершается, а музыка ставится на паузу. В форке для такого диалога
локального действия нет: «Рикардо, стоп» уходит в Home Assistant, который
останавливает будильник и возвращает музыку (см. строку «`стоп`» выше). Для диалогов,
открытых кнопкой, продолжением разговора или `start_conversation`, поведение upstream
сохранено: выключить звонок таймера, иначе отменить диалог. Решение — `logic::stt_stop_action`.

The custom detector lives in `satellite/crates/pulsar-audio/ricardo/` and is
linked through a small C ABI. It uses the firmware's `libtflite.so` and the
vendored TensorFlow Lite microfrontend; the model is not committed (see
`satellite/wakewords/README.md`).

### Отличие от upstream: звонок

В upstream звонка нет: `Phase` знает только Idle/Listening/Processing/Speaking, каналов
вывода два (Music/Announce), медиатранспорта нет. В форке добавлено:

- **`satellite/crates/pulsar-call`** — исходящий клиент сигналинга intercom (Connect JSON,
  `home-proto`), WebRTC на `str0m` (sans-IO: ICE `controlled`, DTLS-SRTP), Opus 48 кГц из
  сборки прошивки (`@opus`), джиттер-буфер 40–100 мс с PLC. Крейт не знает про HA, кольцо и
  микрофон: контроллер передаёт очищенный VQE-поток, а получает события звонка.
- **`Channel::Call`** в pulsar-playback: потоковый писатель с маленьким буфером, отдельно от
  ANNOUNCE-политики (без prime 200 мс). Music/Announce не тронуты.
- **Контроллер**: `logic::Phase::Call` и `UiState::Call`, отдельное кольцо звонка (циан,
  обегающие точки), при входящем — пауза музыки/Sendspin и выключение спотеров, при
  завершении — восстановление. Мут (`mic_muted()`) во время звонка управляет только uplink.
- **Автоответ**: входящий звонок принимается после `RING_MS` (1.2 с) сигнала, без действия
  человека. Это осознанное отличие от research-рекомендации «ответ только человеком»:
  звонок на колонку — интерком.
- **Приватность**: аудио не пишется, SDP и ICE-кандидаты не логируются; в логах только
  переходы состояний. Токен читается из файла `0600` и никуда не печатается.
- **Выключено по умолчанию**: без `/data/pulsar/intercom_url` и `intercom_token` сервис не
  создаётся, станция ведёт себя как раньше.

Документация для пользователя — `README.md`, «Звонок на колонку»; замеры — в
`docs/call-latency-probe.md`, «Результаты».

## Запись wake-событий

Детектор «Рикардо» пишет реальные срабатывания, near-miss и сообщённые промахи, чтобы считать
FP на час прослушивания и добавлять hard negatives в обучение (контракт v1, общий с
инструментами обучения).

- Каталог: `/data/pulsar/wake-events/`. Файлы `<id>.wav` (PCM16 mono 16 кГц, ровно тот
  `VQE_OMNI_WITH_GAIN`, который слышит детектор, без усиления) и `<id>.json` (сайдкар);
  `stats.json` — счётчики (переписывается не чаще раза в 60 с и при остановке демона).
  `id` = `<UTC yyyymmddTHHMMSSZ>-<kind>-<seq>`, `seq` — счётчик запуска.
- Виды: `hit` — подтверждение детектора (3 с до + 1 с после), `near` — локальный максимум
  среднего вероятности в полосе 0.5..cutoff (3 с до пика + 1 с после, не чаще раза в 3 с и не
  раньше 2 с после hit), `miss` — кнопка «Wake: не услышала» (последние 30 с кольца; кольцо 31 с, ~1 МБ).
- Сайдкар: `schema`, `id`, `kind`, `utc`, `sample_rate`, `pre_ms`, `post_ms`, `score_peak`,
  `cutoff`, `window`, `model_sha256`, `pulsar_version`, `dry_run`, `outcome`, `stt_text`,
  `label`, `label_source`, `labeled_utc`. `outcome` заполняется, когда диалог, начатый hit,
  заканчивается: `answered`, `empty_stt`, `cancelled`, `error`, `arbiter_lost`; `dry_run` —
  сразу при записи. `stt_text` — текст STT_END этого диалога. Метки ставит только pulsar:
  `hit` → `label=true`, `label_source=default`, `labeled_utc` = время записи (метка по
  умолчанию, не подтверждение); `miss` → `label=missed`, `label_source=user`; кнопка
  «Wake: ложное срабатывание» ставит `label=false`, `label_source=user` у самого нового
  `hit` за последние 10 минут (если такого нет — предупреждение в логе, файлы не меняются).
- Порог и окно берутся из манифеста модели `<stem>.json` рядом с `.tflite`
  (`micro.probability_cutoff` в (0,1), `micro.sliding_window_size` 1..50), иначе 0.9 / 10;
  источник пишется в лог при старте (`wake events: … cutoff … window …`).
- Ретеншн: не больше 300 МБ или 3000 событий. Сначала удаляются самые старые непомеченные
  `near`, затем непомеченные `hit`, затем самые старые вообще; помеченные — последними.
- `stats.json`: `since_utc`, `listening_seconds` (время, реально поданное детектору, без
  мьюта), `hits`, `near`, `miss`, `dry_run_listening_seconds`, `dropped`,
  `model_sha256`. Счётчики продолжаются между перезапусками.

Сущности Home Assistant (ESPHome):

- кнопка `wake_false_alarm` «Wake: ложное срабатывание»;
- кнопка `wake_missed` «Wake: не услышала»;
- переключатель `wake_event_recording` «Wake: запись событий» (по умолчанию включён,
  `state.conf` `wake_event_recording=`);
- переключатель `wake_dry_run` «Wake: тестовый режим (без ответа)» (по умолчанию выключен,
  `wake_dry_run=`): подтверждённый hit записывается с `outcome=dry_run`, но не начинает
  диалог, не участвует в арбитраже и не приглушает музыку. При выключенной записи hit всё
  равно не отвечает, но ничего не сохраняется.

Запись работает только для кастомного детектора «Рикардо» (`wake_word=ricardo`); нативный
спотер не пишет. При мьюте микрофона кольцо не ведётся и время прослушивания не считается.
Поток обработки только копирует аудио в ограниченный канал: при отставании диска окно
теряется и увеличивает `dropped`, микрофон не блокируется.

Как забрать файлы:

```bash
adb -s <serial> pull /data/pulsar/wake-events/ ./wake-events/
# или по ssh:
scp -r root@<ip>:/data/pulsar/wake-events/ ./wake-events/
```

Сбор и разметка этих событий — `projects/station/tools/wakeword-personalize/README.md`.

## Build

Linux or WSL2 with Bazelisk (Bazel 9.3.2) and a host C/C++ compiler. Zig 0.14.1,
Rust 1.99.1 and the sendspin C/C++ libraries come from the root `MODULE.bazel`:

```bash
bazel test //projects/station/pulsar/satellite/...

# Deployable daemon for one station ABI (glibc 2.36 / 2.23).
bazel build -c opt \
  --platforms=//platform/bazel/zig:armhf_linux \
  --define=pulsar_version="$(node platform/ci/version.mjs --unit pulsar)" \
  //projects/station/pulsar/satellite:station_binary
```

The outputs are `bazel-bin/projects/station/pulsar/satellite/pulsar` (stripped)
and `pulsar.debug` (unstripped; `pulsar` carries a `.gnu_debuglink`), copied by CI to
`satellite/build/<arch>/`. `PULSAR_BUILD_TIME` defaults to `unknown`; the release
workflow passes HEAD's commit date with `--define=pulsar_build_time=...`.
Targets are Linux-only and skipped on macOS.

The active Midi uses the armhf userland (`//platform/bazel/zig:armhf_linux`).

Put the model here before an install:

```bash
cp /path/to/ru_ricardo_mww.tflite satellite/wakewords/
# необязательно: манифест с micro.probability_cutoff / micro.sliding_window_size
cp /path/to/ru_ricardo_mww.json satellite/wakewords/
```

`pulsar-install` copies it to `/data/pulsar/wakewords/` with a SHA-256 check. The installer is
the Rust crate `projects/station/pulsar/installer`; upstream installer changes are ported by
hand. Run it from the pulsar directory:
`cd projects/station/pulsar && cargo run -p pulsar-installer -- --list`.
Without the model the daemon starts but logs that the Ricardo detector is
missing; it does not silently fall back to «Алиса».

## Релизы и деплой

Код и релиз Pulsar живут в монорепозитории `proflyder/monorepo`
(`projects/station/pulsar/`). GitHub Releases и теги в монорепозитории запрещены; источник
обновлений станции — OCI-пакет `ghcr.io/proflyder/pulsar-firmware`.

Версию вычисляет CI, руками её править не нужно: `projects/station/pulsar/VERSION` хранит только
базу `v0.6`, а patch = число коммитов, затрагивающих `projects/station/pulsar/**` в истории
`HEAD^1` (`platform/ci/version.mjs`). Вычисляемые `v0.6.NNN` новее ручных `v0.5.10NN`.
Смену major.minor достаточно записать в `VERSION` одной строкой.

1. Обычный PR в `develop`. Отдельный PR «поднять версию» не нужен: смерженное изменение Pulsar
   само является релизом.
2. Каждый PR, затрагивающий Pulsar, собирает release-shaped артефакт: обе архитектуры с
   вычисленной версией (`--define`), radio `.ybl`, `SHA256SUMS`, проверка `--version` под qemu.
   Из этого репозитория PR публикует его как `tree-<git tree hash>` с build provenance и
   аннотацией `org.opencontainers.image.version`.
3. Merge PR (squash) проводит юнит `pulsar` через `deploy-home` (reusable `_deploy-home.yml` →
   `_native.yml`). `native-release` считает tree деплоимого коммита, проверяет `tree-<hash>` и
   provenance, берёт версию из аннотации артефакта и ставит на тот же digest
   `ghcr.io/proflyder/pulsar-firmware:<version>` и `:latest` — байты, прошедшие PR, не
   пересобираются. Если tree-тега нет или provenance не сходится, job падает: `deploy-home`
   ничего не собирает и не публикует; нужно перезапустить PR CI и заново смержить. История для
   native не используется. Тег версии неизменяем по содержимому: другой digest — отказ, тот же —
   no-op; двигается только `latest`.
4. Сломанный или недоснятый релиз пересобирается вручную: Actions → «Пересобрать и задеплоить
   сервисы» (`deploy-services.yml`) с галочкой `pulsar`. Это единственный путь, который
   собирает Pulsar с нуля и может заменить опубликованные байты (`replace_artifacts`).
5. Job `deploy-station` ждёт одобрения в Environment `Station` (required reviewer).
6. После одобрения job поднимает VPN (группа `ci`), затем `hashicorp/vault-action` по
   GitHub OIDC (роль `deploy-station`) читает `secret/data/ci/deploy-station` и вызывает
   `tools/ha_firmware_deploy.py --tag <version>`: HA `homeassistant.update_entity` → сущность
   «Firmware» видит версию → `update.install` → колонка скачивает слои, проверяет `SHA256SUMS`
   и `--version`, меняет бинарник (старый остаётся `.prev`) и перезапускается. Скрипт ждёт
   `installed_version == version` и ещё 90 с следит за стабильностью; откат `supervise.sh` на
   `.prev` или недоступность сущности дольше 30 с валят job.
7. Проверить в HA: «Firmware» показывает установленную версию, колонка онлайн; при сомнениях —
   `ctl.sh log` на станции.

### Источник обновлений — GHCR

Апдейтер станции читает публичный OCI-артефакт `ghcr.io/proflyder/pulsar-firmware` (тег `latest`;
аннотация `org.opencontainers.image.version`, слои `pulsar-<arch>.bin`, `SHA256SUMS`,
`zigbee-*.ybl`) и проверяет digest слоя, `SHA256SUMS` и `--version`. Этот пакет публикует
монорепозиторий; константа — `pulsar_update::UPDATE_REPO`.

Прошивка старше `v0.5.1007` читает прежние GitHub Releases и через HA не обновится:
на такую станцию бинарник ставится вручную (`pulsar-install` или замена `pulsar` + `.prev` и
`ctl.sh restart`).

Повторный деплой уже опубликованной версии — `workflow_dispatch` для
`deploy-home (вручную)` с `units=pulsar`: job `deploy-station` ставит версию из аннотации
опубликованного `latest`, ничего не собирая и не перезаписывая OCI-тег, либо повторный approve
существующего run. Если версия уже стоит, скрипт печатает `already installed` и выходит успешно.

Откат через dispatch **невозможен**: обновлятор предлагает только более новые версии, поэтому
старая версия не появится в `latest_version`. Откат делается на станции: `.prev` (или резервная
копия бинарника) и `ctl.sh restart`, подробности и команды — в корневом `docs/OPERATIONS.md`
(раздел про станцию). После отката автообновление не поставит сломанную версию повторно
(маркер `update_attempt`).

Что должно быть настроено в GitHub (значения не хранятся в репозитории):

- Environment `Station`: required reviewer;
- его secrets: `VPN_SERVER`, `VPN_CERT_P12_B64`, `VPN_CERT_PASSWORD`, `OPENBAO_ADDR`,
  при необходимости `OPENBAO_ROLE` (по умолчанию `deploy-station`);
- в OpenBao роль `deploy-station` для `auth/github` и секрет `secret/data/ci/deploy-station`
  с ключами `ha_url`, `ha_token`, `entity_id` (сущность `update.<station>_firmware`).

## Rollback

Keep `/data/pulsar/pulsar.prev`, `state.conf` (compatible with `.prev`) and
`wakewords/ru_ricardo_mww.tflite`; roll back with `ctl.sh rollback`, which returns
Bluetooth to the stock player before `.prev` starts (`docs/bluetooth.md`). The manual
`mv pulsar.prev pulsar && ctl.sh restart` is safe only without a Bluetooth ownership
snapshot (README, «Автоматический и ручной откат»). Commands — monorepo `docs/OPERATIONS.md`.
