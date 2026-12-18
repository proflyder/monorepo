# agent-host: деплой экземпляров

Код сервиса — [`solutions/agent-host`](../../../../solutions/agent-host/README.md).
Здесь чарт, Flux base и overlay экземпляров: `work` (рабочий, cli-stream,
Telegram) и `personal` (личный, cli-rpc, MCP к HA, Music Assistant и infra,
личный Telegram-бот, голос колонки и вкладка «Личный» приложения).

| Что | Где |
|---|---|
| Чарт | [`chart/`](chart): всё имя выводится из `instance` (`agent-host-<instance>`) |
| Base | [`flux/base/`](flux/base): namespace `agent-host-${AGENT_HOST_INSTANCE}`, `SecretStore`, `ExternalSecret` (`telegram`, `api`, `bb-ssh`), `HelmRelease` |
| Overlay `work` | [`work/`](work): values чарта и конфиг экземпляра `work/instance/{agent.yaml,persona.md}` как ConfigMap |
| Overlay `personal` | [`personal/`](personal): конфиг, persona, context, промпты каналов и навыки; `configItems` раскладывает их по каталогам; `ExternalSecret` MCP-токенов |
| Flux | `app-agent-host-work` и `app-agent-host-personal` в `flux/cluster/apps.yaml`, `AGENT_HOST_INSTANCE=<instance>` |
| Образ | `ghcr.io/proflyder/agent-host`, Bazel `//solutions/agent-host:agent-host_image`, pin `AGENT_HOST_IMAGE` |
| Секреты | `secret/k8s/agent-host-<instance>/*`, только роль `agent-host-<instance>-eso`; `work`: `{telegram,api,workspace,mcp-env,bb-ssh}`, `personal`: `{telegram,api,mcp,bb-ssh}` |
| Данные | PVC `agent-host-<instance>-data` (`local-retain`, `helm.sh/resource-policy: keep`) |
| Бэкап | ночной vzdump VM K3s, как у остальных `local-retain` томов |

## Как устроен под

- Один контейнер `agent-host serve --config /etc/agent-host/agent.yaml`,
  UID 65532, корень только для чтения, без токена ServiceAccount, Pod
  Security `restricted`.
- `/data` — PVC: `state_dir` экземпляра, SQLite сессий, `HOME` и каталог
  настроек CLI (`/data/home`, `/data/cli-config`), которые требует валидатор
  гарантий.
- Учётные данные CLI: штатный вход CLI один раз, интерактивно в поде
  (`agent-host login`). CLI сам хранит и обновляет их в
  `/data/cli-config/.credentials.json` на PVC; agent-host их не читает и
  ничего не передаёт CLI. Процесс работает с `umask 077`, каталог настроек
  создаётся с правами 0700. После рестарта пода учётка остаётся: она на PVC.
  Обновление токена CLI делает под собственной блокировкой (lock-файл в
  каталоге настроек, повтор при занятой блокировке), поэтому одновременные
  процессы CLI одного экземпляра файл не портят.
- Состояние входа: `GET /health` → `"login": "ok" | "required"` и
  `"auth": {"cli": ..., "mcp": {"<server>": "connected" | "needs_auth" |
  "failed"}}`. `required` — файла учётки нет или ход завершился ошибкой входа
  после последнего изменения файла. Первая ошибка входа и первый `needs_auth`
  MCP-сервера приходят владельцу в бот одним сообщением; панель ассистента
  в приложении показывает то же в разделе «Голос» → «Вход».
- Сеть: default-deny, DNS к kube-dns и TCP 443 в публичные адреса (частные
  диапазоны исключены). Домены ограничивает CONNECT-прокси внутри agent-host
  на `127.0.0.1:3128`: CLI и Telegram-клиент ходят через него, разрешены
  только `egress.allow_hosts` из `work/instance/agent.yaml` (хосты API, входа
  и обновления токена CLI по официальной документации и `api.telegram.org`).
  Необязательный трафик CLI выключен переменными в `process.env`.
