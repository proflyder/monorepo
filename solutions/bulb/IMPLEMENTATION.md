# Bulb 0.3.2 · рабочая инструкция в монорепозитории

18 декабря 2026. Версия исходников 0.3.2, редакция проектных требований 0.2. Старый `generated/Bulb.html` остаётся презентацией. Для прослушивания собрать и открыть **`dist/Bulb-Player.html`**. Не требуется сервер, доступ к микрофону или вход в аккаунт. Не публиковалось в BB Connect.

## Монорепозиторий и Rust workspace

Bulb — переиспользуемое решение в `solutions/bulb`, без привязки к проекту. Исходные документы 01–12, выпуски и замеры лежат рядом с кодом в исходном виде.

| Путь | Содержимое |
|---|---|
| `solutions/bulb/src/`, `solutions/bulb/Cargo.toml` | Rust-ядро: `Scene`, `Analyzer`, C ABI, Wasm-мост |
| `solutions/bulb/shaders/` | WGSL-материалы `tide` и `ribbon` |
| `solutions/bulb/include/bulb.h` | C ABI 1 |
| `solutions/bulb/web/`, `build.cjs`, `tests/*.cjs` | браузерный плеер, виджет, модуль и ручные тесты |
| `solutions/bulb/android/` | Kotlin `app.bulb.Motion`/`BulbLayer`, JNI-мост и компоненты Bazel; `BulbView.kt` и Gradle-обвязка для отдельной сборки |
| `solutions/bulb/native/` | Windows-хост: wgpu 24, `--smoke`, `--bench`, loopback процессов, WAV-транспорт |
| `solutions/bulb/generated/`, `presentation/` | снимок старой презентации и вендорный `marked` |

Корневой `Cargo.toml` включает `solutions/bulb` в workspace; общий `Cargo.lock` и `[workspace.lints]` — корневые. Крейт `bulb` наследует лицензию и линты и добавляет `staticlib` к типам крейта; действует корневой `[profile.release]` (`lto = "thin"`, `panic = "unwind"`). `solutions/bulb/native` исключён из workspace, это отдельный крейт со своим `Cargo.lock`; его зависимости (`wgpu` 24.0.5, `winit` 0.30.12, `cpal`, `hound`, `windows`) зафиксированы там.

В коде монорепозитория комментариев нет; пояснения перенесены в [README](README.md), «Заметки к коду» и [11-decisions.md](11-decisions.md).

## Инструменты и проверки

Версии и внешние требования прежней проверенной среды (подготавливаются заранее, не командами этой инструкции): rustc 1.100.1 Windows GNU, Node 26.13, `naga-cli` 31.0.1, Playwright Core 1.66 и Chrome; пакеты `wgpu` 24.0.5 и `winit` 30.0.12 зафиксированы в `solutions/bulb/native/Cargo.lock`. В монорепозитории `mise.toml` задаёт Node 26.13.0 и Bazelisk 1.30.0, `rust-toolchain.toml` — Rust 1.99.1 с `rustfmt`, `clippy` и целями `wasm32-unknown-unknown`, `aarch64-linux-android`, `x86_64-linux-android`, `x86_64-pc-windows-gnu`. Для Windows-хоста нужен GNU binutils с `dlltool` и `as` в `PATH`; для Android — SDK/NDK из `platform/ci/units.mjs` (`cmdline-tools;23.0`, `ndk;28.2.13676358`); для браузерных проверок — подготовленные `playwright-core@1.66.0`, Chrome и `naga-cli` 31.0.1; для демо — FFmpeg/FFprobe. Локальные `.tools/` и `.tools/env.ps1` не требуются и в Git не входят.

Проверки через `mise` и Bazel из корня репозитория:

```sh
mise install
mise run test bulb
mise run test bulb-android
mise run ci:unit bulb
mise run ci:unit bulb-android
```

Прямые цели Bazel:

```sh
bazelisk test //solutions/bulb:unit_tests //solutions/bulb:motion_tests //solutions/bulb:abi_test //solutions/bulb:clippy //solutions/bulb:rustfmt
bazelisk test --config=android //solutions/bulb/android:jni_test //solutions/bulb/android:apk_test
bazelisk build --config=android //solutions/bulb/android:bulb
```

