# Движок обоев и API обоев

`bulb-engine` — общий движок нативных обоев. Код разделён на три крейта:

| Крейт | Каталог | Что внутри |
|---|---|---|
| `wallpaper-engine` | `core/` | ядро, трейт `Wallpaper`, реестр, обои `shader` и пакеты обоев |
| `bulb-wallpaper` | `wallpapers/bulb/` | Bulb как обои; единственный, кто зависит от крейта `bulb` |
| `bulb-engine` | `.` | приложение: `main.rs`, заставка, `registry()` = ядро + Bulb, по умолчанию `bulb` |

Ядро собирается и тестируется без `bulb` (`bazel test //solutions/bulb/engine/core/...`).
Аудиопризнаки (`core/src/audio/features.rs`) — копия `bulb::spectrum` и
`bulb::audio::{band_edges, band_level}`; тест `engine_features_match_bulb_spectrum`
в `bulb-wallpaper` следит, чтобы они совпадали побитно.

## Ядро

Ядро не знает, что рисуют обои. Оно отвечает за:

- хостинг на рабочем столе: окно под иконками на Windows (WorkerW/Progman),
  уровень рабочего стола на macOS, по окну и `View` на монитор, смешанный
  DPI, пересборка после сна, смены мониторов и перезапуска Explorer
  (`host/`);
- экран блокировки: политика PersonalizationCSP или `SetImageFileAsync` на
  Windows, картинка рабочего стола на macOS (`lockscreen.rs`, `pictures.rs`,
  `host/mac_pictures.rs`); заставку macOS `Bulb.saver` (`saver.rs`);
- цикл рендера и темп кадров на wgpu (`engine.rs`, `pacing.rs`): шаг
  симуляции 100 Гц (`feed::Clock`), fps и `idle_fps`, пауза и окклюзия;
- звук: WASAPI loopback, ScreenCaptureKit, поток станции и `Auto`
  (`audio/`), джиттер-буфер и сглаженная волна (`feed.rs`), общий сигнал
  `Signal`;
- now playing: GSMTC, Spotify/Music, станция (`media.rs`, `media/`);
- погода и место (`geo.rs`, `fetch.rs`), часы и время (`time.rs`);
- HUD: разметка и растр текста (`hud/`), слой панелей поверх обоев
  (`render::PanelLayer`);
- конфиг, лог, установка и удаление, самообновление с проверкой Sigstore
  (`config.rs`, `logfile.rs`, `install.rs`, `update.rs`, `attest.rs`).

## Трейт `Wallpaper`

```rust
pub trait Wallpaper {
    fn name(&self) -> &str;
    fn step(&mut self, controls: Option<[f32; CONTROLS]>, signal: &Signal);
    fn set_track(&mut self, key: &str, energetic: bool) {}
    fn accent(&self) -> [f32; 3] { DEFAULT_ACCENT }
    fn attach(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat)
        -> anyhow::Result<usize>;
    fn detach(&mut self, slot: usize);
    fn resize(&mut self, slot: usize, viewport: Viewport) {}
    fn encode(&mut self, slot: usize, queue: &wgpu::Queue,
              encoder: &mut wgpu::CommandEncoder, frame: &FrameContext) {}
    fn render(&mut self, slot: usize, queue: &wgpu::Queue,
              pass: &mut wgpu::RenderPass<'_>, frame: &FrameContext);
}
```

Жизненный цикл:

1. `Registry::build(name, &config)` создаёт обои при старте `Engine` для
   каждого имени из `[wallpaper]`. Каждые обои читают свою секцию конфига.
2. `attach` вызывается на каждый экран (окно, view заставки, offscreen-кадр
   снимка) с девайсом и форматом цели и возвращает номер слота; GPU-ресурсы
   обои держат по слотам. `detach` их освобождает. Ошибка `attach` пишется в
   лог, и экран получает обои по умолчанию из реестра.
3. `step` — фиксированный шаг 10 мс. `controls` — 10 признаков кадра звука
   (`None` — пропуск, буфер пуст), `signal` — общий сигнал после шага.
   Снимки прогревают обои 600 шагами через тот же `step`.
4. `resize` — перед первым кадром слота и при смене размера или DPI.
5. `encode` — каждый кадр до общего render pass: здесь обои рисуют в свои
   offscreen-цели (так работают проходы пакетов). По умолчанию пусто.
   `render` — каждый кадр. Ядро открывает render pass с очисткой в чёрный,
   обои рисуют в него, затем ядро рисует панели HUD, часов и трека в тот же
   pass (раз в 0.25 с pass делится на два, чтобы прочитать яркость фона под
   панелями). Тот же путь даёт снимки для экрана блокировки и кадры заставки.
