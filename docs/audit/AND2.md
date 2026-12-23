# AND2. Android: chat, assistant, scenarios

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Path prefixes used below:

- `CHAT` = `projects/mobile/android/features/chat/impl/src/main/kotlin/dev/proflyder/home/feature/chat`
- `SCEN` = `projects/mobile/android/features/scenarios/impl/src/main/kotlin/dev/proflyder/home/feature/scenarios`
- `NET` = `projects/mobile/android/core/network/impl/src/main/kotlin/dev/proflyder/home/core/network`

Nothing was built or run. "Confirmed" means confirmed by reading the whole path, callers and server side included.

## AND2-18. The scenario editor and use cases do not follow the shared design

- P3, design, size M
- Where: `SCEN/domain/ScenarioSaveSession.kt:17-53`, `SCEN/presentation/editor/SavedEditorState.kt:11`, `SCEN/domain/ScenarioUseCases.kt:32-56`, `projects/mobile/android/README.md:832`
- Problem: The README says editors share `EditorDraftSession`, and alarms and reminders do, but scenarios have their own copy of the draft and idempotency key logic, so a fix in one place misses the other. `SetScenarioEnabled`, `DeleteScenario`, `RunScenario` and `LoadScenarioCatalog` only forward a call, which decision 63 rules out, and `ScenarioUseCasesTest.simpleDelegationsPreserveTheirArguments` tests only that forwarding.
- Fix: M. Move the editor to `EditorDraftSession`, delete the four forwarding classes and their test.