Ядро также проверяется Cargo из корня: `cargo test -p bulb --locked`.

### Ограничения CI

`platform/ci/units.mjs` содержит два юнита для `solutions/bulb/**`:

* `bulb` (platform `bazel`): тесты `unit_tests`, `motion_tests`, `abi_test`, `clippy`, `rustfmt`; сборка `//solutions/bulb:all`.
* `bulb-android` (platform `android`): тесты `jni_test`, `apk_test`; сборка `//solutions/bulb/android:bulb`; SDK-пакеты `cmdline-tools;23.0`, `ndk;28.2.13676358`.

CI не запускает браузерные `tests/*.cjs`, `tests/curve.cjs`, Windows-хост `native/`, физический Android/GLES, FFmpeg-запись демо, GPU-бенчмарк и проверку звука на устройстве. `BulbView.kt` не входит в Bazel-цель: ему нужен `dist/Bulb-View.html` в assets. Эти проверки выполняются локально по разделам ниже.

## Шкала реакции 1–100 и `k`

Каждые 10 мс анализатор берёт абсолютную среднюю мощность каналов после удаления постоянной составляющей. Это цифровой уровень RMS в dBFS, не LUFS и не физическая громкость в комнате. Для уровня `L` в dBFS:

```text
x = clamp((L + 60) / 54, 0, 1)^1.5 × g
target = 1 + 99 × k × x / (1 + (k − 1) × x)
```

`g` от 0 до 1 — известное положение программного регулятора для входа до изменения громкости. Если громкость уже учтена в PCM, `g = 1`; второй раз регулятор не применять. `k` от 1 до 20, по умолчанию 9. При `k = 1` зависимость линейна, при увеличении `k` тихий звук получает больший отклик; промежуточной точки переключения нет. В снимке индекс 2 хранит цель в диапазоне 0,01–1,00, то есть силу на шкале 1–100 после умножения на 100 и до художественной интенсивности. В тишине остаётся 1 и ход обеих фаз; максимум 100.

В Rust это `Scene.slope`, в Web — `settings.slope`. В настройках плеера «Отклик на тихий звук» меняет `k` и сохраняется в стиле; при импорте старого стиля без поля применяется 9. Точка на графике показывает цель, число справа — уже сглаженную реакцию. Временное сглаживание: рост 120 мс, спад 320 мс, линейная интерполяция между шагами 10 мс. Меняются скорость течения и сила деформации, а не прозрачность всей сцены.

Шкала 5–95 и линейный отклик — история версии 0.3.0, она описана в [RELEASE-0.3.md](RELEASE-0.3.md). Текущие значения и исторические сравнения разделены там же.

## Плеер и Web

`build.cjs` из `solutions/bulb` собирает `dist/`: `Bulb-Player.html`, `Bulb-View.html`, `bulb.mjs`, скомпилированные GLSL (`tide.*`, `ribbon.*`, `reference.vert`). Нужны подготовленная цель `wasm32-unknown-unknown` из `rust-toolchain.toml` и `naga-cli` 31.0.1; установка сторонних инструментов в эту инструкцию не входит. `build.cjs` ищет `target/wasm32-unknown-unknown/release/bulb.wasm` относительно `solutions/bulb`; в монорепо Cargo по умолчанию пишет в корневой `target/`, поэтому переменную `CARGO_TARGET_DIR=target` задавать явно на ту же команду:

```sh
CARGO_TARGET_DIR=target node build.cjs
```

PowerShell-аналог однократно, без изменения окружения сессии:

```powershell
cmd /c "set CARGO_TARGET_DIR=target&& node build.cjs"
```

`dist/` игнорируется Git. Всегда пересобирать `dist/` этой командой, не используя старую копию wasm.

