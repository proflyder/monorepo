# bb-home-dispatcher

Тонкий, детерминированный исполнитель для домашнего голосового пути:

```text
голос / ассистент -> mcp-gateway (allowlist, pending, аудит) -> SSH forced command
              -> curl на loopback -> этот плагин -> bb.sdk -> треды bb
```

Плагин не содержит LLM, не открывает API bb наружу и не умеет ничего, кроме
восьми операций ниже. Терминалы, удаление, произвольные команды, установка
плагинов и доступ к файлам отсутствуют.

## Установка на сервер bb

Плагин ставится как локальный path-плагин, как `profiles`:

```bash
# на машине, где живёт bb server; путь — любой checkout этого каталога
bb plugin install path:/home/bb/plugins/bb-home-dispatcher
bb plugin token home-dispatcher          # токен для x-bb-plugin-token
bb plugin config home-dispatcher set hmacSecret <random-secret>
```

`hmacSecret` хранится как secret-настройка (0600), не в коде и не в БД.
`bb plugin token` выдаётся bb и ротируется через `--rotate`.

Для работы метода `targets` должен быть установлен плагин `profiles`: профиль
проекта читается через его RPC `listProjects`, а allowlist провайдеров и машин —
через `profilePolicy({profile})`. Без него `targets` и
`validate_spawn`/`spawn` отвечают `profiles_unavailable`; если профиль исчез из
`profiles` — `profile_not_found`.

## Настройки

| Ключ | По умолчанию | Назначение |
|---|---|---|
| `hmacSecret` | нет | Секрет HMAC-SHA256; без него маршрут отвечает 503. |
| `clients` | `""` | Secret-настройка: JSON `{"<id>": {"secret": "…", "profiles": ["…"]}}` — клиенты экземпляров ассистента (раздел «Клиенты экземпляров»). |
| `workerLimit` | `2` | Максимум одновременно `starting`/`active`/`pending` тредов, созданных этим плагином. |
| `permissionMode` | `auto` | Режим разрешений для создаваемых тредов: только `auto` или `accept-edits`; `full` отклоняется схемой настройки. |
| `dispatcherThreadId` | `""` | id «рабочего диспетчера», в который `send` разрешён всегда. |
| `compactAt` | `04:30` | Время ночного сжатия `HH:MM` по локальному времени сервера; пустая строка отключает ночное сжатие. |
| `compactAfterTurns` | `30` | Сжать при следующем idle-`send`, если с последней компакции прошло столько отправок. |
| `compactAtContextPercent` | `70` | Порог заполнения контекста в процентах; при наличии данных он приоритетнее счётчика реплик. |
| `dispatcherReminder` | текст роли диспетчера | Напоминание, один раз добавляемое к первому сообщению после успешной компакции; пустая строка отключает его. |

Политика провайдеров и машин живёт в плагине `profiles` (`bb profiles providers`, `bb profiles machines`) и
читается через `profilePolicy`. `null` в ответе RPC означает «любой провайдер»
или «любая машина».

## HTTP-маршрут

`POST /api/v1/plugins/home-dispatcher/http/rpc`

Аутентификация двухслойная:

1. `auth: "token"` самого bb — заголовок `x-bb-plugin-token` (или `?token=`).
2. HMAC-SHA256 подписи тела:

```text
x-bb-dispatch-timestamp: <unix seconds>
x-bb-dispatch-signature: <hex hmac_sha256(secret, "<timestamp>\n" + body)>
```

Окно метки времени — ±30 секунд; подпись сравнивается за постоянное время.
Тело ограничено 16 KiB (по `content-length` и по фактическим байтам). Любая
ошибка аутентификации — 401, не-JSON `content-type` — 415, слишком большое
тело — 413, не настроенный секрет — 503.

Пример подписи:

```bash
body='{"method":"targets","params":{}}'
ts=$(date +%s)
sig=$(printf '%s\n%s' "$ts" "$body" | openssl dgst -sha256 -hmac "$SECRET" -hex | awk '{print $2}')
curl -sS -X POST \
  -H 'content-type: application/json' \
  -H "x-bb-plugin-token: $BB_TOKEN" \
  -H "x-bb-dispatch-timestamp: $ts" \
  -H "x-bb-dispatch-signature: $sig" \
  --data "$body" \
  http://127.0.0.1:38886/api/v1/plugins/home-dispatcher/http/rpc
```

