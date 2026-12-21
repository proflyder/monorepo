# Bulb engine · нативные обои

`bulb-engine` — движок нативных обоев: ядро даёт платформенные сервисы (окно под иконками, экран блокировки, заставка, звук, now playing, погода, часы, HUD, самообновление), а картинку рисуют обои через трейт `Wallpaper`. Встроены `bulb` (по умолчанию) и `shader` (свой WGSL-шейдер). Устройство ядра, API обоев и решение по именам — [docs/WALLPAPERS.md](docs/WALLPAPERS.md).

Обои Bulb рисуются без браузера: ядро `//solutions/bulb` напрямую, wgpu + winit, HUD растеризуется на CPU (cosmic-text + tiny-skia). Заменяет `wallpaper/` (wasm + WebGL + DOM HUD) и Wallpaper Engine: на Windows окно встаёт под иконки рабочего стола, на macOS — на уровень рабочего стола. Звук берётся из системы, когда что-то играет, иначе со станции. На Windows по расписанию обновляется картинка экрана блокировки, на macOS — картинка рабочего стола, которую показывает экран блокировки; там же есть заставка `Bulb.saver`.

## Запуск

```bash
cargo run --release -p bulb-engine -- run
cargo run --release -p bulb-engine -- run --silent --width 1920 --height 1080
cargo run --release -p bulb-engine -- snapshot --out shot.png --width 1920 --height 1080
cargo run --release -p bulb-engine -- snapshot --out shot.png --hud-json core/testdata/hud-alerts.json --offline --no-clock
cargo run --release -p bulb-engine -- config-path
cargo run --release -p bulb-engine -- run --wallpaper
cargo run --release -p bulb-engine -- lockscreen --once --out lock.png
```

В окне: `Esc` — выход, `F11` — полный экран, `P` — пауза.

`snapshot` рендерит кадр без окна, с текущими данными HUD (один запрос `/v1/system/hud`), и пишет PNG. Время снимка видно в панели строкой `SNAP HH:MM:SS` под `SYNC`.

Bazel:

```bash
bazel build //solutions/bulb/engine:bulb-engine
bazel test //solutions/bulb/engine/...
bazel build -c opt --platforms=//platform/bazel/windows:x86_64_windows //solutions/bulb/engine:bulb-engine
bazel build -c opt //solutions/bulb/engine:Bulb.app
bazel build -c opt //solutions/bulb/engine:Bulb.saver
./check-platforms.sh
./build-windows.sh
```

`check-platforms.sh` гоняет rustfmt и clippy под Windows-платформой Bazel и `cargo clippy --target aarch64-apple-darwin` с zig из Bazel как C-компилятором (нужен для `ring`), поэтому macOS-код проверяется и на Linux. `build-windows.sh` кладёт `out/bulb-engine.exe` и `out/SHA256SUMS`.

## Установка на Windows

Сборка выходит из CI как native-юнит `bulb-engine-windows`: OCI-артефакт `ghcr.io/<owner>/bulb-engine-windows:<version>` (и `sha-<commit12>`) с `bulb-engine.exe`, `SHA256SUMS` и provenance-аттестацией. Скачать: `oras pull ghcr.io/<owner>/bulb-engine-windows:<version>`, проверить `SHA256SUMS`.

1. Закрыть Wallpaper Engine (или убрать его из автозапуска), чтобы два движка не рисовали фон одновременно.
2. Под своим пользователем: `bulb-engine.exe install`. Команда копирует exe в `%LOCALAPPDATA%\Programs\Bulb`, создаёт `%APPDATA%\bulb\engine.toml` из настроек обоев Bulb в `config.json` Wallpaper Engine (адрес сервера, токен в `hud.token`, город; файл WE только читается, существующий `engine.toml` не трогается) и регистрирует в Планировщике две задачи: `Bulb\Wallpaper` (при входе, interactive, highest available, перезапуск при сбое) и `Bulb\LockScreen` (при входе и дальше каждые `lockscreen.minutes`). `--no-lockscreen` пропускает вторую задачу. Повторный `install` поверх работающей копии завершает обе задачи, ждёт выхода процессов установленного exe до 5 с, затем завершает их принудительно, заменяет файл (до 10 попыток rename) и снова запускает `Bulb\Wallpaper`.
3. Один раз от администратора, для экрана блокировки: `bulb-engine.exe lockscreen-setup`. Создаёт `C:\ProgramData\Bulb`, даёт группе «Пользователи» право записи в папку и право `QueryValues,SetValue` на ключ `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PersonalizationCSP`, пишет в него `LockScreenImagePath`, `LockScreenImageUrl` и `LockScreenImageStatus` = 1. Это работает на Pro без Enterprise. Без шага 3 задача ставит картинку пользовательским API `LockScreen.SetImageFileAsync` из `%LOCALAPPDATA%\Bulb` (админ не нужен; ломается, если политика запрещает менять экран блокировки, и не действует, пока задана политика CSP).
4. Ошибки видны в терминале (команды CLI подключаются к консоли родителя) и в `%LOCALAPPDATA%\Bulb\bulb-engine.log`. exe собран как GUI-приложение, поэтому `cmd` не ждёт его завершения и `%ERRORLEVEL%` остаётся 0; код выхода видно через `start /wait bulb-engine.exe install` и `echo %ERRORLEVEL%` или `(Start-Process bulb-engine.exe install -Wait -PassThru).ExitCode`.
5. `bulb-engine.exe uninstall` снимает обе задачи и удаляет копию exe. Конфиг остаётся. Политику HKLM снимает `bulb-engine.exe lockscreen-setup --remove` от администратора.

## Установка на macOS