Плеер: открыть `dist/Bulb-Player.html` локально в Chrome или Edge с WebGL 2, WebAssembly, Web Audio и разрешённым Worker из Blob. Если оболочка чата запрещает сценарии, скачать и открыть файл браузером. При старте создаётся 40-секундная инструментальная дорожка; нажать Play, «Свой трек» или перетащить файл. Видеокадры из MP4 не читаются, нужна поддерживаемая браузером аудиодорожка. Ограничения локального файла: 120 МиБ, 10 минут, моно или стерео; файл декодируется целиком в RAM и не отправляется по сети; на слабом телефоне начать с короткого трека. Прогресс — навигация по музыке. Пробел — воспроизведение или пауза вне элементов управления; Escape закрывает открытую панель настроек. После нескольких секунд бездействия панель исчезает, касание поля или движение мыши возвращает её. В настройках доступны два материала, четыре палитры, свои цвета, фон, интенсивность, инерция, прозрачность, свечение, масштаб 25–200%, «Отклик на тихий звук» и «Блики». Смена формы сохраняет время музыки. Отдельный источник «Этюд» воспроизводит сценарий 10 без звука; его вход и инерция зафиксированы для сравнения кадров.

В отличие от демонстрации презентации, движение получает данные из PCM. В браузере перед воспроизведением анализ выполняет Worker, после старта кадровый цикл выбирает состояние по часам воспроизведения. В нативном тестовом хосте локальный WAV подаётся в анализатор порциями при показе. Масштаб 100% использует физические пиксели с учётом DPR. Форма «Перелив» занимает квадрат локальной области, «Лента» — всю ширину; размер области указан под слайдером. Лимит тестовой веб-обёртки 33 554 432 пикселя буфера и пределы драйвера. На отказе выбранный масштаб не снижается автоматически. В веб-плеере за фильтрацию масштабированной поверхности отвечает браузер.

`bulb.mjs` — локальный ES-модуль: `createBulb(canvas)` возвращает Promise с экземпляром WebGL2; `createAnalyzer(rate)` даёт анализатор для Worker. Для потока: `resize(width,height,scale)`, `setTrack(frames,levels)`, `pushFeatures(values,level)`, `render(seconds)`, `renderLive(fraction)`, `settings`, `preset()`, `applyPreset(scene,width,height)`, `setSourceGain(g)`, `destroy()`. Владелец canvas предоставляет исключительный WebGL-контекст; для сайта модуль подключать по HTTP(S). Встроенный Worker `web/worker.js` синтезирует дорожку и гонит её тем же анализом, что пользовательский звук.

### Браузерные проверки

Из `solutions/bulb` после сборки `dist/` (нужны подготовленные `playwright-core@1.66.0` и Chrome; установка в инструкцию не входит):

```sh
node tests/player.cjs
node tests/widget.cjs
node tests/curve.cjs
node tests/volume.cjs
node tests/tracks.cjs
node tests/disc.cjs
node tests/light.cjs
node tests/rays.cjs
node tests/stress.cjs
```

Все запускают Chrome (`channel: 'chrome'`, `--enable-unsafe-swiftshader`) в офлайн-режиме. Это проверки программного вывода, а не измерение кадров физического дисплея и не замена Android.

| Тест | Что проверяет и что оставляет |
|---|---|
| `tests/curve.cjs` | Открывает `dist/Bulb-Player.html` или путь из аргумента (для HTML специального примера требует `#volume=25`), включает панель, ставит `pos=3`, сохраняет `dist/Response.png`, проверяет кривую для `k=1,5,9,20` по формуле и `slope` в `preset()`, затем сброс к 9. |
| `tests/widget.cjs` | Сохранение/импорт стиля, старый стиль получает `optics=1` и `slope=9`, отклонение неверных значений без частичного применения, PCM 44,1/48 кГц. |
| `tests/player.cjs` | Встроенный и «Этюд»: повтор кадра 1,06 с, изменение в 2,78 с, альфа в 9,5 с, границы событий, `dist/ribbon.png`, перемотка. Дополнительные аргументы — локальные аудио/видеофайлы. |
| `tests/volume.cjs` | Mute и возврат, пауза, цифровой gain, сглаженная реакция в 1–100 и изменение кадров; скриншот `dist/volume-test.png`. |
| `tests/tracks.cjs` | Встроенный трек и до трёх локальных записей длиннее 8,75 с: совпадение потоковой и предрасчитанной позы, углы палитры; при трёх записях — `dist/Tracks.png` (4 столбца × 3 строки, 2,61/5,63/8,75 с). |
| `tests/disc.cjs` | 24-треугольный диск против полного `reference.vert` на 512², разница не больше 4/255, снаружи круга нет изменений. |
| `tests/light.cjs` | Два ряда по 2400 кадров с шагом 1/60 с на 192² при штатных параметрах и при интенсивности 150%/свечении 200%: пороги среднего изменения RGBA 5%, внешнего поля 3%, прозрачная граница. |
| `tests/rays.cjs` | Профиль дополнительной альфы на 22 px снаружи границы при 640² по 360 направлениям для шести поз: разброс длин и пиковая резкость не выше 8 из 255. |
| `tests/stress.cjs` | 6000 обновлений `BulbView` конфигурации и признаков без ошибок WebGL и потери контекста. |

