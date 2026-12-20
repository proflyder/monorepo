# agent-host

Тонкая оболочка ассистента поверх неизменённого CLI-агента. Своего модельного
цикла нет: оболочка запускает официальный бинарник CLI как дочерний процесс,
передаёт ему ход и превращает его поток событий в нейтральные `Event`. Прямых
запросов к API моделей, SDK, подмены заголовков и идентификаторов нет. Токен
входа CLI попадает только в окружение дочернего процесса через
`env_passthrough`; оболочка его не читает, не разбирает и не логирует.

Состав: ядро, исполнители `cli-stream`, `cli-rpc` и `fake`, контрактные
тесты, гарантии изоляции прав, хранилище сессий и общие чаты, HTTP API (chat
completions и sessions), Telegram-канал, egress-прокси, смоук и образ. Деплой
экземпляров —
[`projects/home/kubernetes/agent-host`](../../projects/home/kubernetes/agent-host/README.md).
Наблюдения по расписанию с карточками в Telegram, предложенные ответы с
отправкой по кнопке и политика записывающих инструментов —
[WATCHES.md](WATCHES.md); ручной запуск, перечитывание конфига и доставка в
приложение — [WATCH-RUNS.md](WATCH-RUNS.md); треки — раздел «Треки» ниже.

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
    src/isolation.rs           гарантии изоляции: проверка конфига и подготовка каталогов
    src/store.rs               SQLite: сессии, сообщения, SessionHandle, ключ продолжения
    src/host.rs                ход поверх исполнителя с записью истории
    src/api/                   HTTP API: health, models, capabilities, skills, toolsets,
                               chat completions (SSE), сессии и chat/stream
    src/telegram/              Telegram-канал: long-poll, только владелец, стрим правкой
    src/egress.rs              CONNECT-прокси с allowlist доменов для CLI и Telegram
    src/smoke.rs               смоук после деплоя: health и короткий chat completion
    src/watch/                 наблюдения по расписанию: запуск, состояние, карточки, эскалации
    src/cli.rs                 интерактивный CLI экземпляра с окружением ходов
    src/login.rs               состояние входа CLI и MCP, уведомления, поток /login
    src/compaction.rs          автокомпакция: окно контекста, бэкфилл, обход
    src/main.rs                agent-host serve | check | login | cli | smoke | turn | compact
    tests/runners.rs           контракт и тесты cli-stream/cli-rpc на фейковых CLI
    tests/api.rs               контракт API с клиентами mcp-gateway и voice-proxy
    tests/telegram.rs          Telegram-канал против фейкового Bot API
    tests/watches.rs           наблюдения на сценарном FakeRunner и фейковом Bot API
    testdata/                  фейковые CLI (sh) и фикстура экземпляра