1. `bazel build -c opt //solutions/bulb/engine:Bulb.app`, скопировать `bazel-bin/solutions/bulb/engine/Bulb.app` в `/Applications`. Бандл подписывает `macos/sign.sh` (см. «Подпись на macOS» ниже), `LSUIElement`: без Dock и меню. Проверка: `codesign -dv /Applications/Bulb.app` и `codesign -d -r- /Applications/Bulb.app`. Запуск `Bulb.app` без аргументов (Finder, Spotlight, перезапуск после окна разрешений) окно не открывает: если агент установлен, делает `launchctl kickstart gui/<uid>/home.bulb.engine` и выходит, иначе пишет в лог команду `install`.
2. `/Applications/Bulb.app/Contents/MacOS/bulb-engine install` пишет `~/Library/LaunchAgents/home.bulb.engine.plist` (запуск при входе, перезапуск при сбое, stderr в `~/Library/Logs/bulb-engine.stderr.log`) и загружает его через `launchctl bootstrap gui/<uid>`.
3. Процесс агента (`run --wallpaper`) запрашивает «Запись экрана и системного звука» (`CGRequestScreenCaptureAccess`) один раз на установленный бинарник: SHA-256 исполняемого файла пишется в `~/Library/Application Support/bulb/screen-capture-requested`, и пока он совпадает, повторного окна нет. Обычный `run`, запуск без аргументов и заставка не спрашивают никогда. Спросить заново — `bulb-engine request-permissions`. Дальше Bulb появляется в «Конфиденциальность и безопасность». Перезапуск после разрешения не нужен: каждые 10 с Bulb проверяет доступ запросом `SCShareableContent` (`getShareableContentWithCompletionHandler`) и сам включает захват, как только запрос вернул контент. `CGPreflightScreenCaptureAccess` для этого не годится: на macOS 15+ ответ кэшируется на процесс и для процесса из LaunchAgent оставался `false` при включённом Bulb в «Запись экрана и системного звука», поэтому захват не стартовал никогда. Preflight остался только для решения, показывать ли окно запроса. Ошибка ScreenCaptureKit пишется в лог с доменом и кодом (например `com.apple.ScreenCaptureKit.SCStreamErrorDomain -3801`) один раз на каждое изменение результата (`permission::ChangeLog`). Отдельный список «Только запись системного звука» (`kTCCServiceAudioCapture`) относится к Core Audio process tap, а не к ScreenCaptureKit, поэтому `SCStream` с `capturesAudio` по-прежнему требует «Запись экрана и системного звука». Пока доступа нет, звук идёт со станции (`source = "auto"`) или его нет (`source = "system"`). Доступ к локальной сети macOS спрашивает при первом подключении к серверу; без `NSLocalNetworkUsageDescription` в `Info.plist` соединения молча падали с «No route to host».
4. `install` копирует `Bulb.app/Contents/Resources/Bulb.saver` в `~/Library/Screen Savers` (через `ditto`, подпись сохраняется). Заставку выбирают в «Заставка» в настройках.
5. `bulb-engine uninstall` выгружает и удаляет агент, удаляет `~/Library/Screen Savers/Bulb.saver` и возвращает исходные картинки рабочего стола (см. ниже), затем удаляет `~/Library/Application Support/bulb/lockscreen/`.

### Подпись на macOS

Без сертификата `Bulb.app` и `Bulb.saver` подписаны ad-hoc с designated requirement `identifier "home.bulb.engine"`. На практике TCC после переустановки такой сборки разрешение «Запись экрана и системного звука» не сохраняет: у ad-hoc подписи нет стабильного сертификата, и системный звук после переустановки не включается, пока разрешение не выдать заново. Стабильная подпись — локальный самоподписанный сертификат для подписи кода в связке ключей login.

Один раз на Mac:

1. «Связка ключей» → «Ассистент сертификации» → «Создать сертификат»: имя `Bulb Local Code Signing`, тип удостоверения «Самоподписанный корневой», тип сертификата «Подпись кода». Ключ остаётся в связке login.
2. В свойствах сертификата → «Доверие» → «Подпись кода»: «Всегда доверять». Проверка: `security find-identity -v -p codesigning` показывает `"Bulb Local Code Signing"` без `CSSMERR_`.
3. Пересобрать: `bazel build -c opt //solutions/bulb/engine:Bulb.app`. Если бандл уже был в кэше Bazel с ad-hoc подписью, добавить `--action_env=BULB_SIGN_IDENTITY="Bulb Local Code Signing"` (другое имя сертификата задаётся той же переменной), это меняет ключ кэша.
4. Скопировать бандл и запустить `install`, выдать разрешение последний раз. При первом использовании ключа `codesign` спросит доступ к связке: «Разрешать всегда».

Как работает: `macos/sign.sh` ищет удостоверение `$BULB_SIGN_IDENTITY` (по умолчанию `Bulb Local Code Signing`) в `security find-identity -v -p codesigning`. Если оно есть, подписывает им с `--identifier home.bulb.engine` (`home.bulb.saver` для заставки), и designated requirement по умолчанию — `identifier "home.bulb.engine" and certificate leaf = H"<sha1 сертификата>"`. Он не меняется между сборками, пока тот же сертификат, поэтому TCC сохраняет разрешение. Если удостоверения нет, остаётся ad-hoc. `bulb-engine install` проверяет подпись бандла, из которого запущен: если она ad-hoc, а удостоверение есть, переподписывает `Bulb.saver` и `Bulb.app` на месте; если удостоверения нет, пишет предупреждение в лог. Удалить или пересоздать сертификат — значит снова выдать разрешение один раз.

### Экран блокировки на macOS

На macOS 14+ экран блокировки показывает картинку рабочего стола главного дисплея. Окно обоев закрывает рабочий стол, поэтому сама картинка свободна. Процесс обоев (`run --wallpaper`) при `lockscreen.enabled = true` раз в `lockscreen.minutes` минут рендерит кадр как `snapshot --no-clock` (погода остаётся, часы рисует macOS) для каждого экрана в пикселях его текущего режима (`CGDisplayModeGetPixelWidth/Height`, HUD в масштабе `backingScaleFactor`) и ставит его через `NSWorkspace setDesktopImageURL:forScreen:options:`. Внеочередной кадр — перед сном (`NSWorkspaceWillSleepNotification`, `NSWorkspaceScreensDidSleepNotification`) и при блокировке (`com.apple.screenIsLocked`), не чаще раза в 30 с.

Файлы — `~/Library/Application Support/bulb/lockscreen/screen-<display id>-<unix>.png`, каждый раз новое имя (macOS кэширует по URL), на экран хранятся два последних. Перед первой заменой исходная картинка каждого экрана записывается в `originals.json` рядом; `uninstall` возвращает её на экраны, где стоит наша картинка. Экран, где пользователь сменил картинку сам, не трогается; экрану, которого не было при записи (сменился display id), достаётся первая записанная картинка. Опции масштабирования исходной картинки не сохраняются: при возврате берутся опции по умолчанию.