Визуальные проверки: просмотреть `dist/Response.png` (шкала 1–100, кривые `k`), `dist/ribbon.png`, `dist/volume-test.png`, `dist/Tracks.png` и кадры демо. Для отдельной HTML-сборки с встроенным примером Too Much `node tests/curve.cjs путь/к/HTML` проверяет старт на громкости 25% и оставляет `dist/Response.png`.

### Воспроизводимая запись демо

Локальные сценарии `.tools/flower-build.cjs` и `.tools/flower-video.cjs` в Git не входят; для повторной записи достаточно подготовленных Playwright Chrome и FFmpeg (внешние требования прежней среды, не устанавливаются этой инструкцией). Порядок:

1. Собрать `dist/` командой выше. Подготовить локальный источник звука вне Git (для записи 0.3.2 это 30-секундное превью Apple Music 6819802968; позиция Spotify не используется) и отдельно сохранить его исходный стереопоток AAC.
2. Запустить `playwright-core` с Chrome, открыть `dist/Bulb-Player.html` офлайн. Загрузить трек через `#file`, дождаться `ready` и `mode === 'local'`, затем остановить воспроизведение, чтобы время задавалось только рендером кадров.
3. Включить «Перелив» `tide`, штатную автопалитру, громкость плеера 25% (`setGain(0.25)`, то есть вход `g = 0.25`), «Отклик на тихий звук» `slope = 9`, масштаб 100%. Для кадра `i` вызывать `bulb.render(i/60)` при 60 кадрах/с; для 30 с это `i = 0…1799`. Размер вывода 1440 × 1440 (`bulb.resize(1440,1440,1)`), непрозрачный фон `#050511`.
4. Захватывать кадр в том же `page.evaluate`, сразу после `bulb.render(i/60)`: скопировать `#orb` на непрозрачный фон `#050511` (например, в отдельный 2D canvas 1440 × 1440 с заливкой и `drawImage`, затем `toDataURL`) и вернуть изображение из того же вызова. Нельзя делать отдельный `screenshot` или второй `evaluate` после `render`: буфер WebGL может быть очищен или перерисован, и кадр разойдётся с музыкой. Настройки и размер между кадрами не менять; кадры складывать вне Git.
5. Для повтора по PNG сохранить `frames/%05d.png` и собрать видео с исходным аудио без изменения громкости (AAC копируется, без `volume`/`loudnorm`):

```sh
ffmpeg -framerate 60 -i frames/%05d.png -i preview.m4a \
  -map 0:v:0 -map 1:a:0 -c:v libx264 -crf 15 -preset fast \
  -pix_fmt yuv420p -movflags +faststart -c:a copy -shortest \
  dist/Bulb-Flower-In-A-Hurricane.mp4
```

Историческая запись 0.3.2 передавала те же JPEG-кадры из `page.evaluate` в FFmpeg через `image2pipe` (stdin, `-f image2pipe -vcodec mjpeg -framerate 60 -i -`) с теми же параметрами `libx264 -crf 15 -preset fast -pix_fmt yuv420p -movflags +faststart` и `-c:a copy`; PNG-последовательность выше — воспроизводимая замена без локального скрипта.

6. Проверить результат: `ffprobe` — размер 1440 × 1440, 60 кадров/с, стерео AAC; `ffmpeg -v error -i dist/Bulb-Flower-In-A-Hurricane.mp4 -f null -` — полное декодирование; извлечь шесть кадров с шагом 5 с (0, 5, 10, 15, 20, 25 с) и визуально сверить Перелив, отсутствие сбоев и соответствие звуку. Для записи 0.3.2 это зафиксировано в [11-decisions.md](11-decisions.md), запись 37; медиа и сценарии вне Git.

## Поставка Windows и библиотека