```

## Интерфейс исполнителя

| Метод | Смысл |
|---|---|
| `capabilities()` | resume, streaming, warm_process, mcp, tool_allowlist, cancel, caller_session_id, commands |
| `start(SessionSpec)` | новая сессия с id из `SessionSpec` (по умолчанию случайный UUIDv4) |
| `resume(SessionHandle)` | продолжить сессию, сохранённую снаружи (после рестарта) |
| `session(id)` | текущий `SessionHandle` для сохранения: `established`, `native_id` |
| `turn(id, TurnInput)` | поток `Event`; второй ход в ту же сессию ждёт конца первого и выхода его CLI-процесса (до `turn_timeout_ms` + `cancel_grace_ms`), потом — `Busy` |
| `cancel(id)` | прервать активный ход; поток заканчивается `Failed{Cancelled}` |
| `commands(channel)` | нативные команды исполнителя, доступные каналу (имя как у исполнителя + описание) |
| `command(id, name, args)` | выполнить команду в сессии, итог — текст; занимает сессию как ход (`Busy`) |
| `shutdown()` | отменить ходы и остановить тёплые процессы |

`Event`: `TextDelta`, `ToolStarted`, `ToolCompleted`, `ToolDenied`,
`Completed{text, usage}`, `Failed{kind}`. Виды ошибок: `rate_limited`, `auth`,
`agent`, `crash`, `timeout`, `cancelled`, `protocol`. Ровно одно терминальное
событие на ход. Сумма дельт равна итоговому тексту.

### Нативные команды исполнителя

В списке только команды, которые работают без интерактивного TUI; вход,
настройки и диагностика терминала не включаются. Канал ограничивает список
полями `allow_commands` (если задан — только эти) и `deny_commands`.

| Исполнитель | Команда | Как выполняется |
|---|---|---|
| cli-stream | `compact`, `context`, `usage` | обычный ход с текстом `/<имя> <аргументы>`; headless CLI отвечает текстом в `result`, пустой итог — «выполнено» |
| cli-rpc | `compact` | `thread/compact/start`, ждём `thread/compacted` или `item/completed` с `contextCompaction` |
| cli-rpc | `model` | `model/list`; с аргументом — проверка id и override `model` в `turn/start` этой сессии |
| cli-rpc | `status` | текущая модель и окна `account/rateLimits/read` (`primary`/`secondary`) |

Смена модели в cli-stream не поддерживается: в headless-режиме `/model`
не меняет модель уже запущенного процесса. Команды и навыки из рабочей папки
cli-stream проходят обычным текстом хода.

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

- `persona_file` — личность (SOUL), `context_files` — добавочный контекст
  после неё; `channels.<name>.prompt_file` — промпт канала;
  `channels.<name>.turn_params` — параметры `turn/start` канала (cli-rpc). Исполнитель склеивает их в `state_dir/prompts/<channel>.md`.
- `mcp_servers.<name>` — `url`, `token_env` (имя переменной с токеном, значение
  оболочка не трогает) и `headers` (литерал, `${NAME}` или `Bearer ${NAME}`).
- `toolsets.<name>` — наборы шаблонов инструментов (`mcp__home__*`);
  канал собирает allowlist из `toolsets` и `allow_tools`, `deny_tools` и
  `process.default_deny_tools` всегда сильнее. `mcp_servers` канала сужает
  список серверов.
- `skills.dir`, `skills.enabled`, `channels.<name>.skills`; `skills_link`
  исполнителя — куда CLI ждёт каталог навыков (символическая ссылка).
- `channels.<name>.process: cold | warm`, `reply_budget_ms` (только с `warm`,
  для голоса), `quote_context`.
- `channels.<name>.builtin_tools` — встроенные инструменты CLI, доступные
  каналу (по умолчанию ни одного); каждый обязан проходить политику канала.
- `bb_profile` — профиль bb экземпляра; пока только читается, понадобится
  инструментам диспетчера.
- `workspace`, `mcp_env_dir`, `bb` — внешний репозиторий с оверлеем, секреты
  заголовков MCP и встроенные инструменты тредов bb (разделы ниже).
- `api` — адрес, имя переменной с bearer-ключом, id модели, каналы для chat
  completions и для сессий приложения, путь к SQLite.
- `watches`, `account_connectors`, `cli_config_files` — наблюдения, каналы с
  аккаунтными коннекторами CLI и дополнение файлов настроек CLI
  ([WATCHES.md](WATCHES.md)). Блоки верхнего уровня, а не в `runner`:
  старый образ пропускает их, а не падает.
- `write_tools`, `tracks` — где разрешены записывающие инструменты
  ([WATCHES.md](WATCHES.md), «Политика записи») и хранилище треков (раздел
  «Треки»). Оба блока нестрогие и дополняются оверлеем.
- `runner.kind: cli-stream | cli-rpc | fake`. Бинарник, модель, флаги и
  окружение — только здесь (values и секреты деплоя), в коде их нет.

Аргументы CLI — группы шаблонов. Плейсхолдеры: `{session_id}`, `{mcp_config}`,
`{system_prompt_file}`, `{system_prompt}`, `{persona_file}`, `{allowed_tools}`,
`{denied_tools}`, `{model}`, `{state_dir}`, `{instance}`, `{channel}`; для
`mcp_server_args` ещё `{name}`, `{url}`, `{token_env}`, `{server_tools}`,
`{env_http_headers}`, `{http_headers}`.
Группа целиком выпадает, если её плейсхолдер пуст: пустой allowlist не
превращается в `--allow ""`. Исключение — `{builtin_tools}`: пустой набор
передаётся явно пустой строкой, то есть «ни одного встроенного инструмента».

Проверка конфига отклоняет аргументы и параметры, совпадающие с
`forbidden_arg_patterns` (по умолчанию `dangerously`, `skip-permissions`,
`bypass`): режим пропуска прав включить нельзя, а пустой список запрещён.
Исключение — явный `guarantees.full_access: true` (ниже): тогда
`forbidden_arg_patterns` не проверяется.

## Гарантии изоляции прав

Блок `runner.guarantees` обязателен для `cli-stream` и `cli-rpc`, без него
конфиг не загружается. Проверка (`src/isolation.rs`) не пропускает экземпляр,
где изоляция не обеспечена:

- `arg_groups` — группы аргументов, которые обязаны стоять в базовых
  аргументах как есть: режим «отклонять неразрешённое без вопроса», отключение
  пользовательских и проектных источников настроек, строгий MCP-конфиг. Для
  `cli-stream` одна из групп обязана содержать `{builtin_tools}`: набор
  встроенных инструментов задаётся на каждый канал, по умолчанию пустой.
- `params` (`cli-rpc`) — пары ключ/значение, которые обязаны совпадать в
  `thread_params` (политика согласований, песочница только для чтения).
- `config_dir_env` — переменная, через которую CLI берёт каталог настроек.
  Она и `HOME` обязаны быть заданы в `process.env` абсолютными путями внутри
  `state_dir` и не могут приходить из окружения хоста. Каталоги создаются с
  правами 0700 при старте.
- `cli-rpc`: если у канала есть MCP-серверы, `mcp_server_args` обязан
  содержать `{server_tools}`, точный список разрешённых инструментов сервера.
  У этого CLI MCP-вызовы не проходят через согласование. Точные имена и
  `mcp__<server>__*` без deny идут в CLI как есть. Частичный шаблон или deny по
  серверу оболочка разворачивает сама: перед запуском процесса спрашивает
  `tools/list` у сервера (streamable HTTP, кэш 5 минут) и передаёт точный
  список разрешённых. Сервер недоступен — список пустой, сервер закрыт.
- Встроенный инструмент из `builtin_tools` обязан проходить политику канала.

### Полный доступ (`guarantees.full_access`)

`full_access: true` — явное решение владельца дать CLI все встроенные
инструменты без согласований внутри пода. Тогда проверка не требует групп
«отклонять неразрешённое», закрепления `{builtin_tools}` и пропускает
`forbidden_arg_patterns`. Остаются обязательными: `config_dir_env` и `HOME`
внутри `state_dir`, запрет секретов, перекрывающих окружение CLI,
`{server_tools}` у MCP-серверов `cli-rpc`, совпадение `params` с
`thread_params`, политика `builtin_tools` каналов.

Компромисс: CLI получает shell, файлы и веб, поэтому граница безопасности —
под, а не CLI: egress allowlist и NetworkPolicy, отдельные namespace и PVC
экземпляров, нет токена serviceaccount и RBAC (нет доступа к API Kubernetes),
Telegram только владельца. Всё, что смонтировано в под (секреты MCP, учётка
CLI, ключ bb), модель может прочитать и отправить на разрешённые хосты
egress. Без `full_access` прежние гарантии действуют как раньше.

### Helper-бинарники CLI

`process.feature_helpers` — проверка при старте: agent-host запускает CLI с
`list_args`, читает строки `<feature> <stage> <true|false>` и для каждой
включённой функции из `helpers` требует исполняемый файл с указанным именем
рядом с `process.program`. Нет файла — экземпляр не стартует, вместо ошибки
в каждом MCP-вызове. Имена функций и файлов — только в конфиге экземпляра.

Проверено вживую 2026-11-28:

- CLI со stream-json, флаги гарантий и пустой набор встроенных: в сессии нет
  ни поиска файлов, ни веба. MCP-инструмент вне allowlist отклонён
  (`permission_denials`), до MCP-сервера вызов не дошёл.
- CLI с app-server: shell отклонён через согласование (`tool_denied`).
  MCP-инструмент вне allowlist без `{server_tools}` выполнялся, с ним CLI его
  не видит, вызова на сервере нет.
- Изолированный каталог настроек локально не может войти: подписочный вход
  привязан к стандартному каталогу. Ошибка распознаётся как `auth`. На деплое
  вход идёт токеном из окружения дочернего процесса.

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
  записан ссылкой `${TOKEN_ENV}`, не значением. CLI подставляет переменную
  сам: проверено на локальном MCP-сервере, заголовок пришёл со значением.
- Права: режим «отклонять неразрешённое без вопроса» и allow/deny задаются
  группами `base`; `permission_denials` из `result` превращаются в `ToolDenied`.
- Отмена и таймаут: SIGINT группе процессов, через `cancel_grace_ms` — SIGKILL.
- Ошибки: `result.is_error`/`subtype` и stderr при падении классифицируются в
  `rate_limited`/`auth`/`agent`/`crash`. Автоповторов нет.

## cli-rpc

Для CLI, у которого вместо stream-json долгоживущий JSON-RPC app-server по
stdio (строка JSON на сообщение). Протокол сверен со схемой, которую выдаёт сам CLI
(`app-server generate-json-schema`).

- `initialize` с `clientInfo` и `capabilities` → `initialized` →
  `thread/start` или `thread/resume` с `threadId` из `native_id` и теми же
  параметрами треда. id треда берётся из `thread.id`, `thread.sessionId`,
  `sessionId` или `threadId`.
- `turn/start` с `threadId` и `input: [{type: text}]`; уведомления
  `item/agentMessage/delta`, `item/started`, `item/completed`,
  `thread/tokenUsage/updated` (`inputTokens` включает `cachedInputTokens`),
  `error`, `turn/completed` → `Event`. Уведомления чужого треда пропускаются.
  Инструменты нормализуются в имена политики: `mcp__<server>__<tool>`, `shell`,
  `edit`, `web_search`, `dynamicToolCall` — по имени инструмента.
- Запросы сервера:
  - `item/commandExecution/requestApproval`, `item/fileChange/requestApproval` —
    `decision: accept | decline` по политике канала;
  - устаревшие `execCommandApproval`, `applyPatchApproval` — `approved` или
    `{denied: {rejection}}`;
  - `item/permissions/requestApproval` — пустой набор прав (`permissions: {}`);
  - `mcpServer/elicitation/request` — `accept` только для серверов канала;
  - `item/tool/requestUserInput` — пустые ответы;
  - прочее — ошибка `-32601`.
- Отмена — `turn/interrupt`, через `cancel_grace_ms` — остановка процесса.
- `process: warm` держит процесс на сессию в пуле, `cold` поднимает его на ход.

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
модель. Для голоса с бюджетом в несколько секунд нужен тёплый процесс.

Замер 2026-11-28 с локальным MCP-сервером (HTTP, bearer через `${VAR}`), флаги
гарантий включены, короткий ответ, по 4 хода:

| Исполнитель и путь | Первый текст | Весь ход |
|---|---|---|
| cli-stream, холодный | 2.1–2.3 с | 2.1–2.4 с |
| cli-stream, тёплый, первый ход | 2.0 с | 2.0 с |
| cli-stream, тёплый, следующие | 0.81–0.97 с | 0.83–0.99 с |
| cli-rpc, холодный | 4.6–5.4 с | 4.8–5.5 с |
| cli-rpc, тёплый, первый ход | 4.4 с | 4.5 с |
| cli-rpc, тёплый, следующие | 1.4–2.0 с | 1.6–2.0 с |
| API: chat/stream, cli-rpc, тёплый, второй ход | — | 1.8 с |

cli-stream в этом замере запускался напрямую с флагами и файлами, которые
отрисовал сервис, но со стандартным каталогом настроек: изолированный локально
не может войти. Локальный MCP-сервер отвечает мгновенно, поэтому его вклад в
старт здесь мал; удалённые серверы добавят своё время подключения.

Проверка прав с тем же CLI: в режиме «отклонять неразрешённое» инструмент вне
allowlist отклоняется (`tool_denied`, итог хода при этом `completed`), ошибка
входа классифицируется как `auth`.

## HTTP API

`agent-host serve --config <instance.yaml>`. Bearer-ключ — из переменной
`api.key_env`, без него сервис не стартует. Без ключа открыты только `/health`
и `/v1/health`. Тело запроса — до 12 MiB. Формы ответов — контракт с
клиентами, `tests/api.rs` гоняет против сервиса настоящие клиенты: `RelayClient`
панели mcp-gateway и `Proxy` из voice-proxy; чаты приложения — `home-chat`
(`/v1/chat/*`, `/v1/chat/alerts`, `/v1/import/chat/*`).

| Эндпоинт | Ответ |
|---|---|
| `GET /health`, `GET /v1/health` | `{status: ok, platform, version, config: {revision, loaded_at, checked_at, error, restart_pending, ignored_fields}, watches, ...}` |
| `GET /v1/models` | `{object: list, data: [{id: api.model_id, object: model, ...}]}` |
| `GET /v1/capabilities` | `features`: `chat_completions`, `sessions`, `session_chat_stream`, `chat_commands`, `chat_headers`, `chat_suggestions`, ...; `run_submission: false` |
| `GET /v1/skills` | `{object: list, data: [{name, description, category?}]}` из `SKILL.md` (front matter или первая строка текста) |
| `GET /v1/toolsets` | наборы конфига и `mcp-<server>` с `enabled` для канала сессий |
| `POST /v1/chat/completions` | формат chat completions, SSE-чанки и `[DONE]` при `stream: true` |
| `GET /api/sessions?source=&limit=&offset=` | `{object: list, data: [session]}` |
| `POST /api/sessions` | `201 {object: assistant.session, session}`; занятый id — `409`, неверный — `400` |
| `GET/PATCH/DELETE /api/sessions/{id}` | `assistant.session` / `assistant.session.deleted`; нет — `404`, идёт ход — `409` на DELETE |
| `GET /api/sessions/{id}/messages` | `{object: list, session_id, data: [message]}` |
| `POST /api/sessions/{id}/chat/stream` | SSE: `run.started`, `message.started`, `assistant.delta`, `tool.started/completed/failed`, `assistant.completed`, `run.completed/failed/cancelled`, `done`; ход в сессию, которая есть в истории приложения, пишется туда с начала хода и независимо от клиента (SSE и push); в сессии наблюдения — её канал и карточки, `/run` без модели ([WATCH-RUNS.md](WATCH-RUNS.md)) |
| `GET /api/watches` | `{object: list, data: [watch status]}` |
| `POST /api/watches/{id}/run` | `202 {id, status: started}`; `?wait=true` — `200 {status: completed, outcome}`; идёт запуск — `409`, нет — `404` |
| `GET /api/chat/sessions/{id}/commands` | палитра: `{commands: [{name, description, args?, options?}]}` по экземпляру; нет сессии — `404` ([WATCH-RUNS.md](WATCH-RUNS.md), «Интерактивность приложения») |
| `GET /api/chat/sessions/{id}/header` | `{header}` наблюдения или треков, иначе `{}`; живые обновления — событие SSE `header` |
| `GET /v1/chat/sessions/{id}/commands`, `GET /v1/chat/sessions/{id}/header`, `POST /v1/chat/messages/{id}/actions/{action}` | те же ответы, что у `/api/chat/...`; эти пути приложение использует через mcp-gateway, который проксирует только `/v1/chat/*`; `/api/chat/...` оставлены для старых сборок. С `x-home-chat-alerts-hidden` действие над алертом — `404 chat_not_found` |
| `POST /v1/chat/sessions/{id}/run` | запуск наблюдения, которому принадлежит сессия: `202 {id, status: started}`, `409` — идёт запуск, сессия без своего наблюдения — `404`; другие наблюдения так не запустить |
| `POST /mcp/watches` | встроенный MCP `watch_list`/`watch_run`, свой токен на запуск (не ключ API) |

Chat completions без состояния на стороне клиента: каждый запрос приносит всю
историю. Оболочка хранит ключ продолжения — UUIDv5 от истории вместе с
последним ответом. Следующий запрос с той же историей продолжает ту же сессию
(и тот же тёплый процесс), в CLI уходит только новое сообщение. Иначе
создаётся новая сессия, а прежние сообщения и `system` идут в первый ход
текстом. Сессии completions видны с `source=api_server`.
Ошибка хода (лимит, вход, таймаут) возвращается текстом ответа, без
автоповторов.

`system_message` в `chat/stream` игнорируется: промпт канала — из конфига.
Картинки в сообщениях пока не передаются, учитывается только текст.

## Общие чаты

Единственный источник чатов экземпляра — его SQLite (`chat.database`, по
умолчанию `state_dir/chat.sqlite`) и вложения (`chat.media_dir`). Логика
чата — общий крейт [`packages/rust/home-chat`](../../packages/rust/home-chat):
сессии, сообщения, вложения, голосовые с расшифровкой (`chat.stt_addrs`,
Wyoming), статусы, retry/stop, идемпотентность по `clientId`, SSE с версиями.
agent-host отдаёт его API `/v1/chat/*` под тем же bearer-ключом; приложение
ходит сюда через прокси mcp-gateway, Telegram и голос — внутри процесса.
Ходы идут через `Host`: обычный чат — в канал `chat.channel` (по умолчанию
`api.sessions_channel`).

- Очередь: ходы одной сессии из любых каналов выполняются по одному в
  порядке поступления, разные сессии — параллельно. `Busy` наружу не
  выходит. Остановка ждёт, пока раннер действительно отменит ход, и только
  потом отпускает очередь.
- `Host::turn` тоже ждёт свободную сессию (до 10 мин, у прогона наблюдения —
  его `timeout`), а не отвечает `Busy` сразу. Сессия раннера занята, пока
  холодный CLI-процесс прошлого хода не вышел, а простаивающий тёплый процесс
  того же id гасится перед холодным запуском: иначе CLI падает с
  «Session ID … is already in use» (общая сессия `session: tracks`, где
  плановый прогон пересекается с `/run`, кнопкой или ходом чата).
- `POST /v1/import/chat/conversations` и `PUT
  /v1/import/chat/attachments/{id}` — перенос истории из mcp-gateway.
  Повторный импорт идемпотентен; незавершённый ответ переносится как
  прерванный. Префикс не под `/v1/chat/`, поэтому прокси шлюза его не
  пропускает.

### «Алерты»

`chat.alerts: {title}` создаёт системную сессию `home-app` (тот же id, что у
прежнего «Главного чата», поэтому история и карточки сохраняются): закреплена
второй, под «Колонкой», не удаляется и не архивируется. Только с этим блоком
подключается `POST /v1/chat/alerts`; без него вебхук отвечает 404 и сессия не
создаётся. Алерты шлюз пересылает только в экземпляр по умолчанию, поэтому
блок есть только у `personal`.

#### Алерты в канал Telegram

`chat.alerts.telegram_chat` (числовой id `-100…` или `@username`, по
умолчанию нет) включает доставку алертов в Telegram из agent-host; без него
agent-host алерты в Telegram не шлёт. Сессия «Алерты» в приложении не меняется.

- Один head-пост на fingerprint алерта. Любое следующее изменение (решено,
  снова горит, смена важности, обновление) — комментарий в треде поста, а
  head правится на месте: текущий статус, «с», «решено», «обновлено».
- Тред — связанная группа обсуждения канала (`getChat.linked_chat_id`, без
  отдельной настройки). Бот находит в ней автофорвард head-поста
  (`is_automatic_forward` + `forward_origin.message_id`) и отвечает на него;
  из этой группы бот не выходит, сообщения в ней игнорируются. Нет группы,
  бот не в ней или копия не пришла за 10 с — ответ на head в самом канале,
  причина — `/health.alerts.threads` (`mode`: `discussion|channel`, `error`).
- Разметка, разбиение, откат в plain, без превью ссылок — как у карточек
  наблюдений (WATCHES.md, «Другой чат Telegram»). Кнопок нет; runbook —
  ссылка в тексте.
- Канал недоступен (`getChat` при старте/перечитывании или `sendMessage`
  отклонён) — head идёт владельцу, плюс одно сообщение об ошибке; повтор
  только после того, как ошибка пропала и вернулась (флаг в SQLite).
- Связи «fingerprint → head», «пост → копия в группе» и версии — в настройках
  SQLite на PVC, переживают рестарт. Смена `telegram_chat` применяется
  перечитыванием конфига без рестарта; статус — `/health.alerts.telegram_chat`.
- Код — `src/alert_relay.rs`, `src/threads.rs`; тесты — `tests/alert_chat.rs`.

### «Колонка»

`chat.speaker: {title, channel, context_turns}` создаёт системную сессию
`speaker`: закреплена первой, не удаляется и не архивируется (`409
chat_session_protected`). Без блока сессия при старте уходит в архив с
историей и удаляется как обычная (см. WATCHES.md, «Доставка»). Весь голос экземпляра — `POST
/v1/chat/completions` от voice-proxy/HA — записывается в неё: в ход идёт
только последнее сообщение пользователя, `system` и история вызывающего
игнорируются (промпт и инструменты — из канала `chat.speaker.channel`, по
умолчанию `api.completions_channel`, с его тёплым процессом и
`reply_budget_ms`). Писать в «Колонку» можно и из приложения или Telegram —
ход идёт в тот же голосовой канал.

Длинная история не попадает в голосовой ход: после `context_turns` ходов
следующий ход открывает новую сессию CLI (generation + 1, ключ
`speaker-g<N>`), а первым сообщением в неё уходит короткий пересказ — последние
`context_turns` обменов, каждая реплика до 300 символов. Пересказ собирается
без вызова модели, чтобы не тратить бюджет ответа. Так в сессии CLI всегда
от `context_turns` до `2 × context_turns` обменов; полная история остаётся в
чате. Счётчик и поколение — в настройках SQLite agent-host.

Запрос с заголовком `x-agent-host-probe` (смоук) идёт мимо «Колонки»: ход
настоящий, в канале `api.completions_channel`, но в отдельной сессии
`chat_*`, которая не продолжает другие и удаляется из store вместе с
сообщениями сразу после ответа. Его ставят `agent-host smoke` и voice-proxy
для фразы смоука после деплоя HA.

## Telegram

Блок `telegram` конфига: `token_env`, `owner_id_env` (ровно один числовой id),
`channel` (`quote_context`, команды исполнителя и навыков в меню). Long-poll `getUpdates`
с `allowed_updates: [message, callback_query]`, offset хранится в SQLite и
переживает рестарт.

- Обслуживается только личный чат владельца: `from.id` и `chat.id` равны id
  из секрета, отправитель не бот; кнопки — тоже только от владельца. Всё
  остальное молча игнорируется; из групп, супергрупп и каналов бот выходит.
- Telegram — окно в общие чаты. Активный чат хранится на сервере
  (`telegram.active.<chat>`); без него первое сообщение создаёт новый чат.
  `/chats` — список чатов кнопками (активный отмечен, «Колонка» первая),
  нажатие делает чат активным. `/new` — новый чат, сразу виден в
  приложении. `/cancel` — остановить текущий ответ активного чата. Пока идёт
  ход, новые сообщения встают в очередь.
- Ответ: `…` ответом на сообщение, правки по мере дельт не чаще
  `edit_interval_ms`, финальная правка — итог; длинный ответ режется на
  сообщения до 4000 символов. Ошибка хода — текстом в том же сообщении.
- Цитата при `quote_context: true` дописывается в начало текста хода.
- Голосовые, аудио и кружки — вежливый отказ, прочие медиа без текста — тоже.
- Меню команд бот регистрирует сам при старте: `deleteMyCommands` по scope
  `default`, `all_private_chats`, `all_group_chats` (убирает меню, оставшееся
  от прошлых владельцев токена), затем `setMyCommands` для `default` и
  `all_private_chats`. Состав: `/new`, `/chats`, `/cancel` (и `/run`, `/watch`, `/sync`, если
  есть наблюдения и треки), затем команды
  исполнителя для канала (`commands(channel)`), затем навыки канала из
  `skills.commands` (имя навыка → описание; навык должен быть в
  `skills.enabled` и разрешён каналу). Повторы и совпадения со встроенными
  командами отбрасываются. Ошибки Bot API пишутся в лог, бот продолжает
  работу.
- Команда исполнителя из меню выполняется через `command` в активном чате;
  ответ — текст исполнителя (итог компактизации, модель, лимиты). Во время
  хода — просьба дождаться или `/cancel`. Команды навыков и прочие
  `/...` уходят в ход обычным текстом.

### Локальные команды

Блок `commands` верхнего уровня: команда вызывает инструмент MCP-сервера
экземпляра напрямую, без хода модели, и отвечает его текстом.

```yaml
commands:
  - name: rates
    description: "Курсы валют; /rates day|week|month — сводка"
    server: infra
    tool: currency_message
    arg_tool: currency_history
    arg: period
```

- `name` — `[a-z0-9_]`, не встроенная команда; `server` — ключ
  `mcp_servers`. Без аргумента вызывается `tool` с `{}`, с аргументом —
  `arg_tool` (или `tool`) с `{<arg>: "<текст после команды>"}`.
- Ответ — `structuredContent.details.display`, иначе `speech`, иначе текст
  результата; в Telegram уходит как Markdown-подмножество (HTML), в
  приложении — ответ хода в том же чате. Если в результате есть
  `details.html` (готовый Telegram HTML, например сводка канала курсов), он
  уходит в Telegram без преобразований, а в приложение — тем же текстом без
  тегов. Ошибка — «Команда не выполнена:
  сервис недоступен», подробности только в логе (`local_command_failed`).
- Команды попадают в меню бота после встроенных. Палитры команд приложения
  пока нет; набранная в чате приложения команда работает так же.
- Тесты — `tests/telegram.rs` (`local_commands_*`) с фейковым MCP-сервером.

## Прямая совместимость конфига

Конфиг экземпляра приезжает из `develop` раньше образа. Неизвестное поле не
роняет процесс: оно удаляется, в stderr пишется `config_field_ignored`, а
список виден в `/health` (`config.ignored_fields`). Исключение — разделы,
от которых зависят права и изоляция: `runner`, `channels`, `mcp_servers`,
`toolsets`, `egress`, `bb`. Неизвестное поле там по-прежнему ошибка: новая
настройка безопасности не должна молча пропадать на старом образе.

Оверлей workspace строгий, кроме записей `watches[]` (включая `followup` и
`actions[]`): там неизвестное поле тоже отбрасывается, в stderr пишется
`overlay_field_ignored`, а в `config.ignored_fields` оно попадает с префиксом
`overlay.` (например, `overlay.watches.0.model` на старом образе).

## Egress

Блок `egress`: `listen` (только loopback), `allow_hosts` (точные имена или
`*.suffix`), `allow_ports` (по умолчанию 443). agent-host поднимает
CONNECT-прокси; Telegram-клиент ходит через него, CLI — через
`HTTPS_PROXY`/`HTTP_PROXY`. Валидатор требует, чтобы `process.env` указывал
на этот прокси. Отказ пишется в stderr событием `egress_denied` (хост и порт).
NetworkPolicy в кластере по-прежнему пускает только DNS и публичный 443:
прокси — доменный слой поверх неё.

## Вход CLI

Блок `runner.login`: `args` — штатная подкоманда интерактивного входа CLI,
`credentials_file` — файл, где CLI хранит учётку (обязан лежать в каталоге
настроек из `guarantees.config_dir_env`). Долгоживущих токенов и секретов CLI
в оболочке нет: CLI сам хранит и обновляет учётку, оболочка её не читает и не
передаёт.

- `agent-host login --config <instance.yaml>` запускает вход CLI с тем же
  окружением, каталогом настроек и рабочим каталогом, что и ходы, с
  терминалом пользователя (без отдельной группы процессов, чтобы работал
  ввод). Egress-прокси поднимается, если не запущен; если порт занят
  работающим `serve`, используется он. Поток входа без браузера проверен
  2026-11-28 на CLI 2.1.326: печатается ссылка, код вставляется обратно; до
  вставки кода CLI в сеть не ходит.
- `serve` и `login` ставят `umask 077`: учётка и SQLite создаются только для
  владельца процесса.
- Состояние входа (`LoginState`): `required`, если файла учётки нет или ход
  завершился ошибкой `auth` после последнего изменения файла; `ok` — иначе;
  `unknown` — у исполнителя нет блока `login`. Его отдаёт `/health`
  (`login`), по нему смоук пропускает ход, а Telegram отвечает владельцу, что
  нужен вход.
- Одновременные процессы: обновление токена CLI делает под своей
  блокировкой (lock-файл в каталоге настроек, повтор при `ELOCKED`, обработка
  гонки) — это видно в коде CLI 2.1.326. Оболочка дополнительно ничего не
  сериализует; при смене версии CLI это стоит перепроверить.

### Интерактивный CLI экземпляра

Блок верхнего уровня `cli.args` — группы аргументов интерактивного запуска
CLI (плейсхолдеры `{instance}`, `{channel}`, `{state_dir}`, `{model}`,
`{mcp_config}`; пустой плейсхолдер выбрасывает группу). Аргументы проходят
ту же проверку `forbidden_arg_patterns`, что и аргументы ходов: режим
пропуска прав включить нельзя. Блок не в `runner`, потому что `runner` —
строгий раздел: конфиг приезжает раньше образа, и старый образ упал бы на
незнакомом поле, а неизвестный `cli` верхнего уровня он просто пропускает.

`agent-host cli --config <instance.yaml> [--channel <name>] [--term <TERM>]`:

- конфиг собирается как в `serve`: секреты `mcp_env_dir` и оверлей
  workspace из уже существующей рабочей копии (без fetch);
- окружение то же, что у ходов: `env_clear`, `env_passthrough`, `env`
  (`HOME`, каталог настроек на PVC, egress-прокси), плюс `TERM`, `COLORTERM`,
  `LANG` терминала; рабочая папка — workspace, если есть рабочая копия, иначе
  `process.working_dir` или `state_dir`;
- MCP — серверы и политика канала (по умолчанию `api.sessions_channel`):
  cli-stream получает `state_dir/mcp/cli-<channel>.json` через `{mcp_config}`,
  cli-rpc — `mcp_server_args` с точным списком разрешённых инструментов, как
  у хода;
- egress-прокси поднимается, если порт свободен; в поде используется прокси
  работающего `serve`.

### Вход из Telegram и уведомления

- Исполнители сообщают статус MCP-серверов событием `McpStatus`
  (`connected`, `needs_auth`, `failed`): cli-stream — из `mcp_servers`
  события `system/init`, cli-rpc — из `mcpServer/startupStatus/updated`
  (`failed` с `failureReason: reauthenticationRequired` — `needs_auth`).
  Каналы событие пропускают, `Host` пишет его в `LoginState`.
- `LoginState` шлёт владельцу уведомление один раз на причину: первая ошибка
  `auth` в ходе, первый `needs_auth` сервера. Повтор — только после
  восстановления (`login: ok` или `connected`). Канал уведомлений —
  `broadcast`, подписчик — Telegram-бот.
- `/login` в боте запускает `runner.login.args` без терминала (stdin, stdout
  и stderr — каналы). Вывод CLI без управляющих последовательностей уходит
  владельцу пачками (пауза 700 мс): ссылка и код устройства. Пока вход идёт,
  любое текстовое сообщение владельца пишется в stdin CLI строкой — так
  передаётся код подтверждения. Через 15 минут процесс останавливается.
  Итог: `ok` — процесс завершился успешно и `LoginState` видит свежую учётку.
- `/login <server>` — то же для MCP-сервера с блоком
  `mcp_servers.<name>.login.args` (неинтерактивный вход этим же бинарником).
  Без блока, а также для CLI без `runner.login`, бот отвечает подсказкой
  войти через `mise run assistant:cli <instance>`: вход только через
  редирект на localhost в Telegram невозможен.
- `/health` отдаёт `auth: {cli, mcp: {<server>: <status>}}` рядом с прежним
  `login`; mcp-gateway пробрасывает его в `/v1/assistant/voice` (`auth`),
  панель приложения показывает раздел «Вход».

## Workspace

Блок `workspace` подключает к экземпляру внешний git-репозиторий: в нём живёт
всё, что относится к назначению экземпляра. В монорепо остаётся только
механика; рабочее содержимое приходит в рантайме из клона и секретов.

```yaml
workspace:
  url_env: AGENT_HOST_WORKSPACE_URL
  token_env: AGENT_HOST_WORKSPACE_TOKEN
  branch: main
  refresh_interval_s: 600
  max_age_s: 900
  overlay: .agent-host/instance.yaml
```

| Поле | По умолчанию | Смысл |
|---|---|---|
| `url_env` | — | переменная с URL (`https://`, `http://`, `file://`); учётные данные в URL запрещены |
| `token_env` | нет | переменная с read-only токеном |
| `branch` | `main` | ветка, которая клонируется |
| `branch_env` | нет | переменная с веткой; если задана и не пуста, заменяет `branch` и проверяется теми же правилами. Ветка — свойство развёртывания, а не монорепо |
| `refresh_interval_s` | `600` | период фонового обновления, не меньше 30 |
| `max_age_s` | `900` | ход начинается с обновления, если последняя проверка старше |
| `overlay` | `.agent-host/instance.yaml` | путь оверлея внутри workspace |
| `git`, `username`, `git_timeout_s` | `git`, `git`, `120` | программа git, имя пользователя для askpass, таймаут команды |

- Клон лежит в `<state_dir>/workspace` на PVC. Обновление — `git fetch
  --depth 1` ветки в `refs/remotes/workspace/head`, `reset --hard`, `clean
  -ffdx`: локальные правки и неотслеживаемые файлы удаляются. Запросы к git
  сериализуются.
- Рабочий каталог CLI — корень workspace (если `process.working_dir` не
  задан), поэтому CLI сам находит `CLAUDE.md`/`AGENTS.md` репозитория.
- Токен не попадает ни в URL, ни в argv, ни в лог: git запускается с пустым
  окружением, `credential.helper=`, `GIT_TERMINAL_PROMPT=0`, а `GIT_ASKPASS`
  указывает на сам бинарь agent-host. Бинарь видит `AGENT_HOST_ASKPASS` и
  печатает имя пользователя или токен из `AGENT_HOST_ASKPASS_TOKEN` —
  переменной окружения только процесса git. Ошибки git обрезаются до хвоста
  stderr, вхождения токена заменяются на `[redacted]`.
- Статус — в `/health` (`instance.workspace`: ветка, коммит, время, `stale`,
  ошибка). Без сети на старте используется прошлый клон с PVC; если клона нет,
  экземпляр работает на базовом конфиге.

## Оверлей workspace

Файл `overlay` (YAML) только дополняет базовый конфиг экземпляра. Пути
относительны корню workspace и не выходят за него (`..`, абсолютные пути и
симлинки наружу отклоняются). Неизвестные ключи — ошибка.

```yaml
persona_file: assistant/persona.md
context_files: [assistant/glossary.md]
mcp_servers:
  tracker:
    url: https://mcp.example.com/mcp
    headers:
      Authorization: Bearer ${TRACKER_TOKEN}
      X-Tenant: ws-repo
    description: example tracker
toolsets:
  tracker-read: ["mcp__tracker__get_*", "mcp__tracker__search_*"]
channels:
  telegram:
    prompt_file: assistant/prompts/telegram.md
    toolsets: [tracker-read, bb-threads]
    deny_tools: ["mcp__tracker__get_secret*"]
skills:
  dir: assistant/skills
  enabled: [summary]
egress_hosts: [mcp.example.com]
bb:
  project: ws-project
  provider: provider-a
  model: model-x
  reasoning_level: medium
  machine: work-mac
```

Правила слияния:

| Ключ | Действие |
|---|---|
| `persona_file`, `context_files` | дописываются к системному промпту после базовой личности |
| `mcp_servers` | только новые имена; `bb` и имена базы заняты |
| `toolsets` | только новые имена; канал может ссылаться и на наборы базы |
| `channels.<имя>` | только существующие каналы: `prompt_file` дописывается к промпту канала, `toolsets`/`allow_tools`/`deny_tools`/`mcp_servers`/`skills` дополняют списки |
| `skills` | `dir` — если у базы его нет; `enabled` дополняется |
| `egress_hosts` | дополняют `egress.allow_hosts` (нужен блок `egress` в базе); имя или `*.suffix` |
| `bb` | заменяет заданные поля `bb.defaults` (`project`, `provider`, `model`, `reasoning_level`, `machine`) |
| `tracks` | `tools`/`connectors` дополняют списки, `worker_prompt`, `refresh_watch` и `github` заменяют базовые (`refresh_watch` может ссылаться на watch оверлея; нужен блок `tracks` в базе) |

Заголовок MCP — литерал, `${NAME}` или `Bearer ${NAME}`; любой другой `$`
отклоняется. `NAME` обязан быть ключом секрета экземпляра (`mcp_env_dir`).
`runner`, `process`, аргументы, `builtin_tools`, `turn_params`, `guarantees`
оверлей задать не может: схема их не знает. После слияния весь конфиг
проходит ту же проверку `validate`, что и база (гарантии изоляции, запрещённые
аргументы, известные наборы и серверы).

Невалидный оверлей не применяется: экземпляр работает на базе с рабочим
каталогом workspace, `/health` показывает `instance.overlay.state: invalid`
и ошибку, владелец получает одно сообщение в Telegram на каждую новую ошибку.
После фонового обновления изменённый оверлей проверяется заново: невалидный
оставляет работающую конфигурацию (`pending_error`), валидный ставит
`restart_pending`, и процесс завершается, как только нет активных ходов, но
не позже чем через 120 с ожидания (фоновые планировщики watch/tracks ходами
не считаются, причина рестарта пишется в лог). Пока идёт ожидание, API и
`/health` отвечают как обычно. После сигнала открытые соединения API
дренируются не дольше 10 с, затем процесс выходит; Kubernetes поднимает его с
новым оверлеем. Отпечаток считается по самому
оверлею и файлам, на которые он ссылается; правки остальных файлов workspace
(инструкции, навыки) CLI видит сразу, без рестарта.

## Самовосстановление коннекторов аккаунта

Через несколько часов работы CLI иногда перестаёт отдавать коннекторы
аккаунта (`connectors:` наблюдений и треков), хотя локальные MCP-серверы на
месте. Перезапуск процессов CLI это лечит, поэтому `Host` проверяет каждый ход
каналов с непустыми `connectors`:

- список инструментов из `init` (событие `tools_reported`) сравнивается с
  шаблонами канала; шаблоны группируются по серверу (`mcp__<сервер>__*`,
  префикс `claude_ai_` в подписи опускается);
- если группы нет, ход отменяется до работы модели, раннер выключает тёплые
  процессы (`Runner::recycle`) и ход повторяется один раз на свежем процессе;
- если и после повтора группы нет — ход завершается одной ошибкой
  «коннекторы claude.ai недоступны: <группы>», без вслепую выполненного хода;
- повторное лечение — не чаще раза в 10 минут; в окне ожидания ход с
  пропавшим коннектором сразу получает ту же ошибку;
- ответ наблюдения с `tool_missing` или «нет инструмента» (в проблемах или
  вердикте карточки) помечает группу пропавшей и тоже запускает лечение с тем
  же ограничением.

`/health` отдаёт `connectors.groups.<группа>` (`status`: `ok`, `missing`,
`unchecked`; `seen_at`) и `connectors.healed_at`. В лог пишутся
`connector_missing` и `connector_healed`. Каналы без `connectors` не
проверяются. Ход без `tools` в `init` (другой раннер, ранний сбой)
пропускается без проверки.

## Автокомпакция простаивающих сессий

Блок `compaction` экземпляра (все поля необязательны):

```yaml
compaction:
  enabled: true
  interval: 15m
  idle: 15m
  threshold: 0.30
  context_window: 200000
  session_files: /data/cli-config
```

Раз в `interval` agent-host обходит все сессии store (чаты app и Telegram,
закреплённые сессии, сессии watch) и сжимает те, где нет хода, последняя
активность была не позже чем `idle` назад, а контекст последнего хода
(`input + cache_read + cache_write` из `usage`) больше `threshold` от окна
контекста. Сжатие идёт штатным механизмом раннера (`Runner::compact`:
команда compact у cli-stream, `thread/compact/start` у cli-rpc) только для
подтверждённой сессии, в store сообщение не пишется, в каналы ничего не
уходит; итог — строка в логе и блок `compaction` в `/health` (`sweeps`,
`compacted`, `failed`, `backfilled`, `window_unknown`, `last_compaction`).
После сжатия счётчик контекста сессии обнуляется, поэтому повторно сессия
сжимается только после новых ходов. Счётчики хранятся в settings store и
переживают рестарт.

### Окно контекста

Окно не угадывается. Источник по порядку:

1. `compaction.context_window` — только явное переопределение, по умолчанию
   не задано.
2. Окно, которое исполнитель сообщил для этой сессии: cli-stream —
   `modelUsage.<model>.contextWindow` в событии `result` (берётся модель с
   наибольшим входом), cli-rpc — `tokenUsage.modelContextWindow` в
   `thread/tokenUsage/updated`. Хранится в settings рядом с контекстом
   (`compaction.window.<session>`, `compaction.model.<session>`).
3. Окно той же модели, которое сообщила любая другая сессия
   (`compaction.model_window.<model>`).
4. Только cli-rpc: каталог моделей CLI `<root>/models_cache.json`, запись
   со `slug` модели: `context_window * effective_context_window_percent / 100`
   (без процента — 100). Так CLI сам считает `model_context_window`; он пишет
   `null` в `token_count` и `thread/tokenUsage/updated`, когда не знает окно
   модели, и тогда без каталога сессия навсегда оставалась `window_unknown`.

Модель сессии cli-rpc — модель хода (override `/model` или `process.model`),
она пишется в `usage` живого хода. Если у сохранённого контекста нет окна,
бэкфилл добирает модель и окно из файла сессии, не трогая счётчик токенов.

Если окно неизвестно, сессия пропускается со строкой в логе и решением
`window_unknown`.

### Бэкфилл из файлов сессий CLI

Сессии без хода после деплоя не имеют сохранённого контекста, у других
нет окна или модели. При старте и на каждом обходе для них читаются собственные файлы сессий CLI на PVC; id
берётся из сохранённого `SessionHandle` (`native_id`, иначе `id`). Корень —
`compaction.session_files`, по умолчанию значение переменной
`guarantees.config_dir_env` из `process.env`. Знание формата — в
`cli_stream/session_files.rs` и `cli_rpc/session_files.rs`:

| Исполнитель | Файл | Что берётся |
|---|---|---|
| cli-stream | `<root>/projects/*/<id>.jsonl` | последнее `assistant` не из sidechain с ненулевым `usage`: `input + cache_read + cache_creation`, модель |
| cli-rpc | `<root>/sessions/**/*<thread_id>.jsonl` | последнее `event_msg` `token_count`: `last_token_usage.input_tokens` (иначе `total_token_usage`), `model_context_window`; модель из последнего `turn_context` |

У cli-stream в файле нет окна: оно берётся из переопределения или из окна
модели, сообщённого живыми ходами.

### Ручная проверка: `agent-host compact --all`

```bash
agent-host compact --config <instance.yaml> --all --dry-run
agent-host compact --config <instance.yaml> --all
```

Команда запускается в поде и вызывает `POST /api/compaction/run` работающего
сервера на `127.0.0.1:<порт api.listen>` с ключом из `api.key_env`: обход
выполняет тот же процесс, что держит сессии, поэтому занятость ходов
учитывается. Правило то же, что у обхода, включая `idle`. Вывод — таблица
`session tokens window used model decision`; решения: `busy`, `recent`,
`no_usage`, `window_unknown`, `below_threshold`, `would_compact` (dry-run),
`compacted`, `not_established`, `failed`.

## Заметки к коду: id сессий раннера

Каждая новая сессия раннера получает случайный UUIDv4 (`SessionSpec::new`),
id никогда не выводится из имени разговора: CLI хранит сессии на диске, и
повтор id после рестарта пода или неудачного запуска давал `Session ID ... is
already in use`. `Host` пишет handle в строку сессии store сразу после
`start`. Продолжение возможно только для `established` handle и идёт через
`resume`; неподтверждённый handle (запуск упал до init) отбрасывается, и
следующий ход стартует с новым id. Удалённая строка (прогоны watch удаляют
свою) означает новый id. Детерминированный `SessionId::derive` остался только
для отладочной команды `agent-host turn`.

## Секреты MCP экземпляра

`mcp_env_dir` — каталог, где каждый файл — переменная (`KEY` → значение), в
кластере это смонтированный Secret из `dataFrom.extract` пути OpenBao. Значения
попадают только в окружение дочернего CLI (`process.secret_env`), не в
окружение agent-host и не в `Debug`. Имена вне `[A-Z_][A-Z0-9_]*`, файлы
больше 64 KiB и ключи, которые перекрыли бы окружение CLI (`HOME`, `PATH`,
`*_PROXY`, `LD_*`, `SSL_CERT_FILE`, каталог настроек, ключи `process.env` и
`env_passthrough`), пропускаются и перечисляются в `/health`
(`instance.skipped_secrets`) только по имени.

cli-stream пишет заголовки в MCP-конфиг CLI как есть, CLI подставляет
`${NAME}` из своего окружения. cli-rpc передаёт `Authorization: Bearer
${NAME}` как `{token_env}`, `${NAME}` в других заголовках — как
`{env_http_headers}`, литералы — как `{http_headers}` (TOML-таблицы);
валидатор требует, чтобы `mcp_server_args` их подставлял, если такие
заголовки есть. Обнаружение инструментов (`tools/list`) agent-host делает сам
с теми же значениями.

## Треды bb

Блок `bb` включает встроенный MCP-сервер `bb` на loopback:

```yaml
bb:
  listen: 127.0.0.1:8650
  address_env: BB_SSH_ADDR
  key_file: /run/secrets/agent-host/bb-ssh/id_ed25519
  known_hosts_file: /run/secrets/agent-host/bb-ssh/known_hosts
  defaults: {project: ws-project}
  locked: false
  thread_url: null
