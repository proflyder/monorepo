# agent-host: деплой экземпляров

Код сервиса — [`solutions/agent-host`](../../../../solutions/agent-host/README.md).
Здесь чарт, Flux base и overlay экземпляров. Сейчас развёрнут один экземпляр,
`work`.

| Что | Где |
|---|---|
| Чарт | [`chart/`](chart): всё имя выводится из `instance` (`agent-host-<instance>`) |
| Base | [`flux/base/`](flux/base): namespace `agent-host-${AGENT_HOST_INSTANCE}`, `SecretStore`, три `ExternalSecret`, `HelmRelease` |
| Overlay `work` | [`work/`](work): values чарта и конфиг экземпляра `work/instance/{agent.yaml,persona.md}` как ConfigMap |
| Flux | `app-agent-host-work` в `flux/cluster/apps.yaml`, `AGENT_HOST_INSTANCE=work` |
| Образ | `ghcr.io/proflyder/agent-host`, Bazel `//solutions/agent-host:agent-host_image`, pin `AGENT_HOST_IMAGE` |
| Секреты | `secret/k8s/agent-host-work/{telegram,api,cli}`, только роль `agent-host-work-eso` |
| Данные | PVC `agent-host-work-data` (`local-retain`, `helm.sh/resource-policy: keep`) |
| Бэкап | ночной vzdump VM K3s, как у остальных `local-retain` томов |

## Как устроен под

- Один контейнер `agent-host serve --config /etc/agent-host/agent.yaml`,
  UID 65532, корень только для чтения, без токена ServiceAccount, Pod
  Security `restricted`.
- `/data` — PVC: `state_dir` экземпляра, SQLite сессий, `HOME` и каталог
  настроек CLI (`/data/home`, `/data/cli-config`), которые требует валидатор
  гарантий.
- Токен входа CLI — Secret `agent-host-cli`, смонтирован файлом
  `/run/secrets/agent-cli/token` (0400). agent-host читает его только при
  запуске CLI и кладёт в окружение дочернего процесса (`process.env_files`);
  в окружении самого пода токена нет.
- Сеть: default-deny, DNS к kube-dns и TCP 443 в публичные адреса (частные
  диапазоны исключены). Домены ограничивает CONNECT-прокси внутри agent-host
  на `127.0.0.1:3128`: CLI и Telegram-клиент ходят через него, разрешены
  только `egress.allow_hosts` из `work/instance/agent.yaml` (хосты API, входа
  и обновления токена CLI по официальной документации и `api.telegram.org`).
  Необязательный трафик CLI выключен переменными в `process.env`.
- Вход в API (`:8642`) открыт только смоук-подам этого релиза.
- Смоук: Helm `post-install,post-upgrade` Job из того же образа,
  `agent-host smoke` — `GET /health` и короткий chat completion с bearer-ключом.
  Провал смоука откатывает `HelmRelease` (`upgrade.remediation.strategy: rollback`).

## Ручные шаги владельца (до первого merge)

Без секретов под не стартует, а смоук падает. Порядок:

1. **Telegram-бот.** В @BotFather: `/newbot`, имя и username, сохранить
   токен. `/setjoingroups` → Disable, `/setprivacy` → Enable. Свой числовой id
   узнать у @userinfobot.
2. **Токен входа CLI.** На своей машине с установленным CLI той же версии,
   что в образе, выполнить его команду выпуска долгоживущего токена для
   неинтерактивного запуска (для CLI со stream-json — `setup-token`) под
   рабочей подпиской. Токен живёт около года; дату записать в напоминания.
3. **Ключ API.** `openssl rand -hex 32`.
4. **Записать секреты** в OpenBao через `operator-kv` (GET → merge → POST с
   `options.cas`, как в `docs/SECRETS.md`):
   - `secret/k8s/agent-host-work/telegram`: `token`, `owner_id`;
   - `secret/k8s/agent-host-work/api`: `key`;
   - `secret/k8s/agent-host-work/cli`: `token`.
   Затем `mise run vault:sync`, чтобы копия в Vaultwarden обновилась.
5. **Политики OpenBao.** Роль `agent-host-work-eso`, её политика и `deny` в
   `k8s-read` и secrets-gateway создаются
   `projects/home/kubernetes/openbao/configure.py`. Его запускает человек с
   admin-токеном (раздел «Настройка» в
   [`openbao/README.md`](../openbao/README.md)); политику secrets-gateway —
   по [`secrets-gateway/README.md`](../secrets-gateway/README.md).
6. Merge PR. CI собирает образ, коммит в `deploy/home-apps` ставит
   `AGENT_HOST_IMAGE`, Flux применяет `app-agent-host-work`. Проверка —
   ответ бота в Telegram и зелёный смоук в событиях `HelmRelease/agent-host-work`.

Смена токена CLI: записать новый `token` в `secret/k8s/agent-host-work/cli`.
ESO обновит Secret в течение часа, kubelet — файл в поде; следующий запуск
CLI возьмёт новый токен без рестарта. Тёплый процесс подхватит его после
простоя или `/new`.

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