Что известно про кэш экрана блокировки (macOS 27.3, проверено только чтением, картинки этого Mac не менялись):

- В сеансе пользователя экран блокировки рисует WallpaperAgent по `~/Library/Application Support/com.apple.wallpaper/Store/Index.plist`. Там рабочий стол и экран блокировки связаны (`Linked`), отдельного кэша для блокировки нет, поэтому отдельный шаг обновления не нужен: после `setDesktopImageURL` новая картинка должна появиться при следующей блокировке.
- `/Library/Caches/Desktop Pictures/<UUID пользователя>/` (группа `_securityagent`) — кэш окна входа до загрузки сеанса (после перезагрузки, FileVault). Каталог этого пользователя пуст; когда система его заполняет, не проверено. Bulb его не трогает, поэтому после перезагрузки окно входа может показывать старую картинку.
- Если в настройках выбрана отдельная заставка или обои с режимом «Показывать как заставку», экран блокировки может показывать их, а не картинку рабочего стола.

### Заставка Bulb.saver

`Bulb.saver` — бандл с `ScreenSaverView`-подклассом `BulbSaverView`, исполняемый файл — `cdylib` (`//solutions/bulb/engine:bulb_saver`) с тем же движком. Рендер идёт через wgpu/Metal прямо в view заставки (`create_surface_unsafe` с `AppKitWindowHandle`): Metal в `.saver` работает, путь снимков с низким fps не понадобился. Показываются шар, HUD, погода, часы и трек; звук и трек — со станции, как в обоях (`audio.station` или relay сервера, `media.enabled`). Системный звук (ScreenCaptureKit) и Spotify/Music в заставке не используются: эти разрешения выдаются приложению, а заставку запускает системный `legacyScreenSaver`. Конфиг — `engine.toml` из настоящего домашнего каталога (`getpwuid`), потому что `HOME` в песочнице `legacyScreenSaver` указывает в его контейнер; лог пишется в `Library/Logs/bulb-engine.log` этого контейнера.

Особенности `legacyScreenSaver` на macOS 14+ и что с ними сделано:

- Создаёт по view на экран, иногда лишние. Все view делят один `Engine` и один GPU-девайс, у каждой свой `ViewId` и surface; ресурсы создаются на `startAnimation`, освобождаются на `stopAnimation`/`dealloc`, движок закрывается вместе с последней view.
- `stopAnimation` после выхода из заставки не приходит, процесс продолжает жить и звать `animateOneFrame`. Bulb слушает `com.apple.screensaver.willstop`: если живых preview-view нет, процесс завершается (`exit(0)`, `legacyScreenSaver` перезапустит его при следующем запуске заставки), иначе освобождаются только полноэкранные view.
- `animationTimeInterval` = `1 / render.fps`. `hasConfigureSheet` — нет, настройки только в `engine.toml`.

## Самообновление

Запущенный на Windows `bulb-engine run --wallpaper` раз в `update.hours`
часов (по умолчанию 6, первая проверка через 2 минуты после старта)
спрашивает GHCR `ghcr.io/proflyder/bulb-engine-windows`: берёт наибольший тег
`X.Y.Z`, скачивает `SHA256SUMS` и `bulb-engine.exe`, сверяет sha256 каждого
blob с манифестом и exe с `SHA256SUMS`, кладёт рядом `bulb-engine.exe.new`,
переименовывает текущий в `.old`, новый на его место и пишет
`bulb-engine.exe.release.json` (`version`, `sha256`). Раз в минуту процесс
сравнивает размер и время изменения своего exe с теми, что были при старте, и
при отличии запускает себя заново с теми же аргументами и выходит. Версию
ниже записанной в `release.json` он не ставит.

Испытательный срок: после замены рядом лежит `bulb-engine.exe.probation.json`
(новая версия, прежняя запись `release.json`, счётчик стартов), `.old` не
удаляется. Каждый старт увеличивает счётчик; если новый exe проработал 10 минут,
файл испытания и `.old` удаляются. Если счётчик превысил 3 (exe падает на старте
и его перезапускают), движок возвращает `.old` на место, восстанавливает прежний
`release.json`, записывает версию в `bulb-engine.exe.rejected.json` и
перезапускается; отклонённую версию он больше не ставит, следующую — ставит.

Автообновление работает, только если запущенный exe совпадает по sha256 с
`release.json`. Без записи или при несовпадении (ручная или dev-сборка) цикл
обновления выключен и пишет это в лог; `bulb-engine update` выполняет его
вручную и создаёт запись.

Вручную: `bulb-engine update` (проверка, загрузка, замена; запущенный
движок перезапустится сам в течение минуты).

### Проверка provenance

Перед заменой exe и перед staging DLL каждый файл проходит
`attest::verify_provenance`; то же делает `bulb-engine verify-release <file>
--name <artifact>` (код выхода 0 — файл принят). Бандлы берутся из
`api.github.com/repos/proflyder/monorepo/attestations/sha256:<hash>`, файл
принимается, если хотя бы один бандл проходит всё:

1. Sigstore-проверка `sigstore-verify` против public-good trusted root,
   встроенного в крейт (`=0.18.0`): цепочка Fulcio, SCT, запись Rekor
   (inclusion proof и SET), время сертификата по integrated time/RFC 3161,
   DSSE-подпись над payload, привязка subject digest к sha256 файла;
2. SAN сертификата — `https://github.com/proflyder/monorepo/.github/workflows/_native-publish.yml@refs/heads/develop`,
   issuer — `https://token.actions.githubusercontent.com`. В SAN GitHub пишет
   `job_workflow_ref`, то есть reusable workflow, который подписывает, а не
   вызвавший его `deploy-home.yml`/`deploy-services.yml`;
3. расширения Fulcio: Build Config URI — `deploy-home.yml` или
   `deploy-services.yml` `@refs/heads/develop`, Source Repository URI — этот
   репозиторий, Source Repository Ref — `refs/heads/develop`;