```

- `defaults`: `project`, `provider`, `model`, `reasoning_level`, `machine`
  (id или имя машины bb).
- `locked: true` (по умолчанию `false`; требует `defaults.project` после слияния с оверлеем workspace, при `workspace` его может задать оверлей; без project запуск треда отклоняется):
  `bb_thread_start` не принимает проект, провайдер, модель, reasoning и
  машину из аргументов. Совпадающее с конфигом значение (без учёта регистра)
  пропускается, любое другое — ошибка `<key> is locked by the instance
  config`, тред не создаётся. Из схемы инструмента эти поля убраны, описание
  говорит о блокировке. Без `locked` аргументы, как раньше, переопределяют
  `defaults`.
- `defaults.machine` уходит в `spawn` плагина полем `machine` при каждом
  запуске (под `locked` — всегда из конфига). Плагин не выбирает машину
  (`threads.spawn` берёт машину источника проекта), а проверяет: машина
  проекта не та — `machine_mismatch`, не в сети — `machine_offline`; тред на
  другом хосте не создаётся. Обе ошибки agent-host показывает как
  «машина недоступна: ...».
- `child_reasoning_level` (`low`), `monitor_interval_s` (60) и
  `worker_compaction {enabled: true, context_percent: 70}` — для воркеров
  треков (раздел «Треки»).
- `thread_url` — шаблон ссылки на тред с `{id}` (`https://...{id}`); без него
  карточка показывает голый id.