6. `accent` — цвет акцента обоев: его видят шейдеры пакетов (`accent` в
   uniform). HUD его не использует, у HUD своя палитра (`hud.palette`).
7. `set_track` — смена трека (ключ трека и признак «энергичный»).

`FrameContext`: `viewport` (пиксели и DPR), `now` (монотонное время в
секундах), `scene_time` (время симуляции с дробью текущего шага),
`signal`, `progress` (доля проигранного трека или `None`).

`Signal`: `bands` — 64 сглаженные полосы 0…1 (та же волна, что рисует
Bulb), `level`, `low` (полосы 0–7), `mid` (8–31), `high` (32–63), `beat`
(1 на всплеске низов выше скользящего среднего, дальше затухает ×0,9 за
шаг), `live` — пришли ли признаки на этом шаге.

Встроенные обои живут в процессе и пишутся на Rust, пакеты — только WGSL и данные. Скриптов нет: всё, что нужно
обоям, приходит через `FrameContext`, а платформенный код остаётся в ядре.

## Реестр и конфиг

```toml
[wallpaper]
name = "bulb"
dir = "/path/to/wallpapers"

[wallpaper.screens]
"DELL U2720Q" = "shader"
"LG HDR 4K" = "aurora"
"Built-in Retina Display" = "/path/to/echo"

[shader]
file = "/path/to/wallpaper.wgsl"
```

`name` — обои по умолчанию (пусто — по умолчанию реестра, в приложении
`bulb`), `screens` — обои для монитора по имени winit (`MonitorHandle::name`,
в логе при пересборке). Значение — имя из реестра (`bulb`, `shader`), имя
пакета в каталоге `dir` или путь к каталогу пакета (абсолютный или со `/`).
`dir` по умолчанию — `wallpapers/` рядом с `engine.toml`
(`%APPDATA%\bulb\wallpapers`, `~/Library/Application Support/bulb/wallpapers`).
Обои, выбранные хотя бы для одного экрана, создаются один раз и делят
симуляцию между экранами.

Секции конфига, которых нет в ядре, принадлежат обоям: запись реестра
объявляет свою секцию и её тип (`Entry::with_section::<T>("scene")`), а
`Registry::load` отклоняет неизвестную секцию или неверное поле в ней, как
раньше. Секция Bulb — `[scene]`, шейдерных обоев — `[shader]`.

Новые встроенные обои: крейт с `Entry::new(name, build)`, регистрация в
`registry()` приложения (`src/lib.rs`).

## Шейдерные обои

Фрагментный шейдер WGSL с точкой входа `fs_main`. Ядро добавляет перед ним
пролог (`src/wallpaper/shader/prelude.wgsl`) с полноэкранным треугольником,
uniform `wallpaper` и функцией `band(i)`:

```wgsl
struct Wallpaper {
    resolution: vec2f,
    time: f32,
    dpr: f32,
    levels: vec4f,
    pulse: vec4f,
    accent: vec4f,
    bands: array<vec4f, 16>,
}
```

`levels` = `level, low, mid, high`; `pulse` = `beat, live, progress
(-1 без трека), scene_time`; `accent` — цвет акцента обоев. Пример:

```wgsl
@fragment
fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let uv = pos.xy / wallpaper.resolution;
    return vec4f(uv * (0.5 + wallpaper.levels.y), wallpaper.pulse.x, 1.);
}
```

Без `file` используются встроенные обои `default.wgsl`. Если файл не
читается или шейдер не проходит валидацию wgpu, в лог пишется ошибка и
рисуются встроенные обои. Файл читается при старте; после правки
перезапустите движок.

## Пакеты обоев

Пакет — каталог с `wallpaper.toml`, WGSL-шейдерами и картинками. Движок
читает его при запуске без пересборки. Примеры — `wallpapers/packages/aurora`
(один проход, параметры, процедурный шум) и `wallpapers/packages/echo`
(след через feedback-цель в половинном разрешении).

```toml
name = "Echo"
accent = [1.0, 0.45, 0.2]

[params]
decay = 0.94
drift = [0.0, -0.0015]

[[texture]]
name = "grain"
noise = 64
seed = 3

[[texture]]
name = "photo"
image = "photo.png"

[[target]]
name = "trail"
scale = 0.5
feedback = true
format = "rgba16float"

[[pass]]
shader = "trail.wgsl"
target = "trail"
inputs = ["trail", "grain"]

[[pass]]
shader = "screen.wgsl"
inputs = ["trail"]
```