* **`bulb-native.exe`** — нативный тестовый хост. Двойной щелчок запускает беззвучный 12-секундный этюд в цикле; перетаскивание WAV запускает локальную дорожку. Клавиши: F11 — полноэкранный режим текущего дисплея, Esc — выход, `+`/`=` и Numpad+ — увеличить масштаб на 25 п. п. (до 200%), `−` и Numpad− — уменьшить (до 25%), `0` — вернуть 100%. Для аудио дерева выбранного процесса использовать `--pid` с числовым PID. Оконный хост показывает «Перелив», `Layer` поддерживает оба материала. Собран для Windows x64 и не подписан; готовой программы обоев в поставке нет.
* **`bulb.dll`** — интерфейс данных с C ABI 1. Никаких окон и автоматического захвата. Заголовок `include/bulb.h`, импортная библиотека `libbulb.dll.a` для GNU, тест `tests/abi.c` (Bazel `//solutions/bulb:abi_test`). Приложению на другом компоновщике доступна динамическая загрузка экспортов. Имена функций и коды возврата заданы в заголовке; вызовы конкретной сессии сериализуются на её потоке. Нативный модуль Kotlin с JNI и две статические сборки ядра находятся в `android/`; готового AAR нет. В монорепо JNI-библиотека собирается из исходников через Bazel; `.a` для Gradle-сборки вне монорепо готовит `android.ps1` и они не коммитятся.
* **`bulb.mjs`** — локальный ES-модуль со встроенными Wasm и GLSL. Фабрика `createBulb(canvas)` возвращает Promise с экземпляром WebGL2. Передать физические размеры в `resize(width,height,scale)`, подключить массив через `setTrack`, выбрать `use('tide')` или `use('ribbon')`, вызывать `render(seconds)` по часам хоста. Параметры меняются через `settings`, для освобождения вызвать `destroy()`. Владелец canvas предоставляет библиотеке исключительный WebGL-контекст. Для сайта подключать по HTTP(S) с поддержкой ES-модулей.
* **`src`** — Rust-ядро без сторонних зависимостей. Файл `shaders/tide.wgsl` используется напрямую в wgpu, в браузер попадает через Naga. Модуль Ленты подключается через `register` без смены алгоритма анализа. Для своего материала нужны совместимый блок uniform в binding 0 и три вершины без vertex buffer.
* **`AUDIO-RESULTS.md`** и **`GPU-RESULTS.md`** — что измерено, при каких условиях и что остаётся проверить; тест аудио из трёх записей — отдельный опциональный прогон по [AUDIO-RESULTS.md](AUDIO-RESULTS.md).

## Ввод данных, C ABI и JNI

### Rust, Web и C

