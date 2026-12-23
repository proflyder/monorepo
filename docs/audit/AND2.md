# AND2. Android: chat, assistant, scenarios

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Path prefixes used below:

- `CHAT` = `projects/mobile/android/features/chat/impl/src/main/kotlin/dev/proflyder/home/feature/chat`
- `SCEN` = `projects/mobile/android/features/scenarios/impl/src/main/kotlin/dev/proflyder/home/feature/scenarios`
- `NET` = `projects/mobile/android/core/network/impl/src/main/kotlin/dev/proflyder/home/core/network`

Nothing was built or run. "Confirmed" means confirmed by reading the whole path, callers and server side included.

## AND2-01. Photos in the conversation are decoded to about 2 pixels wide

- P1, bug, size S
- Where: `CHAT/presentation/ChatFragment.kt:335`, `CHAT/data/ChatMedia.kt:159-164`, `projects/mobile/android/features/chat/impl/src/main/res/layout/item_chat_bubble.xml:70-73`
- Problem: `bindImage` passes `target.layoutParams.width` as the thumbnail width. The view is `match_parent`, so the value is -1. `decodeThumbnail` turns it into a limit of 2 px and doubles the sample size until the width fits, so a 2048 px photo is decoded with `inSampleSize` 1024 and drawn as a coloured blur in the bubble. The full-screen dialog passes a real width and is fine.
- Fix: S. Pass the measured width, or the display width when the view is not laid out yet, and reject non-positive widths in `decodeThumbnail`. Add a test that goes through the fragment callback.

## AND2-02. Conversations, queued messages and push links are not bound to an assistant instance

- P2, design, size M
- Where: `NET/AssistantInstances.kt:107-112`, `CHAT/data/ChatComponents.kt:39-49`, `CHAT/data/ChatRepository.kt:222-246`, `CHAT/data/ChatOutboxStore.kt:92-115`, `solutions/mcp-gateway/crates/mcp-gateway/src/shared_chat/relay.rs:37-40`
- Problem: The instance header is taken from the current selection when each request goes out. Three wrong results follow.
  1. Queue a message offline, switch from personal to work, go online: the old repository keeps draining in the app scope and sends the text to the other assistant. `conversations.clear()` does not stop it.
  2. The outbox key holds only the session id, and both instances have a session called `speaker`, so a queue saved under one instance is restored and sent under the other. This breaks the separation of decision 72.
  3. A push link is `home://chat/session/<id>/message/<id>` with no instance, though the relay runs per instance. Tapping a push from the instance that is not selected opens a session the selected one does not have.
- Evidence: confirmed by reading. Plausible addition: on a cold start from a push the saved selection may not be restored yet, because only the pager and assistant panel view models call `assistants.refresh()`; the back stack created for the link was not traced.
- Fix: M. Make the instance part of the conversation identity: repository key, outbox key, request argument instead of an ambient header, and a segment in the push link. Cancel a repository's own scope when it is dropped. Migrate old outbox keys to the default instance.

## AND2-03. "Reload" after a scenario conflict loads the same stale scenario

- P2, bug, size S
- Where: `SCEN/presentation/editor/ScenarioEditorViewModel.kt:138-160`, `SCEN/domain/ScenarioUseCases.kt:12-17`
- Problem: On a revision conflict the editor offers to reload. `reload()` calls `LoadScenario`, which returns the entry from the local store whenever it exists and never asks the server. A failed update does not refresh the store, so the editor drops the user's edits, adopts the old revision again, and the next save conflicts again until a sync push or a list refresh arrives.
- Fix: S. Call `repository.load(id)` directly on reload and keep the cached read for the first open. Add the test.

## AND2-04. Editing a scenario step erases parameters the editor does not know

- P2, bug, size M
- Where: `SCEN/data/CatalogStepParams.kt:25-40`, `SCEN/presentation/editor/ScenarioPromptFlow.kt:107-115`, `solutions/ha-bridge/crates/ha-bridge/src/catalog/volume.rs:18-19`
- Problem: Light parameters are decoded without `hue` and `saturation`, so opening a colour step and saving it removes the colour, although `ScenarioFormat.kt:168-171` shows it in the list. Every step that is neither speak nor light is written with `{}`. The volume entry offers `set`, so a volume step made in the app has no level and ha-bridge rejects it with `VolumeError::Missing`; editing a volume step created elsewhere removes its level.
- Fix: M. Keep unknown JSON keys when merging form values, add a level form for volume `set`, and hide actions that need parameters the editor cannot ask for.