## Клиенты экземпляров

Экземпляр ассистента (agent-host) — отдельный клиент со своим секретом и
списком профилей bb. Запрос клиента несёт заголовок
`x-bb-dispatch-client: <id>` и подписан секретом этого клиента (тот же
формат HMAC); общий `hmacSecret` для клиента не подходит. Неизвестный id —
401 `unknown_client`. `id` — `[a-z0-9][a-z0-9-]{0,63}`, секрет — от 32
символов, `profiles` — непустой список; лишние поля и ошибки отклоняются
схемой настройки.

Ограничения действуют внутри плагина, клиент их не выбирает:

- `targets` — только проекты профилей клиента;
- `status` — только треды проектов этих профилей; фильтр по чужому профилю —
  `profile_not_allowed`;
- `validate_spawn`/`spawn` — `profile` обязан быть профилем клиента и
  совпадать с профилем проекта в `profiles` (`profile_mismatch`); тред
  получает `pluginMetadata.client`; машину выбирает политика профиля
  (`profilePolicy.machines`), как и для владельца;
- `send`, `turn_result`, `stop` — только треды, созданные плагином, у которых
  профиль из записи плагина, из `pluginMetadata` и текущий профиль проекта
  входят в профили клиента;
- `updates` — только владелец (`method_not_allowed`).

Без заголовка запрос — владельца, как раньше (голосовой путь через
mcp-gateway). На CT клиента задаёт SSH-ключ: forced command
`bb-dispatch --client <id>` подписывает секретом
`~/.config/home-dispatcher/clients/<id>.hmac`
(`projects/home/proxmox/bb/README.md`).

## Формат запроса и ответа

Запрос: ровно `{"method": "...", "params": {...}}`, лишние поля отклоняются.

Успех:

```json
{ "ok": true, "result": { "...": "..." }, "speech": "короткая русская фраза" }
```

Отказ метода (валидация, лимит, чужой профиль):

```json
{ "ok": false, "code": "profile_mismatch", "speech": "Проект относится к профилю «personal», а не «work»." }
```

`speech` — всегда ≤160 символов, без markdown. Ошибки транспорта и схемы
возвращают HTTP 400/401/413/503; отказы методов — HTTP 200 с `ok: false`,
чтобы голосовой путь мог их озвучить.

## Методы

### `targets`

Без параметров. Отдаёт проекты из `profiles`, машину исходника, статус
машины, политику профиля и разрешённых провайдеров с моделями и уровнями
reasoning:

```json
{
  "projects": [
    {
      "projectId": "proj_...",
      "name": "Project",
      "profile": "work",
      "policy": { "providers": ["cli-agent"], "machines": null },
      "machine": { "hostId": "host_...", "name": "Mac", "status": "connected", "online": true },
      "providers": [
        {
          "providerId": "cli-agent",
          "displayName": "CLI agent",
          "models": [
            {
              "model": "model-a",
              "displayName": "Model A",
              "defaultReasoningLevel": "medium",
              "reasoningLevels": ["low", "medium", "high"]
            }
          ]
        }
      ]
    }
  ]
}
```

Политика — эффективная, из `profiles`: `providers: null` или `machines: null`
означает отсутствие ограничения.

### `status`

`{ "limit": 10, "profile"?: "personal", "recentHours"?: 24 }` (limit 1–100,
recentHours 1–168). Фильтры по профилю и окну применяются до `limit`, архивные
и удалённые треды не входят. Возвращает треды: id, title, project, profile,
machine, status, `updatedAt`, `runtimeSeconds` (для активных — от последнего
`turn/started`, иначе `null`). Статус `waiting` — у простаивающего треда есть
pending interaction (ждёт владельца). С `recentHours` остаются занятые
(работают или ждут) и обновлённые за окно. Занятые идут первыми, затем по
`updatedAt`.