- Наблюдения (`watches`) объявляет оверлей workspace. `work/instance/agent.yaml`
  задаёт механику: `account_connectors` (каналы наблюдений с `connectors`
  запускаются без строгого MCP-конфига, allowlist прежний) и
  `cli_config_files` (workspace доверенный для неинтерактивного CLI).
  Подробно — [`WATCHES.md`](../../../../solutions/agent-host/WATCHES.md).
- Треки: `tracks` в `work/instance/agent.yaml` (MCP `tracks` на
  `127.0.0.1:8651`, закреплённая сессия «Треки», `/sync` в боте; SQLite
  `/data/tracks.sqlite`). Политика записи `write_tools` и имена
  инструментов коннекторов — только в оверлее workspace. Оверлей
  объявляет:
  - `write_tools.deny` — все инструменты коннекторов аккаунта, которые
    отправляют, планируют, создают черновики, канвасы и реакции, и
    записывающие инструменты трекера задач (точными именами или шаблонами
    сервера);
  - `write_tools.allow_in.action:reply` — инструмент отправки сообщения
    (кнопка «Отправить» предложенного ответа);
  - `write_tools.allow_in.watch:<id>.poll` — только для наблюдения, которому
    запись нужна в опросе;
  - `tracks.connectors` — шаблоны коннекторов для ходов треков и отправки
    ответа из карточки трека;
  - наблюдение обновления треков (`tools: ["mcp__tracks__*"]` не нужен —
    разрешён всем каналам, `connectors` — источники) с промптом сверки
    открытых треков и, по желанию, `reply` в элементах наблюдений.
- Вход в API (`:8642`) открыт только смоук-подам этого релиза.
- Смоук: Helm `post-install,post-upgrade` Job из того же образа,
  `agent-host smoke` — `GET /health`, затем короткий chat completion с
  bearer-ключом. Если `login: required`, ход пропускается и смоук успешен с
  предупреждением, поэтому первый деплой до входа не откатывается.
  Лимит провайдера (usage/rate limit) тоже не откатывает деплой: смоук
  успешен с событием `smoke_degraded` (`reason: provider_quota`), без
  повторов completion. Провал
  смоука откатывает `HelmRelease` (`upgrade.remediation.strategy: rollback`).

## Ручные шаги владельца

До первого merge (без них под не стартует):

1. **Telegram-бот.** В @BotFather: `/newbot`, имя и username, сохранить
   токен. `/setjoingroups` → Disable, `/setprivacy` → Enable. Свой числовой id
   узнать у @userinfobot.
2. **Ключ API.** `openssl rand -hex 32`.
3. **Записать секреты** в OpenBao через `operator-kv` (GET → merge → POST с
   `options.cas`, как в `docs/SECRETS.md`):
   - `secret/k8s/agent-host-work/telegram`: `token`, `owner_id`;
   - `secret/k8s/agent-host-work/api`: `key`.
   Затем `mise run vault:sync`, чтобы копия в Vaultwarden обновилась.
4. **Политики OpenBao.** Роль `agent-host-work-eso`, её политика и `deny` в
   `k8s-read` и secrets-gateway создаются
   `projects/home/kubernetes/openbao/configure.py`. Его запускает человек с
   admin-токеном (раздел «Настройка» в
   [`openbao/README.md`](../openbao/README.md)); политику secrets-gateway —
   по [`secrets-gateway/README.md`](../secrets-gateway/README.md).
5. Merge PR. CI собирает образ, коммит в `deploy/home-apps` ставит
   `AGENT_HOST_IMAGE`, Flux применяет `app-agent-host-work`. Смоук пройдёт с
   предупреждением `login required`.

После первого деплоя — вход CLI (один раз):

6. `mise run kubectl -- -n agent-host-work exec -it deploy/agent-host-work -- agent-host login --config /etc/agent-host/agent.yaml`
7. CLI печатает ссылку. Открыть её в браузере на своей машине, войти рабочей
   учёткой, скопировать показанный код и вставить его в терминал после
   `Paste code here`. Команда завершается JSON `{"login":"ok"}`.
8. Проверка: `/health` отдаёт `"login": "ok"`, бот отвечает в Telegram.

Перелогин (смена учётки, отозванная сессия, `login: required` в health,
уведомление бота или «Нужен вход» в приложении) — любым из трёх способов:

