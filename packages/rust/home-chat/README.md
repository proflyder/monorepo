# home-chat

The app chat as a library: sessions, messages, attachments, voice messages with
transcription (Wyoming), alerts, statuses, retry/stop, idempotency by
`clientId`, and versioned SSE on `/v1/chat/events`. A pluggable `TurnApi` runs
turns (agent-host provides its own `Host`). A message that deserves a push is
marked for the gateway relay and, when `Options::push` is set, also sent through
`ChatPush`.

## Code notes

- Push carries plain text: `preview` cleans title and body (the same parsing as
  the session list preview); for a card the body is `card_preview` (title or
  first line). Android also cleans `PushPayloads` with the shared `PlainText`
  from `packages/kotlin/core`.
- `notifyVersion` in a `message` event is the version at which the message was
  announced: a finished answer, a new firing alert, a post with `notify = true`.
  Later edits raise `version` and keep `notifyVersion`, so a consumer pushes
  each value once.
- Versions come from `chat_version` and never go down, also after a chat is
  deleted: clients reconnect with the highest version they saw.
- Module `alerts` applies to messages, events and session previews alike: a
  session without a visible last message has no `preview`.
- The alert webhook answers `503` when a card was not stored, so Alertmanager
  sends the group again; cards are keyed, so the stored ones are not repeated.
  Cards after the first 50 of a group are dropped with a warning in the log.
- Uploads live next to the database as files. At start `Chat` removes the ones
  that are older than a day and are not mentioned by any message.
- Alert times use `Notify::zone`; the default is the zone of the process (`TZ`).
- Turn queue: one lane per session (`tokio::sync::Mutex`, FIFO). Turns of one
  session are sequential, turns of different sessions run in parallel.
- `begin_external` mirrors a turn that another component runs, so its reply
  starts as `streaming`. After a restart it is marked interrupted, while a
  `pending` reply is queued and run.
- Stopping a turn calls `TurnApi::cancel` and waits for it while holding the
  lane; otherwise a cancel from the stopped turn could hit the next one.
- A `kind = speaker` session comes from `Options::speaker`; it is always
  pinned, first in the list, and cannot be deleted or archived.
- A `kind = alerts` session comes from `Options::alerts` the same way, second,
  right under `speaker`. Alertmanager cards and old session-less messages go
  there; without `Options::alerts` alerts go to `default_session`. On every
  start `ensure_session` rewrites title, `kind`, `pinned = 1` and unarchives, so
  the former main chat with the same id becomes the alerts chat and a restart
  changes nothing.
- `Store::open_read_only` does not touch the schema; migration reads the old
  database this way. `import` is idempotent (`INSERT OR IGNORE`), versions are
  reassigned, unfinished replies become interrupted.
- API golden files: `src/testdata/contract/*.json` (`UPDATE_CHAT_GOLDEN=1`).
- `Message.card` (`src/cards.rs`) is an interactive card; `Chat::post_card` and
  `Chat::update_card` write it with a new version and a `message` event. A
  migration adds the `card` column to old databases.
- `Message.suggestions` (`src/suggestions.rs`): suggestion chips under a
  message. `suggestions::strip` cuts a trailing `[[suggest: a | b]]` line from
  the model reply (`finish_turn`, `finish_external`); `Chat::post_suggested`
  writes a note with suggestions. A migration adds the `suggestions` column.
- `palette.rs`: command palette and session header models;
  `Chat::publish_header` sends the SSE `header` event to session subscribers.
  Unknown `kind` values read as `other`.
