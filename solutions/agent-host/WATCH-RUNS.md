# Запуски наблюдений: сквозной поток

Дизайн-заметка к ручному запуску наблюдений, контексту закреплённой сессии
наблюдения, перечитыванию конфига и доставке в приложение. Механика самих
наблюдений — [WATCHES.md](WATCHES.md).

## Один конвейер

Любой запуск наблюдения проходит один и тот же путь `Watches::run_reserved`:

1. резерв `running[id]` (второй запуск того же наблюдения получает `Busy`);
2. загрузка состояния `state_dir/watches/<id>.json`, удаление истёкшего
   `cache`, просрочка `pending` старше `stale_after`;
3. выбор фазы: плановый запуск во время `sleep_until` — только follow-up,
   всё остальное — опрос;
4. промпт: `prompt` наблюдения, `followup.prompt` при подошедших ключах,
   `State: {...}` (`now`, `cursor`, `cache`, `pending`, `due`), контракт ответа;
5. ход исполнителя в одноразовой сессии `watch-<id>-run-<n>` в канале фазы
   (`watch-<id>.poll` или `watch-<id>`, `watch-<id>.followup`) — тот же канал и
   та же политика `write_tools`, что у планового запуска;
6. разбор ответа (`Report::parse`), `cache`/`cursor`/`sleep_until` (не дальше
   `now + max_sleep`), дедупликация по `key`, карточки в сессию доставки
   (`session` или `watch-<id>`), `notes` — в состояние и лог;
7. ошибки: подпись ошибки, сообщение владельцу один раз на подпись;
8. запись состояния: `runs`, `last_run`, `last_success`, `last_error`.

Отличие ручного запуска от планового — две вещи: ручной всегда делает опрос
(даже во время `sleep_until`) и не двигает якорь расписания
`last_scheduled`.

## Точки входа

| Вход | Кто вызывает | Ответ | Ожидание |
|---|---|---|---|
| тик расписания | `Watches::schedule` | — | ждёт конца запуска |
| Telegram `/run <id>`, `/watch <id> run` | бот | «Запускаю», затем итог | итог по окончании |
| Telegram `/run` | бот | список с `next_run` | — |
| приложение `/run <id>` / `/run` | `HostTurns` без исполнителя | ответ ассистента в сессии | итог отдельным сообщением в сессии наблюдения |
| текст в сессии наблюдения | `HostTurns` | ход модели с заметкой о наблюдении | обычный ход |
| инструмент `watch_run` | модель в любом чате | `started` / `busy` / `unknown` | не ждёт: карточки придут в сессию наблюдения |
| `POST /api/watches/{id}/run` | клиент API | `202 {status: started}`, `409 busy`, `404 unknown` | не ждёт; `?wait=true` — ждёт и отдаёт итог |
| `POST /api/sessions/{id}/chat/stream` | клиент API | SSE хода; `/run` — без модели | в сессии наблюдения — канал, заметка и карточки как у приложения |
| изменение конфига | `ConfigReload` | `/health.config` | — |

### Тик расписания

- Сессия исполнителя `watch-<id>-run-<n>`, удаляется после хода.
- Фаза: опрос, во время `sleep_until` — follow-up или пропуск без исполнителя.
- Якорь: `last_scheduled = now` (и `last_tick`).
- Занято (идёт ручной запуск): пауза 5 с и повтор; плановый запуск не
  теряется.

### Telegram `/run`

- `/run` без аргумента — список «id — заголовок: следующий запуск …».
- `/run <id>`: неизвестный id — короткая ошибка; идёт запуск — «уже
  выполняется»; иначе «Запускаю» и итог (`новых N, ожидают M`) или «ошибка,
  подробности отдельно». `/watch <id> run` — тот же путь.
- Тихий запуск (нет новых, обновлённых и просроченных элементов, ничего не
  ожидает, нет ошибок) итога не шлёт ни в приложение, ни в Telegram; `?wait`
  API и `/health` показывают его как обычно.
- Карточки идут как у планового запуска: в сессию `watch-<id>` (приложение) и
  владельцу в Telegram с кнопками `actions`.

### Приложение: `/run` и текст в сессии наблюдения