- **Telegram:** `/login` в боте. Бот присылает ссылку и код устройства, код
  подтверждения (если CLI его просит) отправляется ответным сообщением. Бот
  завершает «Вход выполнен» или «Вход не выполнен». `/login <server>` — вход
  MCP-сервера, если у него есть неинтерактивный вход (`login.args` в
  `mcp_servers`); иначе бот подскажет следующий способ.
- **`mise run assistant:login <instance>`** с рабочей машины — шаги 6–7 без
  ручного `kubectl` (`work` или `personal`).
- **`mise run assistant:cli <instance>`** — интерактивный CLI в поде с тем
  же окружением, что у ходов (каталог настроек и `HOME` на PVC,
  egress-прокси, рабочая папка — workspace, MCP канала сессий; другой канал —
  `--channel <name>`). Нужен для MCP-серверов, где вход возможен только
  через браузер с редиректом на localhost: войти командой CLI изнутри
  сессии. Режима пропуска прав нет.

Обе mise-задачи ходят в кластер через `mise run kubectl` (kubeconfig дома
из OpenBao и туннель), не через текущий контекст `kubectl`. Новый вход перезаписывает
учётку в том же каталоге, отдельный выход не нужен. Уже запущенный тёплый
процесс CLI может держать прежнюю сессию до простоя; `/new` в Telegram
начинает разговор в новом процессе сразу.

## Workspace и треды bb (`work`)

Рабочее содержимое экземпляра `work` (инструкции, MCP-серверы, политика
инструментов, промпты, навыки, домены egress, проект bb по умолчанию) в этом
репозитории не хранится: оно в отдельном git-репозитории-workspace и в
секретах. Механика и контракт оверлея —
[`solutions/agent-host/README.md`](../../../../solutions/agent-host/README.md)
(«Workspace», «Оверлей workspace», «Треды bb»).

| Что | Где в поде | Откуда |
|---|---|---|
| URL, read-only токен и ветка workspace | env `AGENT_HOST_WORKSPACE_URL`/`_TOKEN`/`_BRANCH` (только у agent-host, CLI их не получает) | `k8s/agent-host-work/workspace#url,token,branch` → `agent-host-workspace` |
| Значения заголовков MCP | файлы `/run/secrets/agent-host/mcp-env/<KEY>` → окружение CLI | `k8s/agent-host-work/mcp-env` целиком (`dataFrom.extract`) → `agent-host-mcp-env` |
| Ключ моста bb | `/run/secrets/agent-host/bb-ssh/{id_ed25519,known_hosts}` | `k8s/agent-host-<instance>/bb-ssh` → `agent-host-bb-ssh` (оба экземпляра) |
| Адрес моста | env `BB_SSH_ADDR=${BB_CT_IP}:22` | `flux-app-settings` |

Клон — `/data/workspace` на PVC. git ходит напрямую (публичный 443 открыт
NetworkPolicy), CLI — через egress-прокси; домены MCP из оверлея прокси
пропускает по `egress_hosts`. SSH к CT 103 — отдельное правило NetworkPolicy
`${BB_CT_IP}/32:22` у обоих экземпляров. Встроенный MCP `bb` слушает
`127.0.0.1:8650`, CLI ходит к нему мимо прокси (`NO_PROXY`).

Изменённый оверлей применяется перезапуском процесса, когда нет активных
ходов (рестарт контейнера, PVC и вход CLI сохраняются). Состояние —
`GET /health` → `instance.workspace`, `instance.overlay`.

### Ручные шаги до merge

1. **Репозиторий-workspace.** Read-only токен только на чтение содержимого
   этого репозитория. В корне — `CLAUDE.md`/`AGENTS.md`, оверлей
   `.agent-host/instance.yaml` (формат — README agent-host).
2. **OpenBao** через `operator-kv` (GET → merge → POST с `options.cas`):
   - `secret/k8s/agent-host-work/workspace`: `url` (HTTPS без учётных данных),
     `token`;
   - `secret/k8s/agent-host-work/mcp-env`: по ключу на каждую переменную,
     на которую ссылается оверлей (`${KEY}`); имена `[A-Z_][A-Z0-9_]*`;
   - `secret/k8s/agent-host-work/bb-ssh` и
     `secret/k8s/agent-host-personal/bb-ssh`: `id_ed25519` (новый ключ
     `ssh-keygen -t ed25519 -N ''` на экземпляр), `known_hosts`
     (`ssh-keyscan -t ed25519 <CT 103>`, сверить отпечаток).
   Затем `mise run vault:sync`.
