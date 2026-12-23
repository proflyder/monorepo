# AND1. Android core

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths are relative to `projects/mobile/android/`. `NET` is `core/network/impl/src/main/kotlin/dev/proflyder/home/core/network`, and `DATA` is `core/data/src/main/kotlin/dev/proflyder/home/core/data`.

## AND1-05. Time and date pickers lose their result after rotation

- P2, bug, size S
- Where: `features/alarms/impl/src/main/kotlin/dev/proflyder/home/feature/alarms/presentation/AlarmEditorFragment.kt:105,108`, `features/reminders/impl/src/main/kotlin/dev/proflyder/home/feature/reminders/presentation/ReminderEditorFragment.kt:52,55`, `features/scenarios/impl/src/main/kotlin/dev/proflyder/home/feature/scenarios/presentation/dialog/TimeFormDialogs.kt:51,56,100`
- Problem: these screens open the picker with `showTimePicker` / `showDatePicker`, whose listener is lost when the activity is recreated with the picker open (rotation, dark mode switch, process death). OK then closes the dialog and the chosen value is dropped without a message.
- Fix: `core/ui` has `TimePickerHost` and `DatePickerHost`, which listen again to a restored picker. Create one per picker in `onScreenCreate` with its own tag, then delete the two old functions from `Pickers.kt`. S.

## AND1-16. Unused code in core

- P3, dead-code, size S
- Where: `DATA/Paging.kt` (`PagingAction.Refresh`), `features/push/impl`
- Problem: `PagingAction.Refresh.mode` is passed by every caller and never read. The rest of this finding is done.
- Fix: drop the parameter together with its caller in `features/push`. S.
