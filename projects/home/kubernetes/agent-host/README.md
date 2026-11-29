# agent-host: деплой экземпляров

Код сервиса — [`solutions/agent-host`](../../../../solutions/agent-host/README.md).
Здесь чарт, Flux base и overlay экземпляров: `work` (рабочий, cli-stream,
Telegram) и `personal` (личный, cli-rpc, MCP к HA, Music Assistant и infra,
личный Telegram-бот, голос колонки и вкладка «Личный» приложения).

| Что | Где |
|---|---|
| Чарт | [`chart/`](chart): всё имя выводится из `instance` (`agent-host-<instance>`) |
| Base | [`flux/base/`](flux/base): namespace `agent-host-${AGENT_HOST_INSTANCE}`, `SecretStore`, два `ExternalSecret`, `HelmRelease` |
| Overlay `work` | [`work/`](work): values чарта и конфиг экземпляра `work/instance/{agent.yaml,persona.md}` как ConfigMap |
| Overlay `personal` | [`personal/`](personal): конфиг, persona, context, промпты каналов и навыки; `configItems` раскладывает их по каталогам |
| Flux | `app-agent-host-work` в `flux/cluster/apps.yaml`, `AGENT_HOST_INSTANCE=work` |
| Образ | `ghcr.io/proflyder/agent-host`, Bazel `//solutions/agent-host:agent-host_image`, pin `AGENT_HOST_IMAGE` |
| Секреты | `secret/k8s/agent-host-work/{telegram,api,workspace,mcp-env,bb-ssh}`, только роль `agent-host-work-eso`; `bb-ssh` — у каждого экземпляра |
| Данные | PVC `agent-host-work-data` (`local-retain`, `helm.sh/resource-policy: keep`) |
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
- Вход в API (`:8642`) открыт только смоук-подам этого релиза.
- Смоук: Helm `post-install,post-upgrade` Job из того же образа,
  `agent-host smoke` — `GET /health`, затем короткий chat completion с
  bearer-ключом. Если `login: required`, ход пропускается и смоук успешен с
  предупреждением, поэтому первый деплой до входа не откатывается. Провал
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
   - обновить плагин `home-dispatcher` из этого PR и настроить клиентов одним
     JSON: `bb plugin config home-dispatcher set clients
     '{"agent-host-work":{"secret":"…","profiles":["work"]},"agent-host-personal":{"secret":"…","profiles":["personal"]}}'`;
   - обновить `/usr/local/bin/bb-dispatch` из `projects/home/proxmox/bb`.
   У профиля `work` в `profiles` машиной должен быть разрешён только Mac
   (`bb profiles machines`), иначе треды могут уйти на другую машину.
4. Merge. Без секретов из шага 2 `ExternalSecret` не готов, и Flux
   Kustomization экземпляра не проходит health check.

## Личный экземпляр (`personal`)

- Исполнитель `cli-rpc`, бинарник `/opt/agent-rpc-cli/bin/agent-rpc-cli`
  (`MODULE.bazel`, `agent_rpc_cli_linux_amd64`). Вход — штатный
  `login --device-auth`, учётка в `/data/cli-config/auth.json` на PVC.
- Каналы: `voice` (completions для голоса и HA-агента `conversation.assistant`,
  `effort: low`, закреплённая сессия «Колонка»), `app` (сессии приложения),
  `telegram` (личный бот, `quote_context`: ответ цитатой на алерт попадает в
  ход вместе с текстом алерта, навыки `alert` и `report`; `/chats`, `/new`).
- MCP: `home` (HA `/api/mcp`), `music` (MA `/mcp/v1`), `infra` (mcp-gateway).
  Адрес HAOS подставляет Flux (`${HAOS_IP}` из `flux-app-settings`). HA
  отдаётся целиком, кроме записывающих время сценариев: частичные шаблоны
  оболочка разворачивает в точный список по `tools/list` сервера. Инструменты
  infra перечислены точными именами по группам mcp-gateway.
- Сеть: вход API — mcp-gateway и узел (voice-proxy в hostNetwork); выход —
  HAOS `:8123/:8095`, mcp-gateway `:8080`, публичный 443 через egress-прокси.
- Треды bb: встроенный MCP `bb` (набор `bb-threads` у каналов `app` и
  `telegram`) с клиентом `agent-host-personal`, плагин пускает только профиль
  `personal`. Голосовой канал по-прежнему ходит через инструменты `infra`.
- Содержимое (persona, context, промпты, навыки `report` и `alert`) живёт
  только в `personal/instance`.

### Ручные шаги до merge PR 1

1. `openssl rand -hex 32` — ключ API личного экземпляра.
2. OpenBao через `operator-kv` (GET → merge → POST с `options.cas`):
   - `secret/k8s/agent-host-personal/api`: `key`;
   - `secret/k8s/agent-host-personal/telegram`: `token`, `owner_id` — токен
     личного бота и id владельца (читается только после cutover);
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

### Перевод личного ассистента (cutover)

Сделан одним PR (решение 75 в `docs/DECISIONS.md`): маршрут `personal` в
`assistant-routes.yaml` и запись `personal` в `assistants.yaml` указывают на
этот экземпляр, Telegram включён здесь, прежний ассистент выведен из релиза
`runtime`. Один поллер на токен обеспечивает порядок Flux:
`app-agent-host-personal` зависит от `app-voice-runtime`, а тот готов только
после того, как новый voice-proxy занял host-порт 8643, то есть прежний под
завершился.

Ручные шаги владельца до merge:

1. OpenBao через `operator-kv` (GET → merge → POST с `options.cas`):
   - `secret/k8s/home-assistant/assistant-telegram`: `token`, `owner_id` —
     копия `secret/k8s/agent-host-personal/telegram` (отправитель алертов и
     отчётов);
   - `secret/k8s/home-assistant/ha-service-token`: `token` — значение
     прежнего HA-токена голосового контура (тот, что был в старом env
     ассистента под ключом HA-токена).
   Затем `mise run vault:sync`.
2. Копия тома прежнего ассистента на узле K3s в `local-data/local/backups`
   (путь — решение 75).
3. В HA переименовать сущность разговорного агента в
   `conversation.assistant` (Настройки → Сущности) и проверить, что pipeline
   «Рикардо» использует её. Intent-скрипты из этого PR ссылаются на новое имя.

Проверка после выката: `/health` личного экземпляра, голос колонки в личном
профиле (ответ в «Колонке» приложения), вкладка «Личный» (чаты перенесены,
лог шлюза `chat_migrated`), ответ боту в Telegram и ответ цитатой на алерт.

Откат: revert PR (возвращает прежний workload); Telegram при откате может
кратко опрашиваться обоими, пока не перезапустится этот экземпляр.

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