3. **CT 103** (под `bb`, `umask 077`), для каждого экземпляра `<i>` из
   `work`, `personal`:
   - секрет клиента `openssl rand -hex 32` →
     `/home/bb/.config/home-dispatcher/clients/agent-host-<i>.hmac`;
   - `install-bb.sh --dispatch-pubkey <i>.pub --dispatch-from <K3s-узел>
     --dispatch-client agent-host-<i>` (строка `authorized_keys` с
     `command="/usr/local/bin/bb-dispatch --client agent-host-<i>"`);
   - обновить плагин `home-dispatcher` и настроить клиентов одним
     JSON: `bb plugin config home-dispatcher set clients
     '{"agent-host-work":{"secret":"…","profiles":["work"]},"agent-host-personal":{"secret":"…","profiles":["personal"]}}'`;
   - обновить `/usr/local/bin/bb-dispatch` из `projects/home/proxmox/bb`.
   У профиля `work` в `profiles` машиной должен быть разрешён только Mac
   (`bb profiles machines`), иначе треды могут уйти на другую машину.
4. Merge. Без секретов из шага 2 `ExternalSecret` не готов, и Flux
   Kustomization экземпляра не проходит health check.

## Полный доступ внутри пода

Оба экземпляра идут с `guarantees.full_access: true`: `personal` —
`approvalPolicy: never`, `sandbox: danger-full-access`, все встроенные
инструменты; `work` — `--permission-mode bypassPermissions` без `--tools`,
во всех каналах и наблюдениях. Граница безопасности — под: Telegram только
владельца, egress allowlist и NetworkPolicy, свои namespace и PVC, нет
токена serviceaccount и RBAC, конфиг `work` — только из оверлея workspace.
Цена: модель может прочитать всё смонтированное в под (токены MCP, учётку
CLI, ключ bb) и отправить на хосты из allowlist. Подробно —
[`solutions/agent-host`](../../../../solutions/agent-host/README.md)
(«Полный доступ»).

## Личный экземпляр (`personal`)

- Исполнитель `cli-rpc`, бинарник `/opt/agent-rpc-cli/bin/agent-rpc-cli`
  (`MODULE.bazel`, `agent_rpc_cli_linux_amd64`) и рядом его code-mode host
  (`agent_rpc_cli_code_mode_host_linux_amd64`, тот же релиз): функция
  `code_mode_host` включена в CLI по умолчанию, без файла падает каждый
  MCP-вызов. `process.feature_helpers` не даёт поду стартовать без него. Вход — штатный
  `login --device-auth`, учётка в `/data/cli-config/auth.json` на PVC.
- Каналы: `voice` (completions для голоса и HA-агента `conversation.assistant`,
  `effort: low`, закреплённая сессия «Колонка»), `app` (сессии приложения и
  закреплённая сессия «Алерты»), `telegram` (личный бот, `quote_context`:
  ответ цитатой на алерт попадает в ход вместе с текстом алерта, навыки
  `alert` и `report`; меню команд `/chats`, `/new`, `/cancel`, `/login` и
  команды CLI — [`solutions/agent-host`](../../../../solutions/agent-host/README.md)).
- MCP: `home` (HA `/api/mcp`), `music` (MA `/mcp/v1`), `infra` (mcp-gateway).
  Адрес HAOS подставляет Flux (`${HAOS_IP}` из `flux-app-settings`). HA
  отдаётся целиком, кроме записывающих время сценариев: частичные шаблоны
  оболочка разворачивает в точный список по `tools/list` сервера. Инструменты
  infra перечислены точными именами по группам mcp-gateway.
- Сеть: вход API — mcp-gateway и узел (voice-proxy в hostNetwork); выход —
  HAOS `:8123/:8095`, mcp-gateway `:8080`, публичный 443 через egress-прокси.