У каждого треда есть `compact` — состояние автосжатия для отладки:
`turnsSinceCompaction`, `lastCompactionAt`, `lastCompactionReason`
(`nightly`/`turns`/`context`), `lastCompactionStatus`
(`requested`/`completed`/`failed`), `pendingReminder`, `compactionPending`.
Рядом, на верхнем уровне, `compaction` повторяет действующие настройки
(`at`, `afterTurns`, `atContextPercent`, `dispatcherThreadId`).

### `validate_spawn`

`{ profile, projectId, providerId, model, reasoningLevel }`.

Проверяет: проект принадлежит профилю; провайдер разрешён профилем
(`profilePolicy.providers`); машина проекта разрешена профилем
(`profilePolicy.machines`, `null` = любая); провайдер доступен на машине;
модель есть в каталоге; уровень reasoning поддерживается моделью; машина
online; число активных тредов плагина меньше `workerLimit`. Возвращает
`ok: true` и `result`, либо `ok: false` с кодом и `speech`.

Коды: `profiles_unavailable`, `profile_not_found`, `project_not_found`,
`profile_mismatch`, `provider_not_allowed`, `machine_not_allowed`,
`machine_missing`, `machine_offline`, `provider_unavailable`,
`model_not_found`, `reasoning_not_supported`, `thread_limit`, `bad_settings`.

### `spawn`

Те же поля плюс `title`, `prompt`, `idempotencyKey`.

`machine` (необязательно, у `validate_spawn` и `spawn`) — id или имя машины.
`threads.spawn` машину не выбирает (берёт машину источника проекта), поэтому
поле — проверка: машина проекта другая — `machine_mismatch`, не в сети —
`machine_offline`; тред на другом хосте не создаётся.

Повторяет `validate_spawn`, создаёт **видимый** тред с явным title,
`permissionMode` (всегда передаётся явно; по умолчанию `auto`, `full`
запрещён настройкой) и `pluginMetadata` (`dispatcher`, `idempotencyKey`,
`profile`, `projectId`), помечая его как созданный плагином. В конец prompt
добавляется:

```text
---
В конце каждого ответа добавляй отдельной строкой:
🔊 <1–2 фразы для озвучивания по-русски>. Если ждёшь ответа владельца,
🔊-строка заканчивается вопросом со знаком «?»; если ответ не нужен — без
вопросительного знака в конце.
```

Вопросительный знак в конце 🔊-строки важен: голосовой путь объявляет её
через `assist_satellite.start_conversation` и оставляет микрофон открытым
только для вопроса.

Идемпотентность: повтор с тем же ключом и теми же параметрами возвращает тот
же `threadId` и `idempotent: true`; тот же ключ с другими параметрами —
`idempotency_conflict`. Одновременные запросы с одним ключом сериализуются
внутри процесса.

### `send`

`{ threadId, text, idempotencyKey }`.

Разрешён только в треды, созданные плагином, и в `dispatcherThreadId`.
Возвращает `afterSeq` (последний seq перед отправкой), `requestSeq`/`requestId`
события `client/turn/requested` (если ход уже начался), `delivery`,
`compactFirst`, `compactTrigger` (`turns`/`context`, иначе `null`) и
`reminder: true`, если к тексту добавлено напоминание роли. `afterSeq` —
курсор для `turn_result`. Решение о сжатии принимается до отправки; состояние
счётчика сохраняется только после успешного `threads.send`.

### Автосжатие диспетчера

Постоянный тред-диспетчер живёт неделями, и встроенное автосжатие провайдера
может сработать посреди голосового хода. Плагин сжимает контекст заранее и
только в простое.

**Ночью.** Плагин регистрирует расписание bb `dispatcher-compaction` с cron
`* * * * *`; на каждом тике `backgroundTick` проверяет, что локальное время
достигло `compactAt`, и что за текущие сутки сжатие ещё не запрашивалось.
Если тред `idle` (или `error`) и не ждёт ответа на interaction, плагин
вызывает `threads.compact` и запоминает seq запроса. Занятый тред
пропускается без прерывания хода и повторяется на следующем тике. Сервер,
простоявший всю ночь, догоняет сжатие на первом тике после запуска. После
запроса ожидается событие `thread/compacted`; только оно считается успехом и
сбрасывает счётчик реплик.

