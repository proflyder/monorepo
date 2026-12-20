# Движок обоев и API обоев

`bulb-engine` — общий движок нативных обоев. Ядро даёт платформенные
сервисы, а картинку рисуют обои, реализующие трейт `Wallpaper`
(`src/wallpaper/mod.rs`). Bulb — одни из обоев (`src/wallpaper/bulb/`),
второй встроенный тип — шейдерные обои на WGSL (`src/wallpaper/shader/`).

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
    fn name(&self) -> &'static str;
    fn step(&mut self, controls: Option<[f32; CONTROLS]>, signal: &Signal);
    fn set_track(&mut self, key: &str, energetic: bool) {}
    fn accent(&self) -> [f32; 3] { DEFAULT_ACCENT }
    fn attach(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> usize;
    fn detach(&mut self, slot: usize);
    fn resize(&mut self, slot: usize, viewport: Viewport) {}
    fn render(&mut self, slot: usize, queue: &wgpu::Queue,
              pass: &mut wgpu::RenderPass<'_>, frame: &FrameContext);
}
```

Жизненный цикл:

1. `wallpaper::build(name, &config)` создаёт обои при старте `Engine` для
   каждого имени из `[wallpaper]`. Каждые обои читают свою секцию конфига.
2. `attach` вызывается на каждый экран (окно, view заставки, offscreen-кадр
   снимка) с девайсом и форматом цели и возвращает номер слота; GPU-ресурсы
   обои держат по слотам. `detach` их освобождает.
3. `step` — фиксированный шаг 10 мс. `controls` — 10 признаков кадра звука
   (`None` — пропуск, буфер пуст), `signal` — общий сигнал после шага.
   Снимки прогревают обои 600 шагами через тот же `step`.
4. `resize` — перед первым кадром слота и при смене размера или DPI.
5. `render` — каждый кадр. Ядро открывает render pass с очисткой в чёрный,
   обои рисуют в него, затем ядро рисует панели HUD, часов и трека в тот же
   pass. Тот же путь даёт снимки для экрана блокировки и кадры заставки.
6. `accent` — цвет акцента HUD; ядро квантует его до 8 бит и обновляет раз
   в 2 с.
7. `set_track` — смена трека (ключ трека и признак «энергичный»).

`FrameContext`: `viewport` (пиксели и DPR), `now` (монотонное время в
секундах), `scene_time` (время симуляции с дробью текущего шага),
`signal`, `progress` (доля проигранного трека или `None`).

`Signal`: `bands` — 64 сглаженные полосы 0…1 (та же волна, что рисует
Bulb), `level`, `low` (полосы 0–7), `mid` (8–31), `high` (32–63), `beat`
(1 на всплеске низов выше скользящего среднего, дальше затухает ×0,9 за
шаг), `live` — пришли ли признаки на этом шаге.

Обои живут в процессе и пишутся на Rust. Скриптов нет: всё, что нужно
обоям, приходит через `FrameContext`, а платформенный код остаётся в ядре.

## Реестр и конфиг

```toml
[wallpaper]
name = "bulb"

[wallpaper.screens]
"DELL U2720Q" = "shader"

[shader]
file = "/path/to/wallpaper.wgsl"
```

`name` — обои по умолчанию, `screens` — обои для монитора по имени winit
(`MonitorHandle::name`, в логе при пересборке). Неизвестное имя — ошибка
загрузки конфига. Обои, которые выбраны хотя бы для одного экрана, создаются
один раз и делят симуляцию между экранами. Секция Bulb — `[scene]`
(как раньше), секция шейдерных обоев — `[shader]`.

Новые обои: модуль в `src/wallpaper/<name>/`, константа имени и ветка в
`wallpaper::build`, имя в `NAMES`, своя секция в `Config`.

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
(-1 без трека), scene_time`; `accent` — цвет акцента HUD. Пример:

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
`backdrop`, `home.backdrop.engine`); сейчас меняется только структура кода.
Старый `engine.toml` без секции `[wallpaper]` даёт Bulb, как раньше.
