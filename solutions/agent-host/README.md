# agent-host

Тонкая оболочка ассистента поверх неизменённого CLI-агента. Своего модельного
цикла нет: оболочка запускает официальный бинарник CLI как дочерний процесс,
передаёт ему ход и превращает его поток событий в нейтральные `Event`. Прямых
запросов к API моделей, SDK, подмены заголовков и идентификаторов нет. Токен
входа CLI попадает только в окружение дочернего процесса через
`env_passthrough`; оболочка его не читает, не разбирает и не логирует.

Этап 1: ядро, интерфейс исполнителя, исполнители `cli-stream`, `cli-rpc` и
`fake`, контрактные тесты, утилита для локального хода и замер задержек.
HTTP API, Telegram, cron и деплой — следующие этапы.

## Состав

```text
solutions/agent-host/
  config.example.yaml          рабочий экземпляр, cli-stream
  config.home.example.yaml     личный экземпляр, cli-rpc: HA, музыка, infra, голос, алерты
  crates/agent-host/
    src/runner.rs              трейт Runner, SessionId, Event, Usage, TurnStream
    src/sessions.rs            таблица сессий: один активный ход на сессию, отмена
    src/config.rs              нейтральный конфиг экземпляра и его проверка
    src/policy.rs              политика инструментов канала, шаблоны с *
    src/process.rs             запуск процесса, шаблоны аргументов, сигналы, тёплый пул
    src/cli_stream/            исполнитель для CLI с stream-json
    src/cli_rpc/               исполнитель для CLI с JSON-RPC app-server по stdio
    src/fake.rs                сценарный исполнитель для тестов
    src/contract.rs            контрактные проверки, общие для всех исполнителей
    src/main.rs                agent-host check | turn
    tests/runners.rs           контракт и тесты cli-stream/cli-rpc на фейковых CLI
    testdata/                  фейковые CLI (sh) и фикстура экземпляра
```

## Интерфейс исполнителя

| Метод | Смысл |
|---|---|
| `capabilities()` | resume, streaming, warm_process, mcp, tool_allowlist, cancel, caller_session_id |
| `start(SessionSpec)` | новая сессия; id детерминирован: UUIDv5(instance, conversation, generation) |
| `resume(SessionHandle)` | продолжить сессию, сохранённую снаружи (после рестарта) |
| `session(id)` | текущий `SessionHandle` для сохранения: `established`, `native_id` |
| `turn(id, TurnInput)` | поток `Event`; второй ход в ту же сессию до конца первого — `Busy` |
| `cancel(id)` | прервать активный ход; поток заканчивается `Failed{Cancelled}` |
| `shutdown()` | отменить ходы и остановить тёплые процессы |

`Event`: `TextDelta`, `ToolStarted`, `ToolCompleted`, `ToolDenied`,
`Completed{text, usage}`, `Failed{kind}`. Виды ошибок: `rate_limited`, `auth`,
`agent`, `crash`, `timeout`, `cancelled`, `protocol`. Ровно одно терминальное
событие на ход. Сумма дельт равна итоговому тексту.

`generation` нужен для ротации: новая сессия того же разговора — тот же
conversation с `generation + 1`.

`TurnInput.quoted` — цитируемое сообщение (например алерт из Telegram); оно
рендерится в начало хода как цитата. Канал включает это флагом `quote_context`.

Если CLI сам выдаёт id сессии (`cli-rpc`), оболочка держит свой id как ключ, а
id агента хранит в `native_id`; `caller_session_id` в capabilities показывает,
принимает ли CLI наш id напрямую.

## Нейтральный конфиг экземпляра

Экземпляров может быть сколько угодно: имя — поле `instance`, оно входит в
session id, каталог состояния задаётся `state_dir`. Ключевые поля:

- `persona_file` — личность (SOUL); `channels.<name>.prompt_file` — промпт
  канала. Исполнитель склеивает их в `state_dir/prompts/<channel>.md`.
- `mcp_servers.<name>` — `url` и `token_env` (имя переменной с токеном, значение
  оболочка не трогает).
- `toolsets.<name>` — наборы шаблонов инструментов (`mcp__home__*`);
  канал собирает allowlist из `toolsets` и `allow_tools`, `deny_tools` и
  `process.default_deny_tools` всегда сильнее. `mcp_servers` канала сужает
  список серверов.
- `skills.dir`, `skills.enabled`, `channels.<name>.skills`; `skills_link`
  исполнителя — куда CLI ждёт каталог навыков (символическая ссылка).
- `channels.<name>.process: cold | warm`, `reply_budget_ms` (только с `warm`,
  для голоса), `quote_context`.
- `bb_profile` — профиль bb экземпляра; на этапе 1 только читается, понадобится
  инструментам диспетчера.
