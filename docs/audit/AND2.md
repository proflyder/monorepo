# AND2. Android: chat, assistant, scenarios

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Path prefixes used below:

- `CHAT` = `projects/mobile/android/features/chat/impl/src/main/kotlin/dev/proflyder/home/feature/chat`
- `SCEN` = `projects/mobile/android/features/scenarios/impl/src/main/kotlin/dev/proflyder/home/feature/scenarios`
- `NET` = `projects/mobile/android/core/network/impl/src/main/kotlin/dev/proflyder/home/core/network`

Nothing was built or run. "Confirmed" means confirmed by reading the whole path, callers and server side included.

## AND2-02. Conversations, queued messages and push links are not bound to an assistant instance

- P2, design, size M
- Where: `NET/AssistantInstances.kt:107-112`, `CHAT/data/ChatComponents.kt:39-49`, `CHAT/data/ChatRepository.kt:222-246`, `CHAT/data/ChatOutboxStore.kt:92-115`, `solutions/mcp-gateway/crates/mcp-gateway/src/shared_chat/relay.rs:37-40`
- Problem: The instance header is taken from the current selection when each request goes out. Three wrong results follow.
  1. Queue a message offline, switch from personal to work, go online: the old repository keeps draining in the app scope and sends the text to the other assistant. `conversations.clear()` does not stop it.
  2. The outbox key holds only the session id, and both instances have a session called `speaker`, so a queue saved under one instance is restored and sent under the other. This breaks the separation of decision 72.
  3. A push link is `home://chat/session/<id>/message/<id>` with no instance, though the relay runs per instance. Tapping a push from the instance that is not selected opens a session the selected one does not have.
- Evidence: confirmed by reading. Plausible addition: on a cold start from a push the saved selection may not be restored yet, because only the pager and assistant panel view models call `assistants.refresh()`; the back stack created for the link was not traced.
- Fix: M. Make the instance part of the conversation identity: repository key, outbox key, request argument instead of an ambient header, and a segment in the push link. Cancel a repository's own scope when it is dropped. Migrate old outbox keys to the default instance.

## AND2-06. The chat list misses changes that happen while its stream is reconnecting

- P2, bug, size S
- Where: `CHAT/data/ChatSessionsRepository.kt:154-167`
- Problem: The list stream connects with a "live only" cursor, session events have no replay, and `connectEvents` refreshes only if the list was never loaded. A session created, renamed or deleted elsewhere during a gap stays wrong after the reconnect until some new message triggers a refresh or the user pulls to refresh.
- Fix: S. Refresh the list on every reconnect.

## AND2-12. The session stream stays open while the app is in the background

- P2, performance, size S
- Where: `CHAT/presentation/ChatViewModel.kt:135`, `CHAT/presentation/sessions/ChatSessionsViewModel.kt:76`, `CHAT/data/ChatSessionsRepository.kt:154-162`
- Problem: Both view models collect the session flow in `viewModelScope`, so `WhileSubscribed` never stops it while the view model exists. In the background the app keeps the connection and, after each burst of messages, makes two list requests. The message timeline next to it already uses `whileObserved`.
- Fix: S. Collect the session flow through `whileObserved`, together with AND2-06 so that returning refreshes the list.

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
