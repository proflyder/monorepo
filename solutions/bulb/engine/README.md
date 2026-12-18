# Bulb engine · нативные обои

`bulb-engine` рисует обои Bulb без браузера: ядро `//solutions/bulb` напрямую, wgpu + winit, HUD растеризуется на CPU (cosmic-text + tiny-skia). Это фаза A замены `wallpaper/` (wasm + WebGL + DOM HUD): кроссплатформенное ядро и обычное окно. Окно под иконками рабочего стола, захват звука системы и экран блокировки — фаза B.

## Запуск

```bash
cargo run --release -p bulb-engine -- run
cargo run --release -p bulb-engine -- run --silent --width 1920 --height 1080
cargo run --release -p bulb-engine -- snapshot --out shot.png --width 1920 --height 1080
cargo run --release -p bulb-engine -- snapshot --out shot.png --hud-json ../tests/fixtures/hud-alerts.json --offline --no-clock
cargo run --release -p bulb-engine -- config-path
```

В окне: `Esc` — выход, `F11` — полный экран, `P` — пауза.

`snapshot` рендерит кадр без окна, с текущими данными HUD (один запрос `/v1/system/hud`), и пишет PNG. Время снимка видно в панели строкой `SNAP HH:MM:SS` под `SYNC`.

Bazel:

```bash
bazel build //solutions/bulb/engine:bulb-engine
bazel test //solutions/bulb/engine/...
bazel build //solutions/bulb/engine:bulb_engine_windows_check
```

## Конфигурация

Файл `bulb/engine.toml` в каталоге настроек ОС: `%APPDATA%` на Windows, `~/Library/Application Support` на macOS, `$XDG_CONFIG_HOME` или `~/.config` на Linux. Путь печатает `config-path`, другой файл задаёт `--config`. Неизвестные ключи — ошибка. Все секции необязательны.

```toml
[server]
url = "https://control.home.example"
token_file = "/path/to/hud.token"

[weather]
enabled = true
place = "Testgrad"

[hud]
corner = "tr"
scale = 100
opacity = 85

[clock]
corner = "auto"

[scene]
black_background = false
reflections = true

[render]
fps = 30
idle_fps = 10
idle_after_secs = 5

[audio]
source = "station"
station = "192.0.2.10"
```

`place` разбирается как в web-версии: `lat,lon` или название города. `url` — только https, http допустим для loopback. `token` можно задать прямо, но лучше `token_file`.

## Что совпадает с web-обоями

- Шейдеры, палитры и отражения ядра, геометрия сферы, spill, фон с «дыханием», виньетка, полоса волны.
- HUD HOME//GRID: теги, строки, полосы, статус, пульсация warning/critical, состояние «связь потеряна» через 65 с.
- Поведение #542: многоточие вместо переполнения, PENDING отдельно от DEGRADED, память и диск как `used/totalG`.
- Часы, дата, погода с почасовыми `HH:00` и прогнозом на 3 дня, зеркалирование угла.

Чего пока нет: названия трека и медиа-интеграции, glitch-анимации HUD, диагностического оверлея. От станции приходят признаки, а не полосы спектра, поэтому волна рисуется точками. Blur немного отличается от CSS, шрифты берутся из системы, spill рисуется в полном разрешении вместо половинного. Windows-сборка проверяется компиляцией библиотеки: линковка exe в Bazel упирается в import-библиотеку `windows-sys 0.52` (зависимость winit 0.30), которая не попадает в sandbox.

## Заметки к коду

- `feed.rs` — путь кадров признаков: 128 полос → `Spectrum` → 10 признаков, джиттер-буфер как в Android (prefill 8, предел 40), шаг ядра 100 Гц.
- `audio/` — `trait AudioSource` (`drain`, `status`). Есть `Silent` и `StationSource`: протокол `BM` v1 с порта 8929 (`/v1/motion`) или через relay `/v1/player/motion` с Bearer-токеном, переподключение через 2 с. Сюда же встанут WASAPI loopback и ScreenCaptureKit.
- `host/` — `trait DesktopHost` и `Signal{Pause, Occluded}`. Сейчас есть только `WindowedHost`. Хосты фазы B (окно за иконками на Windows, desktop-level окно на macOS) реализуют тот же трейт и передают окклюзию.
- `pacing.rs` — fps из конфига, `idle_fps` после `idle_after_secs` тишины, остановка шага при паузе или окклюзии. Источник звука при этом продолжает читаться.
- `hud/` — `data` (терпимый разбор JSON по секциям), `format` (порт `hud.js`), `layout` (блоки из CSS-правил, правый угол выравнивает строки вправо), `paint` (растр и glow по радиусам), `text` (стеки шрифтов как в Chrome).
- Рендер идёт в UNORM-формат, не sRGB, чтобы цвета совпадали с WebGL.
- `snapshot` прогревает сцену 600 шагами и читает кадр с выравниванием строки 256 байт.