* **Rust.** После каждого `Some(v)` от `dsp.push` вызвать `scene.push_level(v, dsp.level())`; для уровня до громкости задать `g` через `scene.push_level(v, level * g)` или `Scene.slope` для `k`. Для внешних данных без уровня `scene.push(v)` берёт уровень `max(energy, 0,82·low)` после общего AGC и текущий `slope` (по умолчанию 9). Тик без данных — `scene.gap()`: 50 тиков удержания, затем 140 тиков перехода в ambient. Трек и громкость — `scene.set_track(seed, energy)`, обложка — `scene.set_artwork(rgba, w, h)`, явная палитра — `scene.set_palette`, стиль — `scene.look`. Всё это описано в [13-unified](13-unified.md). Передавать шаг каждые 10 мс, в том числе тишину. Плавная сила в выходном блоке умножается на художественную интенсивность хостом. Полная раскладка блока ниже.
* **Web (JavaScript).** Один шаг равен 10 мс. Для JavaScript в отдельном Worker вызвать `createAnalyzer(48000)` либо `createAnalyzer(44100)`; передавать `process(left,right,onFrame)`, где каналы — `Float32Array`, для моно второй параметр `null`. Обработчик получает временный вид из десяти значений и номер шага от единицы; до возврата скопировать значения в собственный массив, начиная со смещения `(номер шага − 1) × 10`. Передаваемая в `setTrack` плоская последовательность `Float32Array` содержит `low, body, air, energy, tone, brightness, flux, impact, accent, section`; последние три равны нулю при отсутствии события. Нулевой момент до первого шага относится к покою. Для возврата к этюду вызвать `setTrack(null)`. Для длинных треков перемотка назад пересчитывает движение от начала. Для потока `pushFeatures(features,level)` и `setTrack(frames,levels)` принимают `Float32Array` уровней по шагу; без уровня ядро выводит его само. Спектр Wallpaper Engine — `pushSpectrum(bands128)` и `step()` каждые 10 мс; пропуск — `pushGap()`. Трек — `setTrackInfo(key, playing, loudness)`, обложка — `setArtwork(rgba, w, h)`, текущая палитра — `currentPalette()`. `settings.palette` по умолчанию `null`: палитру выбирает ядро; массив из 9 чисел задаёт её явно с переходом 1,5 с. `settings.slope` 1–20, по умолчанию 9; старый пресет получает 9. `setSourceGain(g)`/`BulbView.gain(g)` — для PCM до громкости. `bulb.activity` — сглаженная сила 0,01–1,00 до интенсивности; отображаемая шкала 1–100. При разрыве подачи в виджете свыше 130 мс включается холостой ход.
* **C (C ABI 2).** Добавлены `bulb_gap`, `bulb_look` (chroma, rays, glow, clarity, optics, reflections), `bulb_palette` (9 чисел и время перехода), `bulb_track` (ключ UTF-8, playing, loudness), `bulb_artwork` (RGBA, до 1024×1024; −4 — серая обложка, палитра не меняется) и `bulb_spill` (снимок для прохода отражений). Остальное как в ABI 1: Создать независимую сессию с 44100/48000 Гц, одним или двумя каналами (`bulb_create`); `(0,0)` принимает только внешние признаки. Подавать float32 interleaved через `bulb_pcm`, 1–48000 аудиокадров за вызов. Внешняя разметка требует отдельной сессии `(0,0)`; `bulb_controls` принимает 10 значений 0..1 на шаг 10 мс. При смене песни или разрыве сбросить состояние (`bulb_reset`). `bulb_latest` даёт последний шаг, историю событий по нему восстановить нельзя; для сбора каждого события подавать по одному шагу и считывать результат сразу. `bulb_sample` позволяет обратиться к последнему и 50 предыдущим состояниям; время в микросекундах от последнего сброса, положительное опережение требует заранее поданных данных. `bulb_source_gain` 0..1 сохраняется через reset. Вывод в GPU осуществляет хост. Заголовок `include/bulb.h`; сессии привязаны к потоку, не больше 16 на поток; вызовы `bulb_pcm`/`bulb_sample` без аллокаций. Ошибки: −1 аргументы, −2 устаревший/чужой дескриптор, −3 время вне истории. Отдельного символа для `slope` в C ABI нет: используется значение по умолчанию 9.

### Блок 256 байт

16 последовательных `vec4` float32 (64 float32), нумерация с нуля. `bulb_sample`/`Scene::sample` возвращают этот блок; `bulb_sample` пишет 256 байт в binding 0 `shaders/tide.wgsl`.

| Вектор | Индексы | Содержимое |
|---|---|---|
| 0 | 0–3 | aspect, фаза течения, плавная сила реакции 0,01–1,00 (Web умножает её на интенсивность; в снимке ядра множителя нет), общая альфа (в снимке ядра 1; Web умножает на непрозрачность) |
| 1 | 4–7 | low, body, air, energy |
| 2 | 8–11 | тональность спектра, яркость спектра, перестройка (`section × drive`), верхний акцент |
| 3 | 12–15 | огибающие левого и правого входа, вес следов и угол палитры в радианах |
| 4–10 | 16–43 | до семи следов: положение вдоль пути, сила, направление, ширина |
| 11 | 44–47 | импульс размера (x), 0 (y, чтобы цикл следов его пропускал), сила отражений (z), не используется (w) |
| 12–14 | 48–59 | холодный, тёплый и промежуточный цвета RGB в кодах дисплея [0,1]; компоненты w (индексы 51, 55, 59) передают изменения низа, середины и верха |
| 15 | 60–63 | код лучей 0,5 + 0,5 × rays, свечение, прозрачность слоёв (`clarity`) — всё из `Look` ядра; фаза дальнего слоя |