- `/run` и `/run <id>` в любой сессии приложения обрабатываются без модели:
  ответ ассистента — список или «Запускаю»; итог запуска — отдельное
  сообщение в сессии наблюдения (с push).
- Обычный текст в сессии `watch-<id>` уходит в канал `watch-<id>` (политика
  чата наблюдения, без разрешений фаз). Перед текстом исполнитель получает
  короткую заметку: имя и заголовок наблюдения, что `/run <id>` и
  `watch_run` запускают его, последние элементы — как краткий список
  заголовков, и запрет печатать JSON. Заметка не сохраняется в истории
  приложения.
- Страховка: если итоговый ответ хода в сессии наблюдения разбирается как
  ответ наблюдения (объект с непустым `items`), он заменяется отрисованными
  карточками; сырой JSON в истории не остаётся. Поэтому дельты в сессии
  наблюдения не стримятся: приложение получает только итоговый текст.

### Инструмент `watch_run`

- Встроенный MCP-сервер `watches` на listen API, путь `/mcp/watches`,
  `Authorization: Bearer ${AGENT_HOST_WATCHES_MCP_TOKEN}` (случайный на запуск).
  Регистрируется, если есть `watches` и `api`.
- `watch_list` — `id`, заголовок, `next_run`, `running`, `last_run`,
  `last_error`; `watch_run(id)` — старт в фоне.
- `mcp__watches__*` разрешён всем каналам экземпляра. Канал без фазовых
  настроек у опроса и у чата наблюдения общий (`watch-<id>`), поэтому
  запрет в фазах закрыл бы и чат; опрос, вызвавший `watch_run` на себя,
  получает `busy`.
- Встроенные серверы (`watches`, `tracks`, `bb`) попадают в список серверов
  каждого канала, где политика разрешает хотя бы один их инструмент, даже
  если канал задаёт свой `mcp_servers` (в том числе `[]`): список канала
  ограничивает только серверы из конфига. Убрать встроенный сервер из канала —
  `deny_tools: ["mcp__<server>__*"]`.
- Так сервер доходит до любого исполнителя: cli-stream получает его в
  файле `state_dir/mcp/<channel>.json`, cli-rpc — аргументами
  `mcp_server_args` (`{url}`, `{token_env}`, `{server_tools}`); токен
  передаётся процессу через `secret_env`. Отдельной настройки экземпляру не
  нужно: достаточно `api` и `watches`.

### API

- `POST /api/watches/{id}/run` за тем же ключом, что `/api/*`.
- `GET /api/watches` — то же, что `watch_list`.

### Изменение конфига

- `ConfigReload` раз в 10 с сравнивает хэш файла конфига (`serve --config`).
- Новый файл разбирается и проверяется как при старте (плюс оверлей).
  Ошибка — старый конфиг остаётся, `/health.config.error` и строка
  `config_reload_rejected` в логе один раз на версию файла; возврат файла
  к загруженной версии снимает ошибку.
- Изменился `session` любого наблюдения — перезапуск (уборка сессий идёт
  при старте).
- Изменились только поля наблюдений, не влияющие на каналы (`schedule`,
  `timezone`, `prompt`, `session_title`, `followup.after/prompt`,
  `stale_after`, `timeout`, `max_sleep`, подписи и промпты `actions`) и набор
  id тот же — горячая замена: планировщики пересчитывают `next_run` сразу,
  заголовки сессий обновляются.
- Иначе (добавлено/удалено наблюдение, модель, инструменты, любые другие
  разделы) — перезапуск процесса, когда нет ходов (не дольше 10 минут
  ожидания), как у оверлея; `/health.config.restart_pending`.
- Идущий запуск доигрывает со старой копией конфига наблюдения.
- `/health.config`: `revision` (16 hex, хэш текста файла), `loaded_at`,
  `checked_at`, `error`, `restart_pending` (причина), `ignored_fields`.
- Каталог ConfigMap смонтирован без `subPath`, поэтому kubelet обновляет
  файл в поде; без этого перечитывать нечего.

## Доставка в приложение (часть D)

- Карточки и итоги наблюдений пишутся в историю чата
  (`Chat::post`), событие `message` уходит всем подписчикам SSE, открытая
  сессия обновляется без переоткрытия. Новое: `Chat::post_notified`
  дополнительно шлёт push (модуль чата, заголовок — заголовок сессии,
  ссылка `home://chat/session/<id>/message/<id>`).
