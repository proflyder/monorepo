# SRV4. mcp-gateway and shared chat

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Base: `db64ffd4`. `gw/` below means `solutions/mcp-gateway/crates/mcp-gateway/src/`.

## SRV4-02. The in-process push path of home-chat has no production user

- P3, dead-code, size S
- Where: `packages/rust/home-chat/src/turn.rs` (`ChatPush`), `packages/rust/home-chat/src/lib.rs` (`Options::push`, `push_message`), `gw/push.rs` (`ChatPushAdapter`), `solutions/agent-host/crates/agent-host/src/conversations.rs` (`start`)
- Problem: agent-host passes `push: None`, and the gateway relay sends every push.
- Fix: delete the field, the trait and the adapter together with the argument in agent-host. S.

## SRV4-09. The push relay breaks Cyrillic text and hides failed connections

- P3, bug, size S
- Where: `gw/shared_chat/relay.rs` (`follow`)
- Problem: Each network chunk is decoded on its own with `from_utf8_lossy`. A letter split between two chunks becomes replacement characters in the push. The response status is not checked, so a 401 or 500 on the event stream looks like a normal end: the relay reconnects every 5 s and logs nothing.
- Fix: buffer bytes in `SseParser` and decode whole frames; return an error for a non-success status. S.

## SRV4-10. `timer_resume` without an id fails when another timer is running

- P3, bug, size S
- Where: `gw/tools/time.rs:802` (`timer_id`), `gw/tools/time.rs:192`, `gw/tools/time.rs:979`
- Problem: The tool tells the model that the id may be omitted when exactly one timer is paused. The code counts all active timers. With one running and one paused, it answers that no paused timer was found.
- Fix: filter by running for pause and by paused for resume. S.

## SRV4-11. "All" operations report success after a partial failure

- P3, bug, size S
- Where: `gw/tools/time.rs:432`, `gw/tools/time.rs:475`, `gw/tools/time.rs:743`
- Problem: Cancelling or deleting all alarms, or cancelling all timers, says everything was done if at least one call succeeded. If two of three alarms fail, the owner hears that all are off and one still rings.
- Fix: compare the count with the total and name the ones left. S.

## SRV4-12. An interrupted API turn is run again after a restart

- P3, bug, size S
- Where: `packages/rust/home-chat/src/lib.rs` (`begin_external`, `start`), `store.rs:646`, `solutions/agent-host/crates/agent-host/src/api/sessions.rs:229`
- Problem: `begin_external` stores a `pending` reply for a turn that another component is already running. After a restart, `recover` returns every pending reply and `start` queues it as a normal turn. If agent-host stops during `POST /api/sessions/{id}/chat/stream`, the question is executed a second time, including any action.
- Fix: store external replies as `streaming`, so recovery marks them interrupted. S.

## SRV4-13. Any `[[` in an answer stops live text and cuts it on stop or failure

- P3, bug, size S
- Where: `packages/rust/home-chat/src/suggestions.rs:93`, `packages/rust/home-chat/src/lib.rs` (`on_delta`, `finish_turn`)
- Problem: `visible_prefix` hides everything after the last `[[`, not only after `[[suggest:`. An answer with a bash `[[ -f x ]]` test freezes at that point until the turn ends. If the turn fails, only the cut text is stored.
- Fix: hold back only a prefix of `[[suggest:`. S.

## SRV4-14. An alert that was not stored is still acknowledged

- P3, bug, size S
- Where: `packages/rust/home-chat/src/lib.rs:713` (`ingest_card`), `lib.rs:1332` (`alert_webhook`)
- Problem: On a storage error the webhook answers 200 with a lower `accepted` count. Alertmanager treats that as delivered and does not retry. Alerts after the 50th in one group are dropped without a log line.
- Fix: return 503 when a card was not stored (the write is idempotent by key) and log the dropped count. S.

## SRV4-15. Telegram reports can be cut inside an HTML entity

- P3, bug, size S
- Where: `packages/rust/home-telegram/src/lib.rs:397` (`split`)
- Problem: Text is escaped first and split later. When a single line is longer than the limit, the cut can land inside `&amp;`. The parts then contain broken HTML, so the message shows debris or Telegram refuses it, and the rest of the report is not sent.
- Fix: split the raw text and escape each part, counting escaped length. S.

## SRV4-16. A follower of a deleted chat waits without an end

- P3, bug, size S
- Where: `packages/rust/home-chat/src/lib.rs:459` (`follow`), `lib.rs:614` (`delete_session`)
- Problem: `follow` ends only on a final message for its reply. When a chat is deleted during a turn, the row is gone, the status update fails, and no such event is published. The waiting task stays until the event channel overflows, and a Telegram message for that turn keeps its unfinished text.
- Fix: end with `ChatInterrupted` on `SessionRemoved` for the reply's session. S.

## SRV4-17. Uploaded files that are never sent are kept forever

- P3, design, size S
- Where: `packages/rust/home-chat/src/media.rs:79`, `packages/rust/home-chat/src/lib.rs:614`
- Problem: Attachments are written on upload and removed only with a chat whose messages mention them. An upload whose message is discarded stays on the volume with no reference to it.
- Fix: at start, remove files older than a day that no message references. S.

## SRV4-18. A server error with a body over the logging cap is returned broken

- P3, bug, size S
- Where: `gw/server.rs:351` (`log_server_error`)
- Problem: The body of a 5xx answer is read up to `MAX_ERROR_BODY` for the log. A larger body becomes empty, while the original headers stay, including a proxied `Content-Length`. The client gets an empty or invalid response and the log has no reason.
- Fix: log a prefix and pass the full body on, or drop `Content-Length` and return a short JSON error. S.

## SRV4-19. Placeholder functions and unused code

- P3, dead-code, size S
- Where: `gw/server.rs:609`, `gw/server.rs:612`, `gw/mcp.rs:245`, `gw/metrics.rs:180`, `gw/tools/infra_fix.rs:375`, `gw/tools/infra_read.rs:1309`, `gw/app.rs:358`, `gw/push.rs:202`, `gw/config.rs:434`
- Problem: Six underscore functions exist only to keep imports alive. `healthcheck_exit` and `ChatPushAdapter` have no callers. The second `need_report` check can never fire, because the loop above returns first, and `load_telegram_files` takes a `getenv` it does not use.
- Fix: delete them with their imports and the `allow(dead_code)` lines. S.

## SRV4-20. READMEs give a wrong command, variable name, link and route list

- P3, docs, size S
- Where: `projects/home/kubernetes/mcp-gateway/README.md` (Network, "Full removal"), `solutions/mcp-gateway/README.md:371`, `solutions/mcp-gateway/README.md` (Configuration)
- Problem: Full removal starts with `kubectl ... suspend kustomization/...`, which is not a kubectl command. If it fails and the rest is run, Flux restores the deleted objects. The configuration text reads as `MCP_BB_SSH_KNOWN_HOSTS_FILE`, but the variable is `MCP_BB_KNOWN_HOSTS_FILE`. The push link is `home://chat/session/<id>/message/<id>`, not `home://chat/message/<id>`. The deployment README omits the routed `/v1/instances`.
- Fix: use `flux suspend kustomization app-mcp-gateway` and correct the other three. S.

## SRV4-21. The check runner test does not test what its name says

- P3, tests, size S
- Where: `gw/checks.rs:321`
- Problem: `tcp_and_template_checks_run` never runs the template check, and it dials a TEST-NET address outside the machine although the README calls the tests hermetic. Its result depends on how the network handles that address.
- Fix: use a closed loopback port and a fake Home Assistant for the template. S.