4. подписанный statement — SLSA v1, subject с именем артефакта и его sha256,
   `workflow` `deploy-home.yml`/`deploy-services.yml` в `refs/heads/develop`.

Крипто-провайдер — свой на `ring` (`RingProvider`), без aws-lc: так
кросс-сборка под Windows через zig не тянет C/asm-зависимости. Prehashed
подписи он не проверяет: DSSE, Rekor и цепочка X.509 подписаны над сырыми
данными. Ротация ключей Fulcio/Rekor — обновление `sigstore-verify` с новым
trusted root. Тест-фикстура `testdata/attestation-bulb-engine-0.1.63.json` —
ответ API для реального релиза; тесты проверяют подмену payload, подписи,
digest, имени, SAN и Build Config URI.

```toml
[update]
enabled = true
hours = 6
logon_provider = false
```

`logon_provider = true` (только на машине с logon provider): тот же цикл
скачивает и проверяет `HomeKompLogon.dll` из
`ghcr.io/proflyder/windows-logon-provider` и, если он отличается от
`C:\Program Files\Home\KompLogon\HomeKompLogon.dll`, кладёт его в
`C:\ProgramData\Home\KompLogon\staged` со `staged.json`. Горячей замены
DLL нет: её держит LogonUI. Ставит её задача `HomeKompLogonApplyStaged`
(SYSTEM, при загрузке) — см. README logon provider. macOS-сборка движка в
GHCR не публикуется и не обновляется сама.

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
palette = "orb"
adaptive = true

[clock]
corner = "auto"

[wallpaper]
name = "bulb"

[wallpaper.screens]
"DELL U2720Q" = "shader"

[scene]
black_background = false
reflections = true

[shader]
file = "/path/to/wallpaper.wgsl"

[render]
fps = 30
idle_fps = 10
idle_after_secs = 5

[audio]
source = "auto"
station = "192.0.2.10"

[media]
enabled = true

[lockscreen]
enabled = true
minutes = 5
```

`wallpaper.name` — обои по умолчанию (`bulb`, `shader`, имя пакета из `wallpaper.dir` или путь к пакету), `wallpaper.screens` — обои для монитора по имени (имена пишутся в лог строкой `wallpaper on N screen(s) [...]`). `[scene]` — настройки Bulb, `[shader]` — файл фрагментного шейдера для `shader` (без него встроенный). Пакеты обоев, крейты ядра и Bulb — [docs/WALLPAPERS.md](docs/WALLPAPERS.md).

`hud.palette` — схема цветов HUD и колонки часов: `orb` (по умолчанию, акцент в оттенке сферы), `lilac` (акцент в оттенке фона) или `dual` (подписи сиреневые, графика в оттенке сферы). `hud.adaptive = false` отключает подстройку светлоты под фон и оставляет статичную палитру.

`audio.source`: `auto` (по умолчанию) берёт звук системы, пока он не замолчал по-настоящему (RMS сырого захвата за 1 с ниже −62 dBFS), и станцию в остальное время; `system`, `station`, `silent` — один источник. `lockscreen.path` задаёт свой файл вместо выбранного автоматически (только Windows; на macOS картинки всегда в `bulb/lockscreen/`).

`place` разбирается как в web-версии: `lat,lon` или название города. Если `place` пуст, место определяется само: Windows.Devices.Geolocation или CoreLocation, если доступ к геопозиции уже разрешён, иначе по IP (`ipwho.is`, запасной `ipapi.co`, без ключа). Координаты округляются до 0,01°, кэшируются на сутки в `location.json` рядом с конфигом и в лог не пишутся.

Лог — `%LOCALAPPDATA%\Bulb\bulb-engine.log` на Windows и `~/Library/Logs/bulb-engine.log` на macOS: запуск, адаптер GPU, источник места, ошибки, раз в минуту после старта и дальше раз в 6 часов память процесса. При 1 МБ файл переезжает в `bulb-engine.log.1`. `BULB_ENGINE_LOG=<файл>` переносит лог в другой файл; под `bazel test` лог пишется в `$TEST_TMPDIR`. `snapshot` и `run` без `--wallpaper` — команды разработки, в пользовательский лог они не пишут: без `BULB_ENGINE_LOG` ошибки идут только в stderr. Ручные проверки бинарника запускайте с `BULB_ENGINE_LOG` во временный каталог.

Время (часы, дата, `SYNC`/`SNAP`, подписи почасового прогноза) идёт в часовом поясе ОС. Сервер отдаёт для каждого часа `at` (unix-время), движок форматирует его локально; без `at` берётся `time`. `url` — только https, http допустим для loopback. `token` можно задать прямо, но лучше `token_file`.

## Что совпадает с web-обоями

- Шейдеры, палитры и отражения ядра, геометрия сферы, spill, фон с «дыханием», виньетка, полоса волны.
- HUD HOME//GRID: теги, строки, полосы, статус, пульсация warning/critical, состояние «связь потеряна» через 65 с. Цвета HUD свои: палитра с гарантированным контрастом вместо акцента сцены.
- Поведение #542: многоточие вместо переполнения, PENDING отдельно от DEGRADED, память и диск как `used/totalG`.
- Часы, дата, погода с почасовыми `HH:00` и прогнозом на 3 дня, зеркалирование угла.

Название трека и исполнитель показываются как в web-версии: строка трека на 68 % высоты, исполнитель капсом на 75 %, при остановке скрываются. Источники выбираются автоматически: на Windows GSMTC (`Windows.Media.Control`), затем станция; на macOS Spotify и Music, затем станция. Станция — `GET {server.url}/v1/player` ha-bridge с тем же токеном, что и motion. Публичного API now-playing на macOS нет (MediaRemote закрыт для сторонних процессов с 15.4), поэтому локальные плееры читаются через AppleScript. Чего пока нет: обложки в палитре, glitch-анимации HUD, диагностического оверлея. От станции с поддержкой спектра приходят 64 полосы на шаг 10 мс, волна строится из них тем же сглаживанием, что и для локального захвата; со старой прошивкой приходят только признаки: они двигают пузырь, а волна остаётся плоским рядом точек. Blur немного отличается от CSS, шрифты берутся из системы, spill рисуется в полном разрешении вместо половинного.

## Заметки к коду

- Ядро и обои разделены: `engine.rs` держит симуляцию 100 Гц, `Signal`, панели HUD и по `View` на экран, обои (`wallpaper/`) рисуют в общий render pass до панелей. `wallpaper/bulb/` — сцена ядра `//solutions/bulb`, `layout.rs` (геометрия сферы, волны, «дыхание»), `render.rs` (пайплайны фона, spill, сферы, виньетки и волны). `render/` — общие помощники пайплайнов и `PanelLayer`, `stage.rs` — `Viewport`, отступ и углы панелей. Разделение не меняет пиксели Bulb: снимки `snapshot --offline --no-clock` до и после совпадают побайтно.
- Обои создаются при старте `Engine` для всех имён из `[wallpaper]` и получают каждый шаг, даже если сейчас ни на одном экране; так переключение экрана между обоями не сбрасывает симуляцию.
- Шейдерные обои собирают пайплайн с явным layout группы 0, поэтому шейдер может не читать uniform. Ошибки валидации ловит `push_error_scope`; при ошибке обои переходят на встроенный шейдер.