- `name` — имя для лога, `accent` — цвет акцента обоев для шейдера (по умолчанию общий).
- `params` — число или массив из 2–4 чисел. Шейдер видит их как поля
  `params.<имя>` типа `f32`, `vec2f`, `vec3f` или `vec4f`.
- `texture` — PNG внутри пакета (`image`, до 4096 по стороне) или
  детерминированный шум RGBA (`noise` — сторона до 1024, `seed`).
- `target` — offscreen-цель; `scale` в (0, 1] от размера экрана, `format`
  `rgba16float` (по умолчанию) или `rgba8unorm`. `feedback = true` даёт
  две текстуры, которые меняются каждый кадр: проход видит прошлый кадр
  цели, пока в этом кадре её ещё никто не записал, а после записи —
  текущий. Без `feedback` цель читается только после прохода, который её
  пишет. Новые цели заполнены нулями.
- `pass` — проходы по порядку, до 8. Каждый, кроме последнего, пишет в
  `target`; последний рисует на экран под панелями HUD. `inputs` — до 8
  текстур и целей.

Каждый шейдер получает пролог из `prelude.wgsl` (uniform `wallpaper`, `band(i)`,
вершинный шейдер) и сгенерированные объявления:

| Привязка | Имя | Что |
|---|---|---|
| 0 | `wallpaper` | время, разрешение экрана, `Signal`, акцент, прогресс трека |
| 1 | `params` | параметры манифеста |
| 2 | `canvas` | `vec4f(ширина, высота, 1/ширина, 1/высота)` цели прохода |
| 3, 4 | `clamp_sampler`, `repeat_sampler` | линейные сэмплеры |
| 5… | имена из `inputs` | `texture_2d<f32>` |

`canvas_uv(pos)` переводит `@builtin(position)` в UV цели прохода. Шейдер
задаёт `@fragment fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f`.
Звук приходит в каждый проход через `wallpaper` и `band(i)`.

Проверка при загрузке: манифест без лишних полей, имена — идентификаторы
WGSL и не заняты прологом, пути только внутри пакета, граф проходов
корректен, каждый шейдер проходит парсер и валидатор naga. Любая ошибка
пишется в лог, и экран получает обои по умолчанию; движок не падает.
Если GPU всё-таки отказался собрать конвейер, срабатывает тот же откат через
ошибку `attach`.

Горячая перезагрузка: раз в секунду (100 шагов) движок сравнивает размер и
время изменения файлов пакета (до двух уровней вложенности). Изменился
файл — пакет читается заново, ресурсы на GPU пересобираются перед следующим
кадром. Если новая версия не проходит проверку, остаётся прежняя, ошибка
пишется в лог.

Тесты — `core/tests/packages.rs` (`//solutions/bulb/engine/core:package_test`):
детерминированные снимки обоих примеров, откат сломанных пакетов,
накопление следа через feedback за 90 кадров и перезагрузка. Без GPU
тесты со снимками пропускаются, как `snapshot_test`.

## Имена и миграция

Имена установки не меняются: крейт и бинарник `bulb-engine`, каталог
`solutions/bulb/engine`, задачи `Bulb\Wallpaper` и `Bulb\LockScreen`,
`%LOCALAPPDATA%\Programs\Bulb`, `%APPDATA%\bulb\engine.toml`,
`/Applications/Bulb.app`, LaunchAgent `home.bulb.engine`, `Bulb.saver`,
`~/Library/Application Support/bulb`. Самообновление ищет
`ghcr.io/proflyder/bulb-engine-windows` и файл `bulb-engine.exe` по имени
субъекта в provenance; TCC на macOS привязан к идентификатору
`home.bulb.engine`; logon provider проверяет свою DLL через
`bulb-engine verify-release`. Переименование любого из них потребовало бы
двухфазного релиза со старым и новым именем одновременно, а ошибка в нём
оставила бы установленные машины без обновлений. Нейтральное имя для
будущего переименования — `backdrop` (`solutions/backdrop`, бинарник
`backdrop`, `home.backdrop.engine`); сейчас меняется только структура кода. Ядро хранит эти имена
(`config::APP_DIR`, `install::AGENT_LABEL`, `update::ENGINE_IMAGE`), потому
что оно и ставит, и обновляет приложение.
Старый `engine.toml` без секции `[wallpaper]` даёт Bulb, как раньше.