agent-host регистрирует сервер `bb` (`http://<listen>/mcp`, заголовок
`Authorization: Bearer ${AGENT_HOST_BB_MCP_TOKEN}`; токен случайный на запуск
и есть только у CLI) и ходит в плагин `home-dispatcher` через SSH-мост
`bb-dispatch` ключом экземпляра. Инструменты:

| Инструмент | Метод плагина |
|---|---|
| `bb_threads` | `status` (`limit`, `recent_hours`) |
| `bb_thread_start` | `targets` + `spawn`; проект — аргумент или `defaults.project`, провайдер/модель/reasoning — аргумент, `defaults` или первый разрешённый профилем |
| `bb_thread_status` | `status`, строка треда |
| `bb_thread_send` | `send` |
| `bb_thread_result` | `turn_result` (`after_seq`, по умолчанию 0) |
| `bb_thread_stop` | `stop` |

Доступны каналу, если его политика разрешает `mcp__bb__*` (базовый набор
`bb-threads` или оверлей). Границы держит bb, а не agent-host: ключ
экземпляра на CT привязан к `bb-dispatch --client agent-host-<instance>`,
плагин проверяет подпись секретом клиента, видит и запускает только его
профили, сверяет профиль проекта и метаданные треда; машину треда выбирает
политика профиля в `profiles`. Контракт —
[`solutions/bb-home-dispatcher/README.md`](../bb-home-dispatcher/README.md).