## AND2-05. A REST response moves the event cursor past updates the stream has not delivered

- P2, bug, size S
- Where: `CHAT/data/ChatTimeline.kt:75`, `CHAT/data/ChatRepository.kt:196-207`, `packages/rust/home-chat/src/store.rs:261-285`
- Problem: `upsert` raises the cursor to the version of any message, including results of send, retry, stop and act. Versions are global and the server replays only `version > after`. If the stream is down while a reply finishes as version 10 and a send then returns version 11, the reconnect asks for events after 11. The finished reply never arrives and the bubble stays in the typing state until the screen is refreshed or the repository is recreated.
- Fix: S. Advance the cursor only from pages and stream events, not from REST results. Add a test with a dropped stream and a send.

## AND2-06. The chat list misses changes that happen while its stream is reconnecting

- P2, bug, size S
- Where: `CHAT/data/ChatSessionsRepository.kt:154-167`
- Problem: The list stream connects with a "live only" cursor, session events have no replay, and `connectEvents` refreshes only if the list was never loaded. A session created, renamed or deleted elsewhere during a gap stays wrong after the reconnect until some new message triggers a refresh or the user pulls to refresh.
- Fix: S. Refresh the list on every reconnect.

## AND2-07. A message to a deleted session is retried forever

- P2, bug, size S
- Where: `CHAT/data/ChatRepository.kt:54-70`, `CHAT/data/ChatRepository.kt:222-228`, `CHAT/data/ChatComponents.kt:51-53`
- Problem: `chat_session_not_found` is not in `PERMANENT_SEND_CODES`, so the 404 counts as a temporary failure. The bubble stays queued, the loop repeats with backoff for the life of the process, and later messages in that queue are blocked. Deleting a session only removes the repository from the map and does not stop its loop. Any other unknown 4xx code behaves the same way.
- Fix: S. Treat 4xx codes other than timeout and rate limit as permanent, and cancel the drain and delete the outbox key when the session is deleted.

## AND2-08. Text typed for a card reply is lost when the action fails

- P2, bug, size S
- Where: `CHAT/presentation/ChatViewModel.kt:290-342`
- Problem: `sendEdit` clears the composer before calling `perform`. If the request fails the user sees a snackbar and the text is gone; if another action on that card is running, `perform` returns without a message and the text is gone too. Opening a card edit also overwrites an unsent draft and its attachments. While editing, an attachment makes `canSend` true with blank text, so an empty comment is sent and the attachment is ignored.
- Fix: S. Clear the draft only on success, restore the previous draft on cancel, and require text while `editing` is set.

## AND2-09. The app sends several attachments but shows only the first of each kind

- P2, bug, size M
- Where: `CHAT/presentation/ChatAdapter.kt:337-351`, `CHAT/presentation/ChatViewModel.kt:356`
- Problem: Up to four attachments can be sent in one message, but the bubble picks `firstOrNull` per kind, so three photos appear as one and the others cannot be opened. Adding a fifth attachment silently drops the first through `takeLast`.
- Fix: M. Render a list or grid of attachments and tell the user when the limit is reached.

## AND2-10. Photo orientation is lost before upload

- P2, bug, size S
- Where: `CHAT/data/ChatMedia.kt:88-94`, `CHAT/data/ChatMedia.kt:133-140`
- Problem: Images are decoded with `BitmapFactory`, which ignores the EXIF orientation, and saved as a new JPEG without EXIF. Portrait photos from cameras that store rotation as a tag reach the assistant and the chat sideways.
- Fix: S. Decode with `ImageDecoder`, which applies orientation, or read the tag and rotate.

## AND2-11. Unreadable documents and broken audio files crash the app

- P2, bug, size S
- Where: `CHAT/data/ChatMedia.kt:76-80`, `CHAT/data/ChatMedia.kt:112-140`, `CHAT/presentation/ChatVoicePlayer.kt:41-51`
- Problem: `openInputStream`, `MediaPlayer.setDataSource` and `prepare` throw for a vanished document or a damaged file, and they run in `viewModelScope` with no catch and no exception handler. Downloads are written directly to their final name, so a process killed during the write leaves a partial file that is treated as cached forever: every play of that voice message then fails.
- Evidence: plausible. The missing catch and the non-atomic write are confirmed by reading; the crash was not reproduced.
- Fix: S. Return `Prepared.Rejected` or a playback failure through `runCatching`, and download to a temporary name followed by a rename.