**По порогу.** Каждый `send` в тред увеличивает счётчик в `kv`. Если тред
простаивает, следующий `send` при `turnsSinceCompaction >= compactAfterTurns`
уходит с `compactFirst: true` и `mode: "auto"` (SDK запрещает `compactFirst`
вместе с `mode: "steer"`). Если SDK отдаёт замер контекста
(`threads.context` → `usage.usedTokens` / `modelContextWindow`), решение
принимается по `compactAtContextPercent`, а счётчик используется только как
запасной вариант. Занятый тред получает обычную отправку без компакции, а
счётчик сохраняется.

**Напоминание.** После успешной компакции ровно одно следующее сообщение
дополняется `dispatcherReminder`. При `compactFirst` компакция выполняется до
доставки этого же сообщения, поэтому напоминание добавляется к нему.

**Пока компакция идёт**, новый prompt отправляется с `mode: "queue"`, чтобы не
вклиниться в ход сжатия; если событие `thread/compacted` не пришло за 15
минут, ожидание снимается. После свежей компакции действует 10-минутный
cooldown, чтобы устаревший замер контекста не вызвал повторное сжатие.

### `stop`

`{ threadId, children? }`. Останавливает тред (`threads.stop`, как `bb thread stop`).
С `children: true` затем останавливает работающие треды, у которых
`parentThreadId` или `lifecycleOwnerThreadId` равен `threadId`, и возвращает
их id в `children`.
Разрешён для тредов плагина и `dispatcherThreadId`; для клиента — с
проверкой профиля. Если у SDK нет `threads.stop` — `stop_unsupported`.

### `compact`

`{ threadId, atContextPercent }` (1–100). Права — как у `stop` для клиента.
Если тред простаивает (`idle`/`error`, без pending interaction) и замер
`threads.context` не ниже порога — `threads.compact`. Ответ: `compacted`,
`reason` (`requested`, `busy`, `below_threshold`, `no_usage`, `refused`,
`gone`), `contextPercent`.

### `turn_result`

`{ threadId, afterSeq }`.

Читает события **после** `afterSeq`, находит первый `client/turn/requested`,
затем `turn/completed` после него. Это корреляция именно этого хода, а не
«предыдущего ответа»: ответы параллельных/прошлых ходов не подмешиваются.

Статусы: `running`, `idle`, `failed`, `waiting_input`. Для завершённого хода
возвращает `spoken` — строку после `🔊` (последнюю в ответе), иначе `null`;
`text` — первые ~200 символов без markdown; `requestSeq`, `completedSeq`,
`threadId`, `ref`, `tail` — последние 2000 символов ответа без очистки (для
маркерных строк отчёта). Если `🔊` нет, `spoken: null`, а `speech` = «Готово.».
Если агент ждёт ответа на interaction — `waiting_input`.

### `updates`

`{ afterSeq?, waitSeconds? }`. Тред всегда — настроенный `dispatcherThreadId`;
id треда от вызывающего не принимается. Возвращает `{cursor, items}`:

- `items` — завершённые ходы (`turn/completed` после `afterSeq`), чей
  `client/turn/requested` имеет `initiator` `system` или `agent`. Ходы
  владельца (`initiator: "user"` — голос и текст из UI) не возвращаются;
  ходы без строки `🔊` пропускаются. У элемента `{seq, spoken, completedAt}`,
  где `seq` — seq события `turn/completed`, `spoken` — та же последняя
  `🔊`-строка, что у `turn_result`, а `completedAt` — `createdAt` этого события
  в мс epoch: прокси по нему отбрасывает ответы старше своего TTL.
- `cursor` — последний seq событий треда диспетчера; прокси всегда сдвигает
  на него свой курсор, поэтому пропущенные ходы не переигрываются.
- без `afterSeq` — bootstrap: сразу отдаёт текущий `cursor` и пустой `items`,
  история не переигрывается.