## Треки

Трек — долгая тема, пока в ней нужно участие владельца: `id` (`t1`, `t2`,
...), `title`, `status` (`waiting_me | waiting_others | in_progress | done`),
`next_step`, `links [{label,url}]`, `sources` (ключи внешних элементов, по
ним треки сводятся с элементами наблюдений), `history` (заметки со временем,
последние 50), `reply` (предложенный ответ), `created`, `updated`. Хранилище —
SQLite `state_dir/tracks.sqlite` на PVC, по экземпляру.

```yaml
tracks:
  listen: 127.0.0.1:8651
  session_title: Треки
  channel: telegram
  tools: []
  connectors: []
  worker_prompt: Extra rules for track workers.
  refresh_watch: tracks-refresh
  github:
    owner_login: example-owner
    token_env: GITHUB_TOKEN
    api_url: https://api.github.com
```

`refresh_watch` (необязательно) — id наблюдения, обновляющего треки (обычно
с `session: tracks`). `/sync` (Telegram, палитра приложения, кнопка
«Синхронизировать») сначала запускает его вручную, как
`POST /api/watches/{id}/run`, без учёта сна по рабочим часам, и ждёт конца
прогона (не дольше `timeout` наблюдения плюс 30 с); если прогон уже идёт,
ждёт его, а не запускает второй. Пока идёт синхронизация, заголовок сессии
показывает `running`. Ошибка или таймаут прогона не отменяют сводку: к ней
добавляется одна строка «Источники не проверены: <причина>». Без поля `/sync`
только показывает треки из хранилища. Неизвестный id — ошибка конфигурации.