## AND2-12. The session stream stays open while the app is in the background

- P2, performance, size S
- Where: `CHAT/presentation/ChatViewModel.kt:135`, `CHAT/presentation/sessions/ChatSessionsViewModel.kt:76`, `CHAT/data/ChatSessionsRepository.kt:154-162`
- Problem: Both view models collect the session flow in `viewModelScope`, so `WhileSubscribed` never stops it while the view model exists. In the background the app keeps the connection and, after each burst of messages, makes two list requests. The message timeline next to it already uses `whileObserved`.
- Fix: S. Collect the session flow through `whileObserved`, together with AND2-06 so that returning refreshes the list.

## AND2-13. Attachment errors are shown as "message was not delivered"

- P3, bug, size S
- Where: `projects/mobile/android/features/chat/impl/src/main/kotlin/dev/proflyder/home/feature/chat/presentation/ChatTexts.kt:15-32`, `CHAT/data/ChatRepository.kt:59-66`
- Problem: The text map has no entry for `chat_attachment_too_large`, `chat_attachment_unsupported`, `chat_attachment_not_found`, `chat_attachment_missing`, `chat_too_many_attachments`, `chat_voice_format` or the card action errors. Picking a file that is too large gives a generic delivery error with no reason.
- Fix: S. Add the strings and a test that every known server key has its own text.

## AND2-14. Chat media files and outbox keys are never deleted

- P3, bug, size S
- Where: `CHAT/data/ChatMedia.kt:51-80`, `CHAT/data/ChatOutboxStore.kt:102-108`
- Problem: Prepared photos, voice files and downloads stay in `files/chat-media` after delivery, discard, removal from the composer or session deletion. The outbox writes `[]` for every session ever used, and those keys go into backups and exports. Both only grow.
- Fix: S. Delete local files on delivery and discard, keep downloads in the cache directory with a size limit, and remove the key when the queue is empty.

## AND2-15. The command palette stays empty after one failed load

- P3, bug, size S
- Where: `CHAT/presentation/ChatViewModel.kt:168-176`, `CHAT/data/ChatRepository.kt:184-187`
- Problem: A failed request becomes an empty list, and `commands` is then not null, so typing `/` never loads it again in that conversation screen.
- Fix: S. Return an `Outcome` and leave `commands` null on failure.

## AND2-16. A link to an old message does not scroll to it and may cause a later jump

- P3, bug, size S
- Where: `CHAT/presentation/ChatFragment.kt:164-175`
- Problem: The requested message is looked up only among loaded items. If it is older than the first page of 50, older pages are not loaded, the list stays at the end, and the request remains in the global `ChatFocus` until that message appears during later scrolling, when the list jumps.
- Fix: S. Load older pages until the id is found or history ends, then clear the request.

## AND2-17. Links at the end of a sentence include the punctuation

- P3, bug, size S
- Where: `CHAT/presentation/ChatMarkdown.kt:155`
- Problem: `https?://[^\s)]+` keeps a trailing dot, comma or quote, so "see https://example.org/a." opens a wrong address.
- Fix: S. Trim trailing punctuation from the match.

## AND2-18. The scenario editor and use cases do not follow the shared design

- P3, design, size M
- Where: `SCEN/domain/ScenarioSaveSession.kt:17-53`, `SCEN/presentation/editor/SavedEditorState.kt:11`, `SCEN/domain/ScenarioUseCases.kt:32-56`, `projects/mobile/android/README.md:832`
- Problem: The README says editors share `EditorDraftSession`, and alarms and reminders do, but scenarios have their own copy of the draft and idempotency key logic, so a fix in one place misses the other. `SetScenarioEnabled`, `DeleteScenario`, `RunScenario` and `LoadScenarioCatalog` only forward a call, which decision 63 rules out, and `ScenarioUseCasesTest.simpleDelegationsPreserveTheirArguments` tests only that forwarding.
- Fix: M. Move the editor to `EditorDraftSession`, delete the four forwarding classes and their test.

## AND2-19. Unused chat route helpers

- P3, dead-code, size S
- Where: `projects/mobile/android/features/chat/api/src/main/kotlin/dev/proflyder/home/feature/chat/ChatRoute.kt:16`, `projects/mobile/android/features/chat/api/src/main/kotlin/dev/proflyder/home/feature/chat/ChatRoute.kt:37`
- Problem: `ChatRoute.isChat` is called only from a test and `ChatFocus.isVisible` from nowhere.
- Fix: S. Delete both and the test case.