- Треды bb: встроенный MCP `bb` (набор `bb-threads` у каналов `app` и
  `telegram`) с клиентом `agent-host-personal`, плагин пускает только профиль
  `personal`. Голосовой канал ходит через инструменты `infra`.
- Содержимое (persona, context, промпты, навыки `report` и `alert`) живёт
  только в `personal/instance`.
- Дайджест: наблюдение `digest` каждый день в 09:00 Asia/Almaty, сессия
  «Дайджест», канал `news` без MCP-серверов (только веб-поиск CLI,
  `web_search="live"` в аргументах исполнителя). Один элемент в день
  (`key: digest-<дата>`): 5–10 пунктов по-русски с названием источника,
  ссылки — только в `links` карточки. Темы — список `topics` в промпте
  наблюдения, пустой — все темы IT.

### Первичная настройка экземпляра

1. `openssl rand -hex 32` — ключ API личного экземпляра.
2. OpenBao через `operator-kv` (GET → merge → POST с `options.cas`):
   - `secret/k8s/agent-host-personal/api`: `key`;
   - `secret/k8s/agent-host-personal/telegram`: `token`, `owner_id` — токен
     личного бота и id владельца;
   - `secret/k8s/agent-host-personal/mcp`: `home_token` (новый long-lived
     токен HA), `music_token` (новый токен MA), `infra_token` (значение
     `k8s/home-assistant/mcp-gateway-auth#token`);
   - `secret/k8s/home-assistant/assistant-keys`: `work` (=
     `agent-host-work/api#key`), `personal` (= ключ из шага 1).
   Затем `mise run vault:sync`.
3. `configure.py` с admin-токеном: роль `agent-host-personal-eso` и deny в
   `k8s-read`/secrets-gateway (как для `work`).
4. Merge. Flux поднимает `app-agent-host-personal`; смоук пройдёт с
   `login required`.
5. Вход: `mise run kubectl -- -n agent-host-personal exec -it deploy/agent-host-personal -- agent-host login --config /etc/agent-host/agent.yaml`,
   открыть ссылку, ввести код. Проверка: `/health` → `"login": "ok"`.

### Голос, HA и алерты

Маршрут `personal` в `assistant-routes.yaml` и запись `personal` в
`assistants.yaml` релиза `runtime` указывают на этот экземпляр (решение 75 в
`docs/DECISIONS.md`); Telegram-поллер личного бота — только здесь. Один поллер
на токен обеспечивает порядок Flux: `app-agent-host-personal` зависит от
`app-voice-runtime`, а тот готов только после того, как voice-proxy занял
host-порт 8643.

Секреты рядом с экземпляром (OpenBao, `operator-kv`, затем
`mise run vault:sync`):

- `secret/k8s/home-assistant/assistant-telegram`: `token`, `owner_id` —
  копия `secret/k8s/agent-host-personal/telegram` (отправитель алертов и
  отчётов);
- `secret/k8s/home-assistant/ha-service-token`: `token` — HA-токен
  голосового контура.

В HA сущность разговорного агента — `conversation.assistant`, её использует
pipeline «Рикардо» и intent-скрипты.

Проверка после выката: `/health` личного экземпляра, голос колонки в личном
профиле (ответ в закреплённой сессии «Колонка» приложения), вкладка «Личный»,
ответ боту в Telegram и ответ цитатой на алерт.

## Откат

Revert коммита `deploy/home-apps`, который поменял `AGENT_HOST_IMAGE`; Flux
вернёт прежний дайджест. Неудачный смоук откатывает релиз сам. PVC с
`resource-policy: keep` переживает и откат, и удаление релиза.

## Заметки к коду

- `test_chart.py` рендерит чарт через `helm template` и проверяет Flux base и
  overlay по файлам; валидность `work/instance/agent.yaml` проверяет
  `//solutions/agent-host/crates/agent-host:runner_tests`.
- Новый экземпляр: каталог overlay рядом с `work/`, Flux Kustomization с
  `AGENT_HOST_INSTANCE=<имя>`, имя в `ISOLATED_AGENT_HOST_INSTANCES`
  (`openbao/configure.py`), исключение в `ClusterSecretStore` и `deny` в
  secrets-gateway.