`github` (необязательно) — детерминированное закрытие треков по состоянию PR,
без модели. Перед каждым `/sync` и перед каждым плановым прогоном
`refresh_watch` agent-host берёт открытые треки с источником
`github:owner/repo#N` и читает REST API (`GET /repos/{owner}/{repo}/pulls/{n}`,
для `waiting_me` ещё `/reviews`): не больше 4 запросов параллельно, таймаут
15 с, без повторов. Правила: PR смержен — трек закрывается с заметкой
«PR смержен <дата>»; закрыт без мержа — «PR закрыт без мержа»; у трека в
статусе `waiting_me` есть ревью `owner_login` со статусом `APPROVED` или
`CHANGES_REQUESTED` (когда угодно) или `COMMENTED` на текущий head
(`commit_id` ревью = `head.sha`, то есть после последнего коммита) —
«ревью оставлено <дата>». Иначе трек не трогается; резолвер никогда не
переоткрывает треки. Каждое закрытие обновляет карточку как обычно. 404
(номер — issue, а не PR) пропускается, другие ошибки ничего не меняют.
Токен ищется в секретах экземпляра (`mcp_env_dir`, ту же переменную можно
взять у GitHub MCP-сервера), затем в окружении agent-host. Последний прогон —
в `/health` (`tracks.github.last_run`: `checked`, `closed`, `errors`,
`error_lines`), события в логе — `track_github_closed`, `track_github_error`,
`track_github_resolved`. Оверлей workspace может задать блок целиком,
значение заменяет базовое.