Для прохода отражений `bulb_spill` копирует блок, пишет в вектор 4 `cx, cy, radius, aspect` (NDC цели, радиус в долях половины высоты) и обнуляет векторы 5–10.

Для Ленты задать все три цвета явно. Альфа premultiplied. В первом прототипе часть смешивания выполнена в кодированном SDR, точная линейная композиция и HDR остаются задачами.

### Android и JNI

Цель `//solutions/bulb/android:bulb` — `android_library`, экспортирующая `bulb_kt` (`src/main/java/app/bulb/Motion.kt`, `BulbLayer.kt`, `src/main/assets/bulb/*`, manifest) и зависящая от `libbulb_bridge.so` только для Android-платформы. `libbulb_bridge.so` — `cc_binary` из `src/main/cpp/bridge.c`, линкуется с `//solutions/bulb:c_api` (Rust `staticlib` под `aarch64-linux-android`/`x86_64-linux-android` через `rules_rust`), флагами `-Wl,-z,max-page-size=16384`, `-Wl,--exclude-libs,ALL` и `-landroid -llog -ldl -lm`. Готовые `.a` в репозиторий не кладутся. Цели `jni_arm64`/`jni_x86_64` собирают обе ABI; `apk_test` проверяет в фикстурном APK `lib/arm64-v8a/libbulb_bridge.so`, GLSL-ассеты `assets/bulb/{tide,ribbon}.{vert,frag}` (рядом лежит `spill.{vert,frag}`) и классы `app.bulb.Motion`/`BulbLayer` в dex. `jni_test` проверяет ELF `e_machine` 183 (arm64) и 62 (x86_64) и экспорт `Java_app_bulb_Motion_{create,gainNative,closeNative,resetNative,pushNative,controlsNative,sampleNative}`; новые `gapNative`, `lookNative`, `paletteNative`, `trackNative`, `artworkNative`, `spillNative` компилируются в той же `.so`. Реальный запуск на устройстве не входит ни в `jni_test`, ни в CI.

`Motion(rate, channels)` создавать, кормить и опрашивать на одном выделенном потоке; `Motion.external()` — сессия `bulb_create(0,0)` без PCM, хост раз в 10 мс подаёт `controls` из 10 значений 0..1 (порядок как у `bulb_controls`), `push` для неё запрещён. `sample(timeUs, aspect, out[64])` возвращает `false` при −3; `reset` и `close` — на владельце. `BulbLayer(assets, ribbon = false)` — один экземпляр на контекст GLES 3; хост владеет framebuffer, viewport, очисткой и восстановлением состояния; `draw(snapshot)` выставляет blend premultiplied. `gap()`, `look`, `palette`, `track`, `artwork` повторяют C ABI 2. Палитру хост не пишет в снимок: её задаёт ядро. `BulbLayer.spill(assets)` рисует проход отражений по снимку из `Motion.spill`. `android/BulbView.kt` — отдельный WebView-адаптер (PCM 16 бит little-endian до 4800 кадров за вызов, `BulbView.html` в assets), в Bazel-цель не входит.

Gradle-файлы, `android.ps1`, `package.ps1` сохранены для сборки вне монорепозитория. `android.ps1` из `solutions/bulb` собирает `staticlib` для `aarch64-linux-android` и `x86_64-linux-android` и ищет `target/<triple>/release/libbulb.a` относительно `solutions/bulb`; в монорепо Cargo по умолчанию кладёт их в корневой `target/`, поэтому запускать его нужно с `CARGO_TARGET_DIR=target` (PowerShell: `cmd /c "set CARGO_TARGET_DIR=target&& powershell -NoProfile -File android.ps1"` из `solutions/bulb`). Скрипт также требует готовый `dist/` с четырьмя GLSL, кладёт `.a` в `android/prebuilt/<abi>/` (каталог игнорируется Git), копирует `dist/*.{vert,frag}` в `android/src/main/assets/bulb/` и `include/bulb.h` в `android/src/main/cpp/`. После этого Gradle/CMake собирают `libbulb_bridge.so` из `src/main/cpp/bridge.c`. Готового AAR нет; в монорепозитории Android-приложение использует Bazel-цель, а не `android/prebuilt`.

