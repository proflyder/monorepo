# agent-host

Тонкая оболочка ассистента поверх неизменённого CLI-агента. Своего модельного
цикла нет: оболочка запускает официальный бинарник CLI как дочерний процесс,
передаёт ему ход и превращает его поток событий в нейтральные `Event`. Прямых
запросов к API моделей, SDK, подмены заголовков и идентификаторов нет. Токен
входа CLI попадает только в окружение дочернего процесса через
`env_passthrough`; оболочка его не читает, не разбирает и не логирует.

Сделано: ядро, исполнители `cli-stream`, `cli-rpc` и `fake`, контрактные
тесты, гарантии изоляции прав, хранилище сессий, HTTP API, совместимое с
Hermes, Telegram-канал, egress-прокси, смоук и образ. Деплой экземпляров —
[`projects/home/kubernetes/agent-host`](../../projects/home/kubernetes/agent-host/README.md).
Cron и дайджесты — следующий этап.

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
    src/main.rs                agent-host serve | check | smoke | turn
    tests/runners.rs           контракт и тесты cli-stream/cli-rpc на фейковых CLI
    tests/api.rs               контракт API с клиентами mcp-gateway и voice-proxy
    tests/telegram.rs          Telegram-канал против фейкового Bot API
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

- `persona_file` — личность (SOUL), `context_files` — добавочный контекст
  после неё; `channels.<name>.prompt_file` — промпт канала;
  `channels.<name>.turn_params` — параметры `turn/start` канала (cli-rpc). Исполнитель склеивает их в `state_dir/prompts/<channel>.md`.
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
- `channels.<name>.builtin_tools` — встроенные инструменты CLI, доступные
  каналу (по умолчанию ни одного); каждый обязан проходить политику канала.
- `bb_profile` — профиль bb экземпляра; пока только читается, понадобится
  инструментам диспетчера.
- `api` — адрес, имя переменной с bearer-ключом, id модели, каналы для chat
  completions и для сессий приложения, путь к SQLite.
- `runner.kind: cli-stream | cli-rpc | fake`. Бинарник, модель, флаги и
  окружение — только здесь (values и секреты деплоя), в коде их нет.

Аргументы CLI — группы шаблонов. Плейсхолдеры: `{session_id}`, `{mcp_config}`,
`{system_prompt_file}`, `{system_prompt}`, `{persona_file}`, `{allowed_tools}`,
`{denied_tools}`, `{model}`, `{state_dir}`, `{instance}`, `{channel}`; для
`mcp_server_args` ещё `{name}`, `{url}`, `{token_env}`, `{server_tools}`.
Группа целиком выпадает, если её плейсхолдер пуст: пустой allowlist не
превращается в `--allow ""`. Исключение — `{builtin_tools}`: пустой набор
передаётся явно пустой строкой, то есть «ни одного встроенного инструмента».

Проверка конфига отклоняет аргументы и параметры, совпадающие с
`forbidden_arg_patterns` (по умолчанию `dangerously`, `skip-permissions`,
`bypass`): режим пропуска прав включить нельзя, а пустой список запрещён.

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
stdio (строка JSON на сообщение). Протокол сверен с тем, как Hermes вызывает
внешний app-server на закреплённой ревизии (транспорт и сессия рядом с
`agent/conversation_loop.py`), и со схемой, которую выдаёт сам CLI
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
и `/v1/health`. Тело запроса — до 12 MiB. Формы ответов повторяют Hermes
`api_server` закреплённой ревизии, а `tests/api.rs` гоняет против сервиса
настоящие клиенты: `RelayClient` и `chat::hermes::Client` из mcp-gateway и
`Proxy` из voice-proxy.

| Эндпоинт | Ответ |
|---|---|
| `GET /health`, `GET /v1/health` | `{status: ok, platform, version}` |
| `GET /v1/models` | `{object: list, data: [{id: api.model_id, object: model, ...}]}` |
| `GET /v1/capabilities` | `features`: `chat_completions`, `sessions`, `session_chat_stream`, ...; `run_submission: false` |
| `GET /v1/skills` | `{object: list, data: [{name, description, category?}]}` из `SKILL.md` (front matter или первая строка текста) |
| `GET /v1/toolsets` | наборы конфига и `mcp-<server>` с `enabled` для канала сессий |
| `POST /v1/chat/completions` | формат chat completions, SSE-чанки и `[DONE]` при `stream: true` |
| `GET /api/sessions?source=&limit=&offset=` | `{object: list, data: [session]}` |
| `POST /api/sessions` | `201 {object: hermes.session, session}`; занятый id — `409`, неверный — `400` |
| `GET/PATCH/DELETE /api/sessions/{id}` | `hermes.session` / `hermes.session.deleted`; нет — `404`, идёт ход — `409` на DELETE |
| `GET /api/sessions/{id}/messages` | `{object: list, session_id, data: [message]}` |
| `POST /api/sessions/{id}/chat/stream` | SSE: `run.started`, `message.started`, `assistant.delta`, `tool.started/completed/failed`, `assistant.completed`, `run.completed/failed/cancelled`, `done` |

