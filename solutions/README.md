# solutions

Горизонтальные переиспользуемые решения. Каждое solution — самостоятельный
компонент с собственным API/бинарником, но **без привязки к конкретному
проекту, базе или инстансу**.

| Solution | Язык | Назначение |
|---|---|---|
| `scheduler/` | Rust (`crates/scheduler`) | durable scheduler: alarms/reminders/timers как conveniences, SQLite outbox/queue, leases/ack, Connect unary + gRPC-Web по HTTP/1.1 (gRPC/h2c не отдаётся) |
| `ha-bridge/` | Rust (`crates/ha-bridge`: `ha-bridge`, `ha-control` и `ha-scenario`) | executor-адаптер: арендует `queue=home`, запускает HA audio scripts, подтверждает события; `ha-control` — каталог Home и очередь `control`; `ha-scenario` — очередь `scenario` |
| `currency-bot/` | Rust | курсы kurs.kz → SQLite, алерты и API; Telegram webhook |
| `mcp-gateway/` | Rust | MCP Streamable HTTP шлюз: группы `infra.read`, `infra.fix`, `infra.report`, `bb.read`/`bb.act` и голосовой маршрут `/v1/voice/*`; каталог сервисов из env |
| `voice-proxy/` | Rust | OpenAI-совместимый прокси между HA и LLM: маршрут по голосовому профилю, cancel guard, ответы для Piper TTS, очередь поздних озвучиваний, chat relay |
| `wakegrant/` | Rust | одноразовые гранты входа для ПК, разбуженного HA (`packages/contracts/wakegrant`) |
| `intercom/` | Rust | сигналинг WebRTC-звонка телефон ↔ колонка: endpoint-регистрация, состояние звонка, SDP/ICE relay, `Watch` |
| `ha-config-sync/` | Rust | доставка YAML Home Assistant на HAOS-хост, периодическая синхронизация и автооткат |
| `agent-host/` | Rust | оболочка ассистента поверх неизменённого CLI-агента: исполнители `cli-stream`, `cli-rpc`, `fake`, нейтральный конфиг экземпляра |
| `phone-push/` | Rust | доставка на телефон через FCM HTTP v1: «найди телефон» и уведомления |
| `secrets-gateway/` | Rust | owner-only API секретов приложения поверх OpenBao KV v2: каталог, метаданные, reveal/update/rollback/soft-delete, TOTP step-up и audit-push |
| `heartbeat/` | JS | Cloudflare Worker: внешний dead-man switch для Alertmanager `Watchdog` |
| `bb-home-dispatcher/` | TS | плагин bb: детерминированный исполнитель голосовых команд от `mcp-gateway` |
| `bb-profiles/` | TS | плагин bb: изолированные профили (логины, конфиги, провайдеры, машины) |
| `bulb/` | Rust (корень решения, C ABI), Kotlin (`android/`), JS (`web/`) | Bulb: библиотека визуализации музыки — анализ PCM, сцена движения, шейдеры, Android-библиотека с JNI из исходников, браузерный плеер, Windows-хост |
| `windows-logon-provider/` | Rust (`windows-bindgen`/`windows-core`, Bazel + zig) | Windows Credential Provider: плитка входа только при гранте `wakegrant`; конфигурация приходит при установке; публикуется в GHCR как OCI-артефакт |

## Правила

- solution не знает про `projects/home`;
- один и тот же `scheduler` запускается в разных проектах с разными
  SQLite/портами/токенами/timezone;
- будильник, напоминание и таймер — conveniences над durable scheduling и
  очередями, а не отдельные планировщики;
- generic `EnqueueTask` — реальная one-shot очередь; recurring generic tasks
  и event-trigger rules — future;
- executor арендует только свои очереди: HA bridge — `home`, `ha-control` —
  `control`, `ha-scenario` — `scenario`, voice-proxy — `voice-work`/`voice-personal`,
  generic workers — `tasks`;
- общие контракты — в `packages/proto`, общий код — в `packages/rust`;
- секреты, endpoint и DB path приходят из env/конфига проекта;
- `solutions/` не импортирует `projects/` и не содержит project-specific
  compose/env;
- MCP не разворачивается per-project; будущие tool groups живут в одном
  `mcp-gateway`.

## Инстансы

Конкретные инстансы, endpoint, DB path и секреты описывает проект
(`projects/home/kubernetes/`, `projects/home/proxmox/`). Один и тот же код
запускается с разной конфигурацией; два executor-а на одни и те же live
schedules одновременно не включаются.