- `runner.kind: cli-stream | cli-rpc | fake`. Бинарник, модель, флаги и
  окружение — только здесь (values и секреты деплоя), в коде их нет.

Аргументы CLI — группы шаблонов. Плейсхолдеры: `{session_id}`, `{mcp_config}`,
`{system_prompt_file}`, `{system_prompt}`, `{persona_file}`, `{allowed_tools}`,
`{denied_tools}`, `{model}`, `{state_dir}`, `{instance}`, `{channel}`; для
`mcp_server_args` ещё `{name}`, `{url}`, `{token_env}`. Группа целиком
выпадает, если её плейсхолдер пуст: пустой allowlist не превращается в
`--allow ""`.

Проверка конфига отклоняет аргументы и параметры, совпадающие с
`forbidden_arg_patterns` (по умолчанию `dangerously`, `skip-permissions`,
`bypass`): режим пропуска прав включить нельзя, а пустой список запрещён.

## cli-stream

- Холодный путь (`process: cold`): процесс на ход. Первый ход — группы
  `new_session` с нашим `{session_id}`, дальше `resume_session`. Промпт идёт
  через stdin, а не аргументом. Итог отдаётся сразу по событию `result`, выход
  процесса добирается в фоне.
- Тёплый путь (`process: warm`): долгоживущий процесс на сессию с группами
  `warm` (stream-json на входе), сообщения пишутся строками, конец хода — по
  `result`. Простой дольше `idle_timeout_ms` — процесс останавливается; после
  отмены, таймаута или падения следующий ход поднимает новый процесс с resume.
- MCP: `state_dir/mcp/<channel>.json` только с серверами канала; токен
  записан ссылкой `${TOKEN_ENV}`, не значением.
- Права: режим «отклонять неразрешённое без вопроса» и allow/deny задаются
  группами `base`; `permission_denials` из `result` превращаются в `ToolDenied`.
- Отмена и таймаут: SIGINT группе процессов, через `cancel_grace_ms` — SIGKILL.
- Ошибки: `result.is_error`/`subtype` и stderr при падении классифицируются в
  `rate_limited`/`auth`/`agent`/`crash`. Автоповторов нет.

## cli-rpc

Для CLI, у которого вместо stream-json долгоживущий JSON-RPC app-server по
stdio (строка JSON на сообщение). Реализовано:

- `initialize` → `initialized` → `thread/start` (новая) или `thread/resume`
  с `threadId` из `native_id`; параметры треда — `thread_params` конфига с
  плейсхолдерами (модель, системный промпт, политика согласований).
- `turn/start` с `threadId` и текстом; уведомления
  `item/agentMessage/delta`, `item/started`, `item/completed`,
  `thread/tokenUsage/updated`, `error`, `turn/completed` → `Event`.
  Инструменты нормализуются в те же имена, что у политики:
  `mcp__<server>__<tool>`, `shell`, `edit`, `web_search`.
- Запросы согласования от сервера (`*requestApproval`) решает политика канала:
  разрешено — `accept`, иначе `decline` и `ToolDenied`. Прочие запросы сервера
  получают ошибку `-32601`.
- Отмена — `turn/interrupt`, через `cancel_grace_ms` — остановка процесса.
- `process: warm` держит процесс на сессию в пуле, `cold` поднимает его на ход.
- MCP-серверы канала передаются шаблоном `mcp_server_args` на каждый сервер.

Осталось до боевого использования:

- Сверить имена методов и полей с закреплённой ревизией CLI и с тем, как Hermes
  вызывает внешний app-server (`agent/conversation_loop.py` закреплённой ревизии).
  Исходников Hermes в окружении этапа 1 не было, поэтому протокол реализован по
  описанию в исследовании; расхождения правятся в `cli_rpc/protocol.rs` и в
  `thread_params`/`turn_params` конфига.
- Формат ответа на согласование (`decision: accept/decline`) и точные имена
  методов согласования для MCP-вызовов.
- Живой прогон с настоящим CLI и замер задержки (метод тот же, что ниже).
- Нативная история: `thread/resume` после рестарта проверен только на фейке.

## Локальный ход и замер задержки

```bash
cargo build -p agent-host
target/debug/agent-host check --config <instance.yaml>
target/debug/agent-host turn --config <instance.yaml> --channel <name> \
  --conversation bench-$(date +%s) --repeat 5 "Say hi."
```

На каждый ход в stderr печатается JSON `first_event_ms`, `first_text_ms`,
`total_ms`. Холодный канал — процесс на ход, тёплый — первый ход поднимает
процесс, следующие идут в него. `--json` выводит сами события.

Замер 2026-11-28, macOS, установленный CLI со stream-json, без MCP,
короткий ответ, по 5 ходов:

| Путь | Первый текст | Весь ход |
|---|---|---|
| холодный, каждый ход | 2.1–2.5 с | 2.2–2.5 с |
| тёплый, первый ход | 2.2 с | 2.2 с |
| тёплый, следующие | 0.66–1.0 с | 0.68–1.03 с |