- с `afterSeq` — long-poll до `waitSeconds` (1–25, по умолчанию 0 — одна
  проверка); возвращается сразу, как только появился хотя бы один элемент.

Для озвучивания этот метод использует только голосовой прокси: с включённой
очередью он ставит каждый ответ в durable `voice-work`, а потребитель ждёт
рабочий профиль; без очереди — объявляет только в рабочем профиле.

## Контракт полей

Схема плагина строгая: неизвестное поле в `params` — `invalid_request`, а
обязательные поля проверяются отдельно. Единственный источник правды —
`contract/params.json` (метод → `required`/`optional`):

- `lib/schema.js` держит ту же таблицу в `METHOD_PARAMS` и валидирует по ней;
  `tests/contract.test.js` падает, если таблица и фикстура разошлись.
- Шлюз `solutions/mcp-gateway` сериализует только поля из фикстуры:
  Rust-типы `SpawnRequest`/`SendRequest` и golden-фикстуры
  `crates/mcp-gateway/tests/contract.rs` фиксируют набор полей. Например, `validate_spawn` принимает
  только target-поля: `title`, `prompt` и `idempotencyKey` есть лишь у
  `spawn`.

Поле добавляется или убирается в фикстуре, `schema.js` и шлюзе одним
изменением; CI-юнит `mcp-gateway` перезапускается при изменении фикстуры.

## Безопасность и границы

- Наружу открыт только этот маршрут с token+HMAC; API bb не публикуется.
- Клиент экземпляра видит и меняет только треды своих профилей; список
  профилей хранится в плагине, а не приходит в запросе.
- Нет методов для терминалов, файлов, удаления, архивации, установки
  плагинов, произвольных `bb`-команд.
- `send` не может писать в произвольный тред; `spawn` не принимает
  произвольную машину — только машину исходника проекта, и только если она
  разрешена профилю в `profiles`.
- Лимит одновременных тредов и лимит тела защищают от случайного «размножения»
  и раздутых запросов.
- Prompt и текст сообщений не пишутся в лог; логируются только method,
  project/thread id, idempotency key и исход.
- Секрет HMAC и токен bb не хранятся в репозитории.

## Разработка и проверки

```bash
node --test solutions/bb-home-dispatcher/tests/*.test.js
bb plugin build solutions/bb-home-dispatcher
```

CI-юнит `bb-home-dispatcher` в `platform/ci/units.mjs` запускает тесты на
pinned Node без npm-зависимостей. Сборка плагина выполняется `bb plugin build`
(сборщик bb), `dist/` в Git не коммитится.

## Использованные API bb

- `bb.background.schedule(name, cron, fn)` — расписания плагина; cron
  разбирается `cron-parser` в локальной зоне сервера, статус и следующий
  запуск видны в `bb plugin list`.
- `threads.stop({ threadId })` — остановка треда (метод `stop`); наличие
  проверяется в рантайме.
- `threads.compact({ threadId })` — ставит тот же `/compact`-ход, что
  `bb thread compact`; требует `idle`/`error` и провайдера с ручной
  компакцией, иначе 409 `invalid_request`.
- `threads.send({ compactFirst: true, mode })` — сжатие перед доставкой;
  несовместимо с `mode: "steer"` и `sendAt`.
- `threads.context({ threadId })` → `{ usage: { usedTokens,
  modelContextWindow, estimated } | null }` — последний сохранённый замер
  контекста без запуска запроса к провайдеру.
- Событие `thread/compacted` — подтверждение завершённой компакции.

## Открытые вопросы к SDK

- `turn/completed` не содержит `turnId`/`requestId`, поэтому корреляция идёт по
  seq (`afterSeq` → `client/turn/requested` → `turn/completed`). При
  параллельных ходах в одном треде это работает для последовательных
  отправок; для одновременных steer'ов нужен `turnId` в событии.
- У `threads.spawn` нет отдельного параметра «машина» для
  `project-default`; машина определяется источником проекта. Это совпадает с
  проверкой `machine online`, но не позволяет выбрать другую машину.