`worker_prompt` (необязательно, до 2000 символов, непустой) дописывается
последним абзацем к промпту воркера после данных трека, комментария и правил.
Оверлей workspace может задать его в `tracks.worker_prompt`, значение заменяет
базовое. Без поля промпт воркера не меняется.

- agent-host поднимает встроенный MCP-сервер `tracks` на `listen` (loopback,
  `Authorization: Bearer ${AGENT_HOST_TRACKS_MCP_TOKEN}`, токен случайный на
  запуск) с инструментами `track_list`, `track_upsert`, `track_note`,
  `track_close`. `mcp__tracks__*` разрешён всем каналам экземпляра, поэтому
  «добавь трек: ...» или «закрой трек t3» работают из любого чата.
  `track_upsert` без `id` находит открытый трек по `sources` или ключам его
  ссылок, обновляет его и отвечает `existing: true`, иначе создаёт новый
  (`title` обязателен); не больше 200 открытых. Закрытые треки создание не
  блокируют.
- Ключи источников сервер выводит сам, не полагаясь на модель: ссылка Slack →
  `slack:<CHANNEL>:<ts корня треда>` (`thread_ts` из запроса, иначе ts из
  `pNNNN`), Jira `/browse/KEY-1` → `jira:KEY-1`, GitHub PR/issue →
  `github:owner/repo#N`; query, фрагмент и регистр отбрасываются. URL в
  `sources` приводятся так же, ключи ссылок трека дописываются в `sources`.
  При старте хранилище пересчитывает ключи уже сохранённых треков.
- Закреплённая сессия `tracks` (заголовок `session_title`, вид `watch`)
  видна в приложении и в `/chats`; `/sync` пишет в неё сводку и карточки,
  так приложение показывает то же, что Telegram (текстом).
- Каналы `tracks` (ходы кнопок и ответов на карточки) и `tracks.action.reply`
  (только отправка предложенного ответа) — холодные копии `channel`
  (по умолчанию `telegram.channel`) с `tools` и `connectors`; `connectors`
  требуют `account_connectors`, как у наблюдений.
- Карточка трека (подмножество Markdown из WATCHES.md): жирный заголовок,
  ссылкой на первую ссылку трека, если она есть; курсивная строка
  «статус · обновлён вчера» (полные сутки с `updated`);
  `**Дальше:**` следующий шаг; строка ссылок; блок предложенного ответа.
  Сводка `/sync`: `**Треки** · N открытых`, жирные группы по статусам со
  счётчиком, строка `- [t13](https://…) заголовок — _следующий шаг_`, пустая
  строка между группами; в Telegram уходит карточкой без кнопок (HTML,
  при длинном списке делится по группам и строкам).
- Telegram `/sync`: сводка по статусам (ждут меня, ждут других, в работе) и
  по карточке на открытый трек (первые 20). Кнопки карточки (`Tracks::actions`,
  общие для Telegram и приложения): «Обновить» и «Закрыть»; при открытом
  предложенном ответе перед ними «Отправить», «Изменить», «Не отвечать».
  «Предложить ответ» (`Track::can_propose`) — только у трека `waiting_me` без
  открытого черновика, у которого есть адресат ответа: `reply.target` не
  пустой (остаётся после «Отправить»/«Не отвечать»; трек из наблюдения
  получает его через «В трек»). Ссылки трека типа не несут, поэтому трек
  только со ссылкой на задачу (Jira) кнопки не получает. «Закрыть» меняет
  статус без модели, остальные — ход в сессии `tracks` с треком в JSON.
  Кнопка, которой больше нет (`track-next` на старых карточках), хода не
  запускает: карточка, где она была, переходит в «устарела»
  (`ACTION_GONE_TEXT`), на новой карточке — ответ «неизвестное действие». Ответ цитатой на
  карточку продолжает этот трек.
- «Воркер» (`track-worker`) — у карточки трека, если у экземпляра есть блок
  `bb`; трек становится пультом воркера (`src/tracks/worker.rs`).
  - Запуск. Нажатие ничего не запускает, а заменяет кнопку на «Запустить»
    (`track-worker-start`), «С комментарием» (`track-worker-comment`) и
    «Отмена» (`track-worker-cancel`). «С комментарием» работает как
    «Изменить»: Telegram просит текст ответом на своё сообщение или на
    карточку, приложение открывает composer с цитатой карточки. Затем
    agent-host без хода модели запускает корневой тред с целью из
    `bb.defaults` (`BbTools::pinned_target`, как под `locked`, с `machine`):
    title — `tracks::title::worker_title`: `<ref> · <тема>[ · <суть комментария>]`
    до 60 символов, обрезка по границе слова с «…». `<ref>` — первичный ключ
    источника: Jira-ключ (`ABC-42`), `PR <repo>#<n>` для GitHub, `Slack` для
    треда без других источников, иначе опускается; `<тема>` — заголовок трека
    без ключа (если остался только ключ — следующий шаг); суть комментария —
    первые пять слов комментария «С комментарием». Дочерние треды получают
    шаблон `--title "<parent ref> · <subtask in a few words>"`. prompt — `worker_prompt` (трек: заголовок,
    статус, следующий шаг, адресат ответа, ссылки, последние 10 заметок;
    комментарий владельца; правила AGENTS.md и запрет публиковать в
    Slack/Jira/PR без одобрения; маркеры отчёта; правила дочерних тредов;
    в конце — `tracks.worker_prompt`, если задан).
    Ошибка — пометка «Воркер не запущен: <причина>» и снова «Воркер».
  - Один корневой воркер на трек: каждое нажатие «Воркер» создаёт строку
    `track_workers` (`offered`), запуск атомарно забирает её (`starting`) и
    отказывает, пока у трека есть активный воркер (`starting`, `running`,
    `asking`, `blocked`); двойное нажатие запускает один тред, ключ
    идемпотентности плагина — `track-worker-<press>`.
  - Пока воркер активен, вместо «Воркер» — «Остановить»
    (`track-worker-stop`, `stop` плагина с `children: true`: корень и его
    дочерние треды), а пометка карточки — «Воркер работает: <ссылка>».
  - Дочерние воркеры. Шаблон разрешает корню для очень больших задач
    запускать детей той же настройки командой, собранной из конфига:
    `bb thread spawn --parent-self --lifecycle-owner-thread "$BB_THREAD_ID"
    --project <id> --machine <machine> --provider <provider> --model <model>
    --reasoning-level <bb.child_reasoning_level, по умолчанию low>`. Дети не
    запускают тредов; корень удаляет каждого после сбора результата
    (`bb thread delete <id> --yes`) и перед отчётом о завершении проверяет
    `bb thread list --json`, что детей не осталось. Без провайдера/модели в
    цели — «Do not start other bb threads».
  - Канал обратной связи: agent-host сам опрашивает тред (каждые
    `bb.monitor_interval_s`, по умолчанию 60 с) методом `turn_result` с
    курсором воркера, а не ждёт сообщений от воркера: это переживает
    перезапуски обеих сторон и не зависит от того, вспомнит ли агент
    написать. Каждый ответ воркера кончается маркером (последний в хвосте
    `tail` ответа, строка 🔊 пропускается): `TRACK-ASK:` — вопрос;
    `TRACK-REVIEW:` — готово, нужна проверка/merge; `TRACK-DONE:` — готово;
    `TRACK-FAILED:` — не может продолжать. Ответ без маркера считается
    вопросом (последняя строка). Каждый завершённый ход обрабатывается один
    раз (`handled` = `completedSeq`).
  - Вопрос: трек `waiting_me`, `next_step` — вопрос, заметка, карточка
    присылается заново с «Ответить» (`track-worker-answer`, тот же поток
    ввода текста) и «Остановить». Ответ уходит в тред методом `send`, курсор
    — его `afterSeq`, трек снова `in_progress`.
  - `waiting_input` (воркер ждёт подтверждения в bb) — `waiting_me` с
    «Подтвердить действие воркера в bb»; ход сам по себе продолжается.
  - Готово: заметка с итогом и ссылкой, `waiting_me`; `TRACK-REVIEW` ставит
    `next_step` — что проверить, `TRACK-DONE` — предложение закрыть трек.
    Ошибка хода (`failed`) или `TRACK-FAILED` — заметка и `waiting_me` со
    строкой ошибки. Удалённый тред (`thread_not_found`) — заметка. Во всех
    этих случаях воркер больше не отслеживается и снова доступна «Воркер».
  - Автосжатие: на каждом опросе простаивающего отслеживаемого корня
    agent-host вызывает метод `compact` плагина с порогом
    `bb.worker_compaction.context_percent` (по умолчанию 70); плагин сам
    проверяет простой, отсутствие interaction и замер контекста. Включено по
    умолчанию (`bb.worker_compaction.enabled`), касается только корней,
    запущенных agent-host для треков; дети и чужие треды не трогаются.