- `feed.rs` — путь кадров признаков: 128 полос → `Spectrum` → 10 признаков, джиттер-буфер как в Android (prefill 8, предел 40), шаг ядра 100 Гц. `Feed::step` отдаёт признаки шага (`None` — пропуск), их получают обои; Bulb кладёт их в сцену (`push_scaled`) или отмечает пропуск (`gap`).
- `audio/` — `trait AudioSource` (`drain`, `status`). `Silent`, `StationSource` (протокол `BM` с порта 8929 или relay `/v1/player/motion` с Bearer-токеном; запрашивает `?bands=64` и принимает v2 с полосами как `Input::Station`, v1 как `Input::Features`), `wasapi::LoopbackSource` (loopback устройства вывода по умолчанию, переоткрывается при смене устройства), `sck::ScreenCaptureSource` (ScreenCaptureKit, 48 кГц стерео, кадры экрана 2×2 раз в секунду только чтобы поток жил) и `select::Auto`. При переключении `Auto` шлёт `Input::Reset`.
- `audio/bands.rs` повторяет вход `wallpaperRegisterAudioListener`: 128 значений, 64 левых и 64 правых, около 30 кадров в секунду. Окно Ханна на 2048 отсчётов, шаг `rate/30`, 64 логарифмические полосы 30 Гц–16 кГц, в полосе пик амплитуды, нормированный на сумму окна, и шкала −60…0 дБ → 0…1. Дальше та же `Spectrum::push`, что в web.
- `host/` — `trait DesktopHost`. `WindowedHost` — обычное окно. `WallpaperHost` — по окну на монитор, общий wgpu-девайс, по `View` на окно в `Engine` (свои панели под размер монитора). Раз в секунду опрашивает `trait Desktop`: блокировка или выключенный дисплей ставят всё на паузу (на macOS — `CGSSessionScreenIsLocked` из `CGSessionCopyCurrentDictionary` и `CGDisplayIsAsleep` главного дисплея), полноэкранное окно гасит свой монитор, смена мониторов, перезапуск explorer или скачок часов после сна пересоздают окна. Решения — чистые функции в `host/plan.rs`.
- `host/win.rs`: Progman получает `0x052C`; если WorkerW оказался внутри Progman (Windows 11 24H2), окно становится дочерним Progman сразу под `SHELLDLL_DefView`, иначе дочерним WorkerW за иконками. Стили `WS_CHILD`, `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`. Блокировка — `OpenInputDesktop`, дисплей — `GUID_CONSOLE_DISPLAY_STATE` через `PowerSettingRegisterNotification`, полноэкранный режим — `SHQueryUserNotificationState` и окно переднего плана на весь монитор. Процесс per-monitor DPI aware v2.
- Windows: окно после `adopt` нельзя трогать через `Window::set_visible` и другие сеттеры winit, меняющие флаги: winit перезаписывает `GWL_STYLE` своим набором без `WS_CHILD`, и `GetParent` начинает возвращать owner вместо Progman/WorkerW. Так раньше каждая проверка раз в секунду считала окно отцепленным и пересобирала все окна и surface. Показ делает сам `adopt` (`WS_VISIBLE` + `SWP_SHOWWINDOW`, `Desktop::shows_adopted`), а прикрепление проверяется через `GetAncestor(GA_PARENT)` (`plan::attached`).
- Пересборка обоев пишет в лог причину (`wallpaper rebuild: ...`); одинаковые строки статуса и ошибок пересборки пишутся один раз до изменения (`plan::ChangeLog`). При пересборке старые surface, окна и view движка освобождаются, затем `device.poll` дожидается GPU, чтобы DX12 освободил swapchain сразу.
- `host/mac.rs`: уровень `kCGDesktopWindowLevel`, `canJoinAllSpaces | stationary | ignoresCycle`, `ignoresMouseEvents`. Окклюзию (полноэкранное приложение, блокировка, сон дисплея) отдаёт winit через `WindowEvent::Occluded`. Если `CGGetActiveDisplayList` пуст (дисплеи спят), берётся главный монитор, а после пробуждения окна пересоздаются.
- `lockscreen.rs`: `Schedule` выравнивает запуски по сетке интервала и переживает скачки часов; `atomic_write` пишет во временный файл рядом, делает `fsync` и `rename`, поэтому LogonUI не видит недописанный PNG. `lockscreen` без `--once` сам крутит расписание, задача Планировщика вызывает `--once`.
- Экран блокировки кэширует картинку по пути: и PersonalizationCSP, и `SetImageFileAsync` не перечитывают файл, перезаписанный под тем же именем. Поэтому каждый снимок пишется в новый файл `lockscreen-<unix>.png` (`write_snapshot`), затем в CSP записываются новые `LockScreenImagePath`/`LockScreenImageUrl` и `LockScreenImageStatus` = 1 (или вызывается `SetImageFileAsync` с новым файлом), и только после успеха `prune_snapshots` оставляет два последних снимка и удаляет старый `lockscreen.png`. Файл, на который указывает политика, не удаляется. Задача идёт от пользователя, поэтому запись в HKLM требует права, которое выдаёт `lockscreen-setup`; без него задача пишет ошибку с подсказкой. Явный `lockscreen.path` или `--out` пишется по заданному пути без ротации.
- Прогресс трека — порт `drawWave`/`timelinePosition` из `wallpaper.js`: при известном таймлайне волна до головки рисуется в полную силу со свечением, остальная часть с альфой 0.38, под волной на 84 % высоты тонкая линия, заполненная градиентом до головки, и белая точка. На Windows источник — `GetTimelineProperties` GSMTC раз в секунду: позиция относительно `StartTime`, длительность `EndTime - StartTime`, при воспроизведении позиция досчитывается от `LastUpdatedTime` (`media::project_sample`). `media::Timeline` между выборками интерполирует по монотонному времени, сглаживает дрейф до -1.4…+0.6 с, на паузе замораживает позицию, при смене трека, стопе или без таймлайна прогресс скрывается.
- Выбор источника — `media::pick` над слотами `media::Sources` в порядке приоритета: первый играющий, иначе первый с непустой строкой трека (пауза), остановленные пропускаются.
- Станция (`media::station`): опрос раз в 2 с, при ошибке слот очищается и следующий запрос через 15 с. Маппинг как у Android-плеера: `idle`/`on` с названием — пауза (сохранённый трек), без названия — стоп; `available: false` — нет источника. Позиция при воспроизведении досчитывается на `serverTime - positionAt`, дальше интерполирует `media::Timeline`.
- macOS (`media::apple`): раз в 1 с `pgrep -x` проверяет, что Spotify или Music запущены, и только тогда `osascript` читает состояние, трек, позицию и длительность (Spotify отдаёт её в мс). Плеер не запускается. Нужен доступ Automation (`NSAppleEventsUsageDescription` в Info.plist); при отказе (`-1743`) плеер пропускается 10 минут, причина пишется в лог один раз. Десятичная запятая локали в числах допускается.
- Снимок экрана блокировки (`show_clock = false`, `--no-clock`) скрывает только крупные время и дату (`ClockInput::show_time`), погода и прогноз остаются в той же колонке: время рисует сама Windows. `clock.enabled = false` в конфиге по-прежнему скрывает всю колонку.
- `host/win.rs`: родитель окна (Progman или WorkerW) должен покрывать монитор (`plan::parent_fits`). После перезапуска Explorer поиск WorkerW может вернуть чужое или ещё не развёрнутое окно; дочернее окно обрезается по его границам, и пропадает левая колонка (часы, погода), а центр и правый край видны. Такой родитель отклоняется с ошибкой в логе (`desktop parent ... does not cover monitor`), и пересборка повторяется на следующем опросе.
- `install.rs` и `migrate.rs`: XML задач Планировщика (UTF-16 с BOM для `schtasks /XML`), plist LaunchAgent, поиск `config.json` Wallpaper Engine в Steam и `libraryfolders.vdf`. Чистые функции покрыты тестами, платформенные части за `cfg`.
- Линковка exe: `windows-targets 0.52` (через winit) собирается с `--cfg windows_raw_dylib` (аннотация в `MODULE.bazel`), import-библиотека из `windows_x86_64_gnu` не нужна.
- `pacing.rs` — fps из конфига, `idle_fps` после `idle_after_secs` тишины, остановка шага при паузе или окклюзии. Источник звука при этом продолжает читаться.
- Обои держат fps по каждому экрану отдельно: у окна своя `pacing::Cadence`, следующий кадр отсчитывается от прошлого срока, а не от момента пробуждения, поэтому опоздание таймера на несколько миллисекунд не съедает кадры. Пауза, окклюзия и пересборка сбрасывают каденцию, первый кадр после них рисуется сразу. Раз в минуту в лог пишется строка `wallpaper frames over 60s: [i] N fps, acquire avg/max, stalls` (`pacing::FrameMeter`, stall — `get_current_texture` дольше 20 мс); пока все экраны стоят, строки нет.
- macOS: процесс при первом опросе берёт `NSProcessInfo.beginActivityWithOptions` (`UserInitiatedAllowingIdleSystemSleep`) и держит его до выхода. Окна обоев лежат под рабочим столом, и система считает приложение невидимым: после блокировки App Nap коалесцировал таймеры, и установленный движок рисовал около 5 fps до перезапуска. Активность не мешает сну дисплея и системы.
- Замер fps на macOS — только процессом, запущенным через LaunchServices (`open`) или launchd. Процесс из фонового терминала агента получает огрублённые таймеры (`sleep(33 мс)` просыпается на 50 мс позже), и обои показывали около 10 fps на любой сборке.
- Палитра HUD (`hud/palette.rs`). Оттенки ролей фиксированы на цветовом круге OKLCH: фон фиолетовый (h ≈ 292°), сфера голубая (h ≈ 225°). Нейтральный текст — оттенок фона с хромой 0.03 (светлый лавандовый), акцент `orb` — аналогичный сфере голубой, статусы — бирюзовый OK (h 180°), янтарный warning (h 75°) и красный critical (h 25°): тёплая сторона круга против холодного фона. У каждой роли есть нижняя светлость (иерархия primary > value > ink > label > dim > stamp) и цель контраста WCAG: текст 4.5:1 (мелкий тоже), графика (иконки, полосы, рамка, разделители, бордеры чипов, уголки) 3:1, пустая часть полосы 1.8:1 (не несёт данных). `solve` бинарным поиском поднимает светлость L до цели с учётом `hud.opacity` поверх фона заданной яркости; хрома при выходе из sRGB уменьшается, оттенок не меняется. Порядок иерархии при подъёме сохраняется. Если фон ярче `SCRIM_LIMIT` (Y 0.06), появляется подложка: тёмная заливка в оттенке фона с размытым краем (glow 2.5 em), альфа ровно такая, чтобы фон под текстом стал не ярче предела. OK, warning и critical различаются в симуляции дейтеранопии и протанопии (расстояние OKLab > 0.08), это проверяет тест.
- Адаптация к фону. `render/probe.rs` раз в 0.25 с после прохода обоев читает по 6 строк пикселей под панелью HUD и под колонкой часов и продолжает кадр вторым проходом с `LoadOp::Load` для панелей. Буфер читается асинхронно: `map_async` после submit, результат забирает следующий вызов `panels` через `device.poll(Poll)`, ожидания GPU нет. По каждой панели берётся 98-й перцентиль яркости (каждый второй пиксель строки): тонкие яркие линии волны не поднимают уровень, свечение сферы под панелью поднимает. `Adapt` сглаживает яркость экспонентой (0.5 с вверх, 1 с вниз) и квантует её в уровни `LEVELS` с гистерезисом 20 % вниз; панель перерисовывается только при смене уровня, поэтому текст не мигает с битом. На Metal строки читает отдельный render pass: фрагментный шейдер `render/probe.wgsl` берёт пиксели drawable как read-only storage-текстуру и пишет их в буфер `STORAGE | MAP_READ` (`MAPPABLE_PRIMARY_BUFFERS`, `BGRA8UNORM_STORAGE`, `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`). Поверхность при этом запрашивает `STORAGE_BINDING`; `TEXTURE_BINDING` Metal для drawable не даёт. На DX12 и Vulkan строки копируются `copy_texture_to_buffer`, поверхность запрашивает `COPY_SRC`. Если нужного usage нет, остаётся статичная палитра уровня `STATIC_LEVEL`. Офскрин-цели (`snapshot`, `tests/hud_contrast.rs`) запрашивают оба usage. Снимок (`snapshot`, экран блокировки Windows, картинки macOS) рендерит кадр, синхронно читает пробу (`Engine::settle`) и рисует второй раз уже с подобранной палитрой. Стоимость на M3 Pro, 2560×1440, 60 кадров: около +0.04 мс CPU на кадр в среднем, время кадра CPU+GPU в пределах шума (`tests/hud_contrast.rs`, `probe_cost`).
- `tests/hud_contrast.rs` (`#[ignore]`, нужен `HUD_REPORT_DIR`): `hud_contrast_report` рисует кадр с HUD и тот же кадр без HUD, для каждого элемента layout считает контраст по реальным пикселям под ним (минимум и медиана) и пишет PNG и таблицу; `HUD_REPORT_PALETTE` и `HUD_REPORT_ADAPTIVE=0` выбирают вариант.
- `hud/` — `data` (терпимый разбор JSON по секциям), `format` (порт `hud.js`), `layout` (блоки из CSS-правил, правый угол выравнивает строки вправо), `paint` (растр и glow по радиусам), `text` (стеки шрифтов как в Chrome).
- Бэкенд wgpu по умолчанию один: DX12 на Windows, Metal на macOS. Иначе instance поднимает и Vulkan, и DX12, и в процесс грузятся оба драйвера. `WGPU_BACKEND=vulkan` переключает. База шрифтов после выбора семейств урезается до файлов этих семейств, остальные mmap системных шрифтов отпускаются.
- Память на macOS (M3 Pro, окно 1920×1080, Metal): RSS около 100 МБ, `phys_footprint` около 300 МБ, из них около 190 МБ драйвер Metal выделяет на первом submit даже для пустого clear-прохода; размер окна, лимиты устройства и `MemoryHints` на это не влияют.
- jiff собран с `tz-system`: без этой фичи `TimeZone::system()` всегда UTC. Если пояс ОС не распознан, берётся фиксированное смещение из `GetTimeZoneInformation`.
- `install` пишет в задачу Планировщика SID текущего пользователя из токена процесса (`TokenUser`), имя `DOMAIN\user` из `LookupAccountSidW` идёт только в `Author`. Переменные `USERDOMAIN`/`USERNAME` под OpenSSH дают `WORKGROUP\user`, который schtasks не сопоставляет с SID.
- Рендер идёт в UNORM-формат, не sRGB, чтобы цвета совпадали с WebGL.
- `snapshot` прогревает сцену 600 шагами и читает кадр с выравниванием строки 256 байт.
- LaunchAgent запускает бинарник из `Bulb.app` напрямую и указывает `AssociatedBundleIdentifiers = home.bulb.engine`, чтобы macOS относила процесс и его разрешения к бандлу. Через `/usr/bin/open -W -a Bulb.app` не запускаем: launchd следил бы за `open`, а не за Bulb, и `KeepAlive.SuccessfulExit = false` перестал бы перезапускать упавший процесс.
- Окна на macOS ставятся в логических точках: winit отдаёт позицию монитора как точки, умноженные на scale этого монитора, а `with_position(Physical…)` делит на scale окна. На встроенном 2x + внешнем 1x окно внешнего монитора оказывалось в правой верхней четверти встроенного и в половину размера. `plan::points_frame` делит на scale своего монитора; на Windows остаются физические координаты (per-monitor DPI).
- HUD, часы и трек рисуются на каждом экране: у каждого окна свой `ViewId` и свои панели под его размер.
- Смена раскладки мониторов применяется, только если новая раскладка держится 3 с (`plan::LayoutWatch`). Пока основной дисплей спит (`CGDisplayIsAsleep`), отчёты с меньшим числом экранов игнорируются.
- Раскладка сравнивается целиком: ID дисплея (`CGDirectDisplayID`, `HMONITOR`), рамка и scale (`plan::same_monitors`). После ночного сна Mac число экранов то же, а ID и рамки другие; по одному числу пересборки не было, окно внешнего монитора пропадало, а на встроенном съезжало вверх.
- macOS: `NSWorkspaceDidWakeNotification`, `NSWorkspaceScreensDidWakeNotification` и `NSApplicationDidChangeScreenParametersNotification` (`host/mac.rs`) пересобирают окна через 3 с после последнего события (`plan::EventWatch`), причина пишется в лог.
- Каждый опрос сверяет рамку окна и монитор под ним с рамкой своего экрана (Windows: физические пиксели, допуск 2 px, `plan::frame_matches`; macOS: точки, `plan::window_on_screen`). Первое расхождение — перестановка окна (`Desktop::reposition`; на Windows `SetWindowPos` в координатах родителя), если и на следующем опросе окно не на месте или перестановка упала — пересборка (`plan::placement`). Пока дисплеи спят, проверка пропускается. На macOS рамка окна от winit — в пикселях его `scale_factor`, а рамка экрана — в пикселях масштаба своего монитора; после сна Retina-окно на внешнем мониторе 1x отдавало `5120x2880` против `2560x1440` и никогда не совпадало. Поэтому обе рамки переводятся в точки (`plan::window_points`, `plan::points_frame`). Неудачная пересборка повторяется с паузой 1, 2, 4… до 60 с (`plan::Backoff`); после 10 подряд процесс выходит с ошибкой, чтобы launchd (`KeepAlive.SuccessfulExit = false`) его перезапустил. `run --wallpaper` не выходит с кодом 0, кроме `--seconds`: если систему закрывает цикл событий (Quit, перезапуск после окна разрешений), `exiting` завершает процесс с кодом 75.
- Полосы станции приводятся к уровню локального захвата (`feed::StationLevel`). Pulsar считает спектр по PCM до программной громкости, то есть в полном масштабе, а WASAPI и ScreenCaptureKit слышат звук после системной громкости. Шкала −60…0 дБ общая, поэтому без поправки почти все 64 полосы станции стояли высоко и волна на Mac была широким горбом. Пик полос отслеживается с мгновенной атакой и спадом 2 дБ/с, и все полосы сдвигаются вниз так, чтобы пик был на −26 дБ (громкая музыка при системной громкости около −20 дБ). Поправка только ослабляет. `audio/parity.rs` гонит одинаковые сигналы (тон, kick + hi-hat, розовый шум, тихий фрагмент после громкого) через оба пути и сравнивает долю активных столбцов и отношение пика к среднему.
- Кадры станции v1 без полос волну не рисуют: синтезированные из признаков столбцы выглядели как фейковый спектр и были хуже, чем ничего. Полосы станции используются только из v2.
- `audio::select::Auto` решает по уровню сырого захвата, а не по полосам после маппинга: `Analyzer` к каждому кадру добавляет RMS хопа в dBFS (`Input::Level`). Порог по полосам (пик 0.12) считал тихую музыку тишиной, и Windows уходил на синтезированные столбцы станции. Сейчас RMS за скользящее окно 1 с с гистерезисом: системный звук включается от −55 dBFS, станция — только когда RMS за полное окно ниже −62 dBFS или захват не присылает кадров дольше 1 с. При Spotify Connect на станцию компьютер молчит, и loopback/ScreenCaptureKit дают тишину. Каждое переключение пишется в `bulb-engine.log` с причиной и уровнем.
- `media::station` при ошибке `/v1/player` (например 503) держит последний трек и прогресс 30 с, повторяя запрос с backoff 2→4→8→15 с; после этого очищает now playing. Начало, очистка и восстановление пишутся в лог по одному разу.
- `pictures.rs` — чистая логика картинок рабочего стола на macOS: имена `screen-<id>-<unix>.png`, ротация по экрану (текущий файл не удаляется), `Refresh` (сетка `Schedule` плюс внеочередной запуск по событию не чаще `FORCED_GAP_SECS`), `Originals` (запомнить первую чужую картинку экрана, план возврата). `host/mac_pictures.rs` — AppKit-часть: `NSScreen`, `NSWorkspace`, наблюдатели сна и блокировки; рендер идёт в отдельном потоке на общем wgpu-девайсе обоев (`snapshot::render_on`), картинка ставится в основном потоке на следующем опросе (`Chore` в `WallpaperHost`, раз в секунду).
- `saver.rs` регистрирует `BulbSaverView` через `ClassBuilder` поверх `ScreenSaverView`; `saver/lib.rs` вызывает регистрацию из `__DATA,__mod_init_func`, чтобы класс существовал к моменту, когда `NSBundle` ищет `NSPrincipalClass`. `CGRect` описан своими структурами с `Encode`, чтобы не включать фичу `NSGeometry` у `objc2-foundation`.
- Сборка `Bulb.app` не требует Android NDK: `//platform/android:ndk.bzl` создаёт `@androidndk` из `rules_android_ndk` только при заданном `ANDROID_NDK_HOME`, иначе пустой репозиторий без тулчейнов.
- Память на macOS (M3 Pro, один экран 3456x2234, кадр 30 fps): `footprint` около 235 МБ, было около 365 МБ. Около 110 МБ — «Owned physical footprint (unmapped) (graphics)», пулы драйвера по 4 МБ, которые появляются при рендере в drawable окна (даже пустой clear без present); от размера окна они не зависят. Ещё около 90 МБ драйвер выделяет, пока в кадрах есть blit или compute: любой `queue.write_buffer`, `copy_*` или dispatch. Пул живёт, пока такие команды идут чаще раза в несколько секунд. Поэтому:
  - uniform каждого кадра пишутся без копий через `render::ring::Uniform`: три слота `UNIFORM | MAP_WRITE` (`MAPPABLE_PRIMARY_BUFFERS`, на Metal память общая), запись в отображённый слот, `map_async` после submit (`Engine::submitted` → `Wallpaper::submitted`, панели). Без этой фичи (DX12, Vulkan) остаётся один буфер и `write_buffer`, как раньше;
  - проба HUD читает строки раз в 0.25 с, пока яркость под панелью выходит из полосы гистерезиса текущего уровня (`Adapt::holds`), иначе раз в 8 с (`probe::STEADY_EVERY`). Под музыку фон меняется всё время, и проба идёт на 0.25 с почти постоянно. Пока это была копия из drawable, пул держался: на двух экранах (3456x2234 + 2560x1440) footprint 342 МБ, graphics unmapped 204 МБ. Чтение render pass'ом в отображаемый буфер blit не содержит: при той же частоте 258 и 116 МБ, как без адаптации;
  - аллокации от 1 МБ (`alloc::Allocator`, глобальный аллокатор `bulb-engine` на macOS) идут через `mmap`/`munmap`: xzone malloc держал освобождённые pixmap панелей (около 40 МБ) грязными, `malloc_zone_pressure_relief` их не возвращал.
  Drawable `CAMetalLayer` — 28 МБ на экран 3456x2234 и 14 МБ на 2560x1440, их по два на экран: wgpu ставит `maximumDrawableCount = desired_maximum_frame_latency + 1 = 2`, меньше слой не принимает. Отсюда IOSurface 87 МБ на двух экранах; уменьшить его можно только разрешением. Живой heap — около 12 МБ, ресурсы движка — единицы мегабайт.