Без фонового ожидания выхода процесса холодный ход занимал 5.5 с: CLI
выходит примерно через 2.5 с после события `result`. Поэтому итог отдаётся по
`result`, а не по выходу процесса.

Около 1.5 с холодного хода — старт процесса и загрузка сессии; остальное —
модель. С MCP-серверами старт дольше: CLI ждёт подключения серверов (до своего
таймаута MCP). Для голоса с бюджетом в несколько секунд нужен тёплый процесс.

Проверка прав с тем же CLI: в режиме «отклонять неразрешённое» инструмент вне
allowlist отклоняется (`tool_denied`, итог хода при этом `completed`), ошибка
входа классифицируется как `auth`.

## Заметки к коду

- Окружение дочернего процесса очищается (`env_clear`); проходят только
  переменные из `env_passthrough` и константы `env`. Так токены других каналов
  оболочки не попадают в CLI.
- Процесс запускается в своей группе (`process_group(0)`), сигналы отмены идут
  всей группе: CLI поднимает MCP-подпроцессы.
- `TurnGuard` снимает флаг активного хода при `Drop`, до отправки терминального
  события: клиент может сразу начать следующий ход.
- Сессия считается созданной (`established`), когда CLI прислал `init` или
  `result` (cli-stream) или вернул id треда (cli-rpc). От этого зависит выбор
  new/resume, поэтому неудачный первый ход без `init` повторяется как новый.
- Фейковые CLI в `testdata/` распознают нейтральные флаги `--new-session`,
  `--resume-session`, `--stream-input` и слова-триггеры в промпте (`hold`,
  `tool`, `forbidden`, `ratelimit`, `crash`, `expired`, `approval`, `failing`).

## Открытые вопросы

- Встроенные инструменты только для чтения (поиск файлов) CLI со stream-json
  выполнял без allowlist даже в режиме «отклонять неразрешённое», а личные
  настройки CLI на машине добавляли свои разрешения. На деплое: чистый каталог
  настроек CLI на PVC, отключение пользовательских источников настроек и явный
  deny или ограничение набора встроенных инструментов в values экземпляра.
- Подстановка `${VAR}` в заголовках MCP-конфига должна поддерживаться CLI;
  проверить с настоящим MCP-сервером на этапе деплоя.
- Навыки на канал: CLI видит весь каталог `skills_link`; разделение по каналам
  потребует отдельного каталога настроек на канал.
- Семафор между сессиями (общий лимит подписки) — в ядре этапа 2.
- Хранилище сессий (SQLite: conversation → `SessionHandle`) — этап 2; сейчас
  таблица в памяти, `session()`/`resume()` уже дают всё для сохранения.

## План миграции личного экземпляра (без реализации)

Тот же сервис вторым экземпляром (`instance: home`, `runner.kind: cli-rpc`),
пример — `config.home.example.yaml`.

1. Данные:
   - SOUL → `persona_file`; промпты Telegram и голоса → `prompt_file` каналов
     `telegram` и `voice`.
   - Skills (в том числе навык отчёта и разбор алертов) → `skills.dir` как
     Markdown-каталог, список — `skills.enabled`, по каналам — `skills`.
   - MCP: HA, Music Assistant и infra остаются за общим mcp-gateway; в конфиге
     это три `mcp_servers` и наборы `toolsets` по платформам (голос: home и
     music; Telegram: плюс infra; cron: home и infra-read).
   - Сессии не переносим: история старого формата не совместима с новым
     нативным тредом. Начинаем с нуля; для непрерывности в первый ход
     разговора добавляется короткая сводка из истории (механизм ротации этапа 2).
   - Ответы на алерты: Telegram-канал передаёт цитируемое сообщение в
     `TurnInput.quoted`, навык разбора алертов описан в skills.
2. Контракты: HTTP API этапа 2 совместим с текущим (`/v1/chat/completions`
   SSE, `/v1/models`, `/v1/health`, `/v1/skills`, `/v1/toolsets`,
   `/api/sessions*`) и проверяется на фикстурах mcp-gateway и voice-proxy.
3. Переключение:
   - voice-proxy: адрес бэкенда агента меняется на сервис экземпляра `home`,
     канал `voice` с тёплым процессом и `reply_budget_ms`; откат — вернуть адрес.
   - HA: разговорный агент указывает на тот же совместимый API; автоматизации,
     которые зовут ассистента, не меняются.
   - Приложение: переключатель экземпляра (work/home) из research-routing.md,
     эндпоинт — настраиваемый, как сейчас.
   - Старый экземпляр работает параллельно до проверки на живых сценариях;
     вывод из эксплуатации — отдельным решением в `docs/DECISIONS.md`.