- `track_upsert` с новым `reply {target, label, draft}` сразу присылает карточку с
  кнопками «Отправить», «Изменить», «Не отвечать» (механика — WATCHES.md,
  «Предложенный ответ»).
- Карточка наблюдения при включённых треках несёт кнопку «В трек»: трек
  создаётся без модели (заголовок, вердикт как следующий шаг, ссылки,
  `sources: [key]`, предложенный ответ). Новый элемент наблюдения, чей `key`
  есть в `sources` открытого трека, карточкой не приходит, а дописывается в
  историю трека.
- Обновление треков по расписанию — обычное наблюдение из оверлея с
  промптом «сверь открытые треки с источниками»: `track_list` и
  `track_upsert` ему доступны, курсор, кэш и `sleep_until` экономят запуски.

## Образ и смоук

`//solutions/agent-host:agent-host_image`: база `cgr.dev/chainguard/git`
(Wolfi, glibc и git с HTTPS; нативная сборка CLI линкуется с glibc, git нужен
workspace), статический бинарь agent-host и CLI-агент в
`/opt/agent-cli/bin/agent-cli`. Какой CLI и какая версия — только в
`MODULE.bazel` (`http_file agent_cli_linux_amd64` с `sha256`, Bazel проверяет
контрольную сумму при загрузке). Пользователь 65532.

`agent-host smoke --url <api> --key-env <VAR>` — `GET /health` и короткий
chat completion с bearer-ключом, повтор до `--retry-window-s`. Текст-ошибка
агента (`The agent ...`) считается провалом. При `login: required` ход не
делается, смоук успешен с предупреждением. Если провайдер упёрся в лимит
(в ответе `agent_failure.kind: rate_limited`), смоук сразу успешен без
повторов: событие `smoke_degraded` с `reason: provider_quota` в stderr и
`degraded` в итоговом JSON. Auth, падение CLI, пустой ответ и недоступный
`/health` по-прежнему провал.

Не-stream ответ `/v1/chat/completions` при провале хода содержит
`agent_failure.kind` (`rate_limited`, `auth`, `agent`, `crash`, `timeout`,
`cancelled`, `protocol`) рядом с текстом ошибки в `content`.

Проверено 2026-11-28 локально: образ стартует с корнем только для чтения и
конфигом `work`, `/health` отвечает, Telegram-клиент доходит до Bot API через
прокси. CLI в amd64-образе под эмуляцией на Mac (arm64) зависает на первом
запросе. Та же версия CLI нативно на arm64 сразу отвечает `401` на неверный
токен, а с недоступным `HTTPS_PROXY` к API напрямую не идёт. В кластере amd64
нативный.

## Заметки к коду

- Окружение дочернего процесса очищается (`env_clear`); проходят только
  переменные из `env_passthrough`, константы `env` и секреты `mcp_env_dir`. Так токены других каналов
  оболочки не попадают в CLI.
- Процесс запускается в своей группе (`process_group(0)`), сигналы отмены идут
  всей группе: CLI поднимает MCP-подпроцессы.
- `TurnGuard` снимает флаг активного хода при `Drop`, до отправки терминального
  события: клиент может сразу начать следующий ход.
- Сессия считается созданной (`established`), когда CLI прислал `init` или
  `result` (cli-stream) или вернул id треда (cli-rpc). От этого зависит выбор
  new/resume, поэтому неудачный первый ход без `init` повторяется как новый.
- Отключение клиента от SSE отменяет ход (`Host` вызывает `cancel`), история
  при этом дописывается до конца хода.
- `main` проверяет `AGENT_HOST_ASKPASS` до разбора аргументов: в роли
  askpass бинарь вызывается git с текстом запроса вместо подкоманды.
- Встроенный сервер `bb` помечен `builtin` (поле не читается из YAML): так
  валидатор отличает его от попытки базы или оверлея занять имя `bb`. Так же
  помечен `tracks`.
- Треки: `src/tracks/store.rs` (SQLite, таблицы `tracks`, `track_cards`,
  `track_edits`), `src/tracks/mcp.rs` (MCP-сервер), `src/tracks/mod.rs`
  (конфиг, каналы, карточки, кнопки). Кнопки треков и наблюдений делят
  префикс `watch:`; чья карточка, решает id сообщения (`Tracks::owns`).
  Встроенные действия содержат `-` (`reply-send`, `track-close`), поэтому
  не пересекаются с id действий наблюдений (`[a-z0-9_]`).
- Политика записи — `src/writes.rs`; `policy::resolve_channel` добавляет
  `write_tools.deny` в `{denied_tools}` каждого канала, кроме шаблонов,
  которые перекрывает разрешение фазы этого канала (`Channel.write_scopes`).
- `has_checkout` смотрит на ref `refs/remotes/workspace/head`, а не на
  `.git`: после `git init` с неудачным первым fetch пустой репозиторий не
  считается рабочей копией.
- `LoginFlow` читает вывод CLI кусками, а не строками: приглашение ввести
  код печатается без перевода строки.
- Проверка коннекторов (`src/connectors.rs`, `Gate` в `src/host.rs`)
  буферизует события до `tools_reported`: отменённый ход с пропавшим
  коннектором не попадает ни клиенту, ни в историю; запись `user` остаётся
  одна. Каналы наблюдений и треков холодные, поэтому повтор и так идёт на
  новом процессе; `recycle` дополнительно гасит тёплые процессы.
- Фейковые CLI в `testdata/` распознают нейтральные флаги `--new-session`,
  `--resume-session`, `--stream-input` и слова-триггеры в промпте (`hold`,
  `tool`, `forbidden`, `ratelimit`, `crash`, `expired`, `approval`, `failing`).

## Открытые вопросы

- Если CLI нужен хост вне `egress.allow_hosts`, он не падает сразу, а
  повторяет запросы до `turn_timeout_ms`. Отказы видны в логе как
  `egress_denied`.
- Голосовые в Telegram пока отклоняются; транскрипция — отдельное решение.
- Вход CLI с изолированным каталогом настроек проверяется только на деплое с
  токеном из окружения: локальный подписочный вход привязан к стандартному
  каталогу.
- MCP-инструменты вне allowlist у CLI со stream-json видны модели (вызов
  отклоняется). Скрыть их можно, передав такие инструменты в deny.
- Навыки на канал: CLI видит весь каталог `skills_link`.
- Семафор между сессиями (общий лимит подписки) и заранее прогретый процесс
  для новых голосовых разговоров не сделаны.
- `/v1/capabilities` честно отдаёт `run_submission: false`.

## Личный экземпляр

Личный ассистент — экземпляр `personal` (`runner.kind: cli-rpc`), решение 75
в `docs/DECISIONS.md`. Голос колонки личного
профиля, вкладка «Личный» приложения, личный Telegram-бот, ответы на алерты
(цитата → `quote_context`, навык `alert`), отчёты (`report`) и HA
conversation-агент идут в него. Конфиг и деплой —
[`projects/home/kubernetes/agent-host`](../../projects/home/kubernetes/agent-host/README.md).