- Ходы API `POST /api/sessions/{id}/chat/stream` в сессию, которая есть в
  истории приложения, пишутся туда сразу: сообщение пользователя и ответ в
  статусе `pending` при старте хода (`Chat::begin_external`), итог — по
  окончании (`Chat::finish_external`: `done` с текстом и push или `failed` с
  ключом ошибки, `chat_interrupted`, если поток событий оборвался). Запись не
  зависит от SSE-клиента: отключившийся клиент не теряет ход. Формат событий
  прежний, поэтому старые версии приложения показывают их как обычные
  сообщения.
- В сессии наблюдения такой ход идёт как текст из приложения: канал
  `watch-<id>`, заметка о наблюдении, дельты не стримятся, итоговый JSON
  отрисовывается карточками и в SSE, и в истории. `/run` и `/run <id>`
  обрабатываются без модели.
- Ходы кнопок карточек (Telegram) показывают в истории подпись действия
  («Объяснить»), а элемент в JSON уходит исполнителю скрытым контекстом
  (`Host::stash_context`).

## Решения по краевым случаям

Тесты: `tests/watch_runs.rs` (если не указано иное), `tests/watches.rs`,
`src/watch/schedule.rs`, `home-chat` `src/tests.rs`.

| Случай | Решение | Тест |
|---|---|---|
| ручной запуск во время планового и наоборот | резерв до старта задачи; ручной — `busy`, плановый — пауза 5 с и повтор | `a_started_run_is_reserved_before_it_spawns`, `unknown_and_concurrent_runs_are_refused` (watches.rs) |
| два `/run` подряд, неизвестный id, список | второй — «уже выполняется», неизвестный — «Нет наблюдения», `/run` — список с `next_run` или «выполняется сейчас» | `the_run_command_lists_starts_and_reports_busy` |
| запуск при остановке пода | ход прерывается, состояние не пишется, якорь прежний, резерв снимается | `an_interrupted_run_keeps_the_schedule_anchor` |
| ручной запуск спящего наблюдения | всегда полный опрос; `sleep_until` пересчитывается по ответу | `sleep_until_holds_scheduled_runs_but_not_manual_or_due_followups` (watches.rs) |
| ожидающие follow-up при ручном запуске | `due` и `followup.prompt` идут в промпт опроса, сроки двигаются как в плановом | `a_manual_run_polls_with_due_followups_in_the_poll_channel` |
| кнопки карточек ручного запуска | те же `actions`; в историю — подпись кнопки, элемент — скрытым контекстом | `cards_from_a_manual_run_carry_actions_and_reach_the_app`, `telegram_cards_carry_buttons_that_only_the_owner_can_press` (watches.rs) |
| расписание и ручной запуск | ручной не двигает `last_scheduled`; `last_run` — любой вызов исполнителя, `last_tick` — плановый тик | `a_manual_run_keeps_the_schedule` |
| старое состояние без `last_scheduled` | якорь — прежний `max(last_run, last_tick)`, фиксируется первым ручным запуском | `a_manual_run_on_old_state_keeps_the_previous_anchor` |
| пропуск за время простоя | один догоняющий запуск после старта (не раньше 30 с), сколько бы слотов ни прошло | `missed_cron_runs_once_after_restart` (schedule.rs) |
| DST | несуществующая минута пропускается, повторяющаяся — один раз (найден и исправлен двойной запуск) | `cron_skips_the_missing_dst_hour`, `cron_runs_once_in_the_repeated_dst_hour` (schedule.rs) |
| cron и интервал | интервал — от якоря, cron — следующая минута после якоря в зоне | `a_manual_run_keeps_the_schedule`, `a_config_reload_swaps_schedule_prompt_and_timezone` |
| изменены расписание, промпт, зона | горячая замена, новый `next_run`, планировщики будятся | `a_config_reload_swaps_schedule_prompt_and_timezone`, `a_config_reload_recomputes_next_run_with_schedulers_running` |
| добавлено/удалено наблюдение, модель, другие разделы | перезапуск в простое | `a_config_reload_restarts_for_added_removed_or_retuned_watches` |
| ошибочный конфиг | старый остаётся, `/health.config.error`, ошибка снимается при возврате | `a_broken_config_keeps_the_old_one_and_reports_it` |
| перечитывание во время запуска | запуск доигрывает со своей копией, следующий — с новой | `a_run_in_flight_finishes_with_its_own_config` |
| ответ не JSON, пустые `items`, огромный ответ | `unparsable` владельцу (деталь до 600 символов), без карточек и без JSON в чате | `bad_or_empty_output_never_reaches_the_chat_as_json` |
| JSON в ответе чата наблюдения, заметка | заметка с id, заголовком, `watch_run`, последними элементами; JSON → карточки; обычный текст с `{}` не трогается | `chat_in_the_watch_session_gets_the_note_and_renders_json_as_cards` |
| другие сессии | без заметки, текст как есть | `other_sessions_get_no_watch_note` |
| `/run` в приложении | без модели; итог — в сессию наблюдения с push | `the_app_run_command_runs_the_watch_without_the_model` |
| инструмент `watch_run` | `started`/`busy`/ошибка; токен отдельный от ключа API | `watch_tools_list_and_start_runs`, `the_builtin_watch_server_is_registered_on_the_api_port` |
| API | `202`/`200 ?wait`/`409`/`404`/`401` | `the_api_starts_runs_and_mirrors_external_turns_into_the_app` |
| приложение: открытая сессия, переподключение, повтор | событие SSE `message` с `version`; переподключение догоняет по `after`; повтор `client_id` не дублирует | `posted_watch_cards_reach_live_subscribers_and_push`, `an_external_turn_is_recorded_once_with_live_events_and_push` (home-chat) |
| push в фоне | карточки, нетихие итоги и зеркалированные ответы шлют push со ссылкой на сообщение | те же |
| тихий запуск, `notes` | итог не пишется никуда; `notes` — только `/health.last_notes` и лог; ожидающие, ошибки и новые элементы итог шлют | `quiet_runs_and_model_notes_stay_out_of_the_chat`, `cli_*_offers_and_runs_watches_from_every_entry_point` (builtin_tools.rs) |
| доставка в чужую сессию | карточки, итоги, ошибки — в `session`; своя сессия не создаётся; канал, фазы, состояние свои; чат в общей сессии — канал владельца и заметки всех пишущих наблюдений | `a_watch_can_deliver_into_another_watch_session`, `a_watch_delivers_into_the_tracks_session_and_chat_there_keeps_the_tracks_channel` (tracks.rs), `cli_*_runs_a_watch_that_delivers_into_the_tracks_session` (builtin_tools.rs) |
| `session` добавлен/убран при перечитывании | перезапуск; прочие горячие поля — без перезапуска | `adding_or_removing_a_session_redirect_restarts_on_reload` |
| осиротевшие закреплённые сессии | архив без вида и закрепления при старте, история сохраняется, удаление разрешено | `orphaned_watch_sessions_are_retired_on_start`, `unconfigured_system_sessions_are_retired_with_their_history` (home-chat) |
| старое приложение | события и поля прежние | те же |
| встроенный сервер в канале со своим `mcp_servers` (`[]` у `news` → `watch-digest`) | сервер добавляется, если политика разрешает его инструменты; `deny_tools` на весь сервер убирает | `builtin_servers_join_channels_with_explicit_server_lists` (policy.rs), `example_configs_are_valid` (runners.rs) |
| `watch_run` из чата на обоих исполнителях | фейковый cli-stream и cli-rpc получают сервер, токен и инструмент, вызов по их URL запускает наблюдение: приложение (сессия наблюдения и обычная), `/run` в приложении, Telegram текст и `/run`, API run, плановый запуск, `/run` через API | `cli_stream_offers_and_runs_watches_from_every_entry_point`, `cli_rpc_offers_and_runs_watches_from_every_entry_point` (builtin_tools.rs) |
| ход API, клиент отключился посреди потока | ход доходит до приложения, JSON — карточками | те же |
| `write_tools` ручного запуска | тот же канал фазы и та же политика, что у планового | `a_manual_run_polls_with_due_followups_in_the_poll_channel` |
| чат в сессии наблюдения | канал `watch-<id>` без разрешений фаз | `chat_in_the_watch_session_gets_the_note_and_renders_json_as_cards`, там же проверка `deny` |