Chat completions без состояния на стороне клиента: каждый запрос приносит всю
историю. Оболочка хранит ключ продолжения — UUIDv5 от истории вместе с
последним ответом. Следующий запрос с той же историей продолжает ту же сессию
(и тот же тёплый процесс), в CLI уходит только новое сообщение. Иначе
создаётся новая сессия, а прежние сообщения и `system` идут в первый ход
текстом. Сессии completions видны с `source=api_server`, как у Hermes.
Ошибка хода (лимит, вход, таймаут) возвращается текстом ответа, без
автоповторов.

`system_message` в `chat/stream` игнорируется: промпт канала — из конфига.
Картинки в сообщениях пока не передаются, учитывается только текст.

## Telegram

Блок `telegram` конфига: `token_env`, `owner_id_env` (ровно один числовой id),
`channel`. Long-poll `getUpdates` только с `allowed_updates: [message]`, offset
хранится в SQLite и переживает рестарт.

- Обслуживается только личный чат владельца: `from.id` и `chat.id` равны id
  из секрета, отправитель не бот. Всё остальное молча игнорируется; из
  групп, супергрупп и каналов бот выходит (`leaveChat`). Инлайн-запросы и
  прочие типы апдейтов не запрашиваются.
- `/new` — новый разговор (поколение чата в SQLite, сессия
  `tg_<chat>_<поколение>`), `/cancel` — отмена текущего ответа, `/start` и
  `/help` — подсказка. Голосовые, аудио и кружки — вежливый отказ, прочие
  медиа без текста — тоже.
- Ответ: сначала `…` ответом на сообщение, затем правка по мере дельт не
  чаще `edit_interval_ms`, финальная правка — итог. Длинный ответ режется на
  сообщения до 4000 символов, по абзацам. Ошибка хода — текстом в том же
  сообщении. Пока идёт ход, новое сообщение получает просьбу подождать или
  отправить `/cancel`.
- Цитата (ответ на сообщение, например алерт) идёт в ход как
  `TurnInput.quoted`, если у канала `quote_context: true`.
- Тёплый процесс на чат — `process: warm` у канала Telegram.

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

## Образ и смоук

`//solutions/agent-host:agent-host_image`: база distroless с glibc (нативная
сборка CLI линкуется с glibc), статический бинарь agent-host и CLI-агент в
`/opt/agent-cli/bin/agent-cli`. Какой CLI и какая версия — только в
`MODULE.bazel` (`http_file agent_cli_linux_amd64` с `sha256`, Bazel проверяет
контрольную сумму при загрузке). Пользователь 65532.

`agent-host smoke --url <api> --key-env <VAR>` — `GET /health` и короткий
chat completion с bearer-ключом, повтор до `--retry-window-s`. Текст-ошибка
агента (`The agent ...`) считается провалом. При `login: required` ход не
делается, смоук успешен с предупреждением.

Проверено 2026-11-28 локально: образ стартует с корнем только для чтения и
конфигом `work`, `/health` отвечает, Telegram-клиент доходит до Bot API через
прокси. CLI в amd64-образе под эмуляцией на Mac (arm64) зависает на первом
запросе. Та же версия CLI нативно на arm64 сразу отвечает `401` на неверный
токен, а с недоступным `HTTPS_PROXY` к API напрямую не идёт. В кластере amd64
нативный.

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
- Отключение клиента от SSE отменяет ход (`Host` вызывает `cancel`), история
  при этом дописывается до конца хода.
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
- `/v1/capabilities` честно отдаёт `run_submission: false`; e2e
  `live_hermes.py` ждёт `true` и для нового экземпляра его нужно поправить.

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
2. Контракты: HTTP API совместим с текущим (`/v1/chat/completions` SSE,
   `/v1/models`, `/v1/health`, `/v1/skills`, `/v1/toolsets`, `/api/sessions*`)
   и проверяется клиентами mcp-gateway и voice-proxy в `tests/api.rs`.
3. Переключение:
   - voice-proxy: адрес бэкенда агента меняется на сервис экземпляра `home`,
     канал `voice` с тёплым процессом и `reply_budget_ms`; откат — вернуть адрес.
   - HA: разговорный агент указывает на тот же совместимый API; автоматизации,
     которые зовут ассистента, не меняются.
   - Приложение: переключатель экземпляра (work/home) из research-routing.md,
     эндпоинт — настраиваемый, как сейчас.
   - Старый экземпляр работает параллельно до проверки на живых сценариях;
     вывод из эксплуатации — отдельным решением в `docs/DECISIONS.md`.