Приложение `projects/mobile/android` подключает `//solutions/bulb/android:bulb`; его музыкальная вкладка и приём потока признаков станции описаны в [projects/mobile/android/README.md](../../projects/mobile/android/README.md), протокол потока — в [pulsar-motion](../../projects/station/pulsar/docs/architecture.md#pulsar-motion), ретрансляция — в [solutions/ha-bridge/README.md](../../solutions/ha-bridge/README.md).

## Windows-хост (`native/`)

Отдельный Cargo-проект для Windows x64. Корневой workspace печатает Rust-ядро в `<repo>/target/`, а `native/` со своим `Cargo.lock` — в отдельный `solutions/bulb/native/target/` (его не нужно смешивать с корневым `target`). Сборка из корня репозитория в PowerShell:

```powershell
cargo build --release --locked --manifest-path solutions/bulb/native/Cargo.toml
cargo test --release --locked --manifest-path solutions/bulb/native/Cargo.toml
.\solutions\bulb\native\target\release\bulb-native.exe --smoke
.\solutions\bulb\native\target\release\bulb-native.exe --bench
.\solutions\bulb\native\target\release\bulb-native.exe
.\solutions\bulb\native\target\release\bulb-native.exe --pid 1234
.\solutions\bulb\native\target\release\bulb-native.exe "C:\Music\track.wav"
```

Без аргументов — беззвучный циклический 12-секундный этюд (двойной щелчок по EXE); WAV (моно/стерео 44,1/48 кГц, до 10 минут) можно перетащить на EXE или передать аргументом, он анализируется локально и завершает работу через 1,5 с после конца. `--smoke` проверяет скрытое окно и масштабы 100/75/150/100%, `--bench` — только off-screen GPU-метки (не замер задержки дисплея; история в [GPU-RESULTS.md](GPU-RESULTS.md)). `--pid` включает loopback дерева процессов Windows; нет отката на захват endpoint или микрофона, при отсутствии пакетов более 40 мс анализ продолжается на нулях; завершение процесса завершает источник. Клавиши: F11 — полноэкранный режим текущего дисплея, Esc — выход, `+`/`=` и Numpad+ — масштаб +25 п. п. до 200%, `−` и Numpad− — −25 п. п. до 25%, `0` — 100%. Оконный хост показывает «Перелив», `Layer` поддерживает оба материала (Перелив и Ленту). Подробности, ограничения и `Layer`/`metadata` — в [native/README.md](native/README.md) и [RELEASE-0.2.md](RELEASE-0.2.md).

Упаковка Windows-комплекта — `package.ps1` из `solutions/bulb`; он только упаковывает и проверяет записи, ничего не собирая. Скрипт меняет каталог на `solutions/bulb` и ожидает готовые `solutions/bulb/target/release/bulb.dll` и `libbulb.dll.a` (локальный `target`, не корневой; при сборке из монорепо нужен `CARGO_TARGET_DIR=target`), отдельный `solutions/bulb/native/target/release/bulb-native.exe`, готовые `dist/` (в том числе `Bulb-Player.html`, `bulb.mjs`, `Bulb-View.html`, `Tracks.png`), а также `android/prebuilt/<abi>/libbulb.a` и `android/src/main/cpp/bulb.h` от `android.ps1`. Он генерирует `dist/THIRD-PARTY.txt` из метаданных `native/Cargo.toml` и создаёт `dist/Bulb-0.3.2.zip`; медиа и демо-ролики, `android/BUILD.bazel`, `android/test/` и готовый AAR в архив не входят. Если какого-либо из перечисленных файлов нет, упаковка падает; `dist/` и локальные `target/` должны быть подготовлены заранее.

## Ограничения текущей версии

* В C ABI 1 нет настройки `slope`: Android `Motion` и Windows-хост используют 9 по умолчанию; `Scene.slope` доступен Rust-хосту, `settings.slope` — Web.
* Проверены программный WebGL2 Chrome, C ABI и Windows-хост на конкретной машине; физический Android, реальный APK/обои, аппаратные 8K/16K, HDR, линейная композиция и пользовательское исследование остаются открытыми. Текущие ограничения и история замеров — в [RELEASE-0.3.md](RELEASE-0.3.md), [GPU-RESULTS.md](GPU-RESULTS.md), [AUDIO-RESULTS.md](AUDIO-RESULTS.md).
