# AND3. Android: alarms, control

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths starting with `alarms/`, `reminders/`, `timers/`, `control/` or `system/` are relative to `projects/mobile/android/features/`, and `…` stands for `src/main/kotlin/dev/proflyder/home/feature`. Scheduler paths are relative to `solutions/scheduler/crates/scheduler/src/`.

## AND3-01. A snoozed alarm is shown as ringing, and tapping it on Home cancels it

- P1, bug, size S
- Where: `alarms/impl/…/alarms/presentation/UpcomingAlarmsViewModel.kt:49`, `alarms/impl/…/alarms/presentation/UpcomingAlarmsViewModel.kt:85`, `alarms/impl/…/alarms/presentation/AlarmCard.kt:11`, `alarms/impl/…/alarms/presentation/AlarmFormat.kt:63`, `store/schedule.rs:615`
- Problem: On snooze the server keeps `active_occurrence_unix` and moves `active_until_unix` past the snooze time. The app reads those two fields as "ringing now" and never looks at `isSnoozed`. During a snooze the Home row says "Ringing", and a tap meant to open the alarm sends `Stop`, which clears the snooze, so the alarm does not ring again. The "snoozed until" text in the alarm list cannot be reached, because the ringing branch comes first.
- Fix: One shared ringing rule that excludes `snoozeUntilUnix > now`, used by Home and the list; check snoozed first in the summary; test with the fields the server really sends. S.

## AND3-02. One-shot alarms and reminders keep today's date when the chosen time has already passed

- P2, bug, size M
- Where: `alarms/api/…/alarms/AlarmEditorTime.kt:9`, `alarms/api/…/alarms/AlarmEditorDraft.kt:16`, `alarms/impl/…/alarms/presentation/AlarmEditorViewModel.kt:235`, `alarms/api/…/alarms/AlarmValidation.kt:29`, `reminders/impl/…/reminders/presentation/ReminderEditorViewModel.kt:44`, `reminders/api/…/reminders/ReminderValidation.kt:15`, `store/schedule.rs:158`
- Problem: A new alarm opened at 23:30 defaults to 00:00 today, the "+60 min" button at 23:30 gives 00:30 today, and picking 07:00 at 22:00 stays on today. A new reminder defaults to 09:00 today, which is in the past for most of the day. Client validation compares only dates, so the server rejects the save and the user sees "The server rejected the request." with no hint about the date.
- Fix: Make the helpers return a `LocalDateTime` and set the date with the time; move a past time to tomorrow unless the user picked the date; compare date and time in both validators and return `Field.DATE`. M.

## AND3-03. Home alarm and reminder rows compute "now" only when data changes

- P2, bug, size M
- Where: `alarms/impl/…/alarms/presentation/UpcomingAlarmsViewModel.kt:81`, `alarms/impl/…/alarms/presentation/UpcomingAlarmsFragment.kt:42`, `control/impl/…/control/presentation/ControlScreenSources.kt:92`, `alarms/impl/…/alarms/presentation/AlarmAdapter.kt:127`
- Problem: `nowUnix` is taken when the alarm list changes. If Home stays alive past midnight, an alarm for this morning still reads "tomorrow", and a missed push leaves an alarm "ringing" after its window ends. On the control hub the clock emits once unless a timer is running, so a reminder does not appear when it enters the 24 hour window. In the alarm list the minute tick redraws only the summary, so Snooze and Stop can stay after the window ends.
- Fix: Derive rows from `combine(items, minute)` in both ViewModels and use a minute ticker in the hub when no timer runs; redraw the action buttons on the clock payload. M.

## AND3-04. A light adjustment counts as done as soon as the lamp is on

- P2, bug, size S
- Where: `control/impl/…/control/data/OptimisticDeviceState.kt:18`, `control/impl/…/control/data/CatalogRepository.kt:134`
- Problem: `Expectation.satisfiedBy` compares power and volume but ignores `adjust`. For a lamp that is already on, the first refresh after a brightness or colour change drops the expected value and ends the follow-up refreshes. If Home Assistant has not applied the change within 1.5 s, the old brightness comes back until the next 30 s poll.
- Fix: Compare the adjusted light fields in `satisfiedBy`, with a tolerance for brightness and colour rounding, and add a test with a lamp that is on. S.

## AND3-05. A second action during a running request is dropped without a message

- P2, bug, size M
- Where: `projects/mobile/android/core/presentation/…/ExclusiveActions.kt` (`runAll`), `alarms/impl/…/alarms/presentation/AlarmActions.kt:69`, `reminders/impl/…/reminders/presentation/RemindersViewModel.kt:53`, `timers/impl/…/timers/presentation/TimersViewModel.kt:76`
- Problem: Each ViewModel has one `ExclusiveActions` for all items, and `runAll` returns silently when busy. While a toggle of alarm A waits for the network, Stop or Snooze on alarm B does nothing and shows nothing. The route gate alone can hold a request for up to 20 s. The `busyId` and `busy` state meant to show this is written in reminders, timers and `AlarmActionsState` but never rendered.
- Fix: Lock by item id instead of globally, always accept Stop, and either render the busy state or remove it. M.

## AND3-06. Undo of a deleted alarm can lose the alarm

- P2, bug, size M
- Where: `alarms/impl/…/alarms/presentation/AlarmActions.kt:103`
- Problem: `restore()` takes the alarm out of the undo window before it sends the create request. If the request fails, or another action is running and `ExclusiveActions` drops the call, the alarm is gone and Undo is no longer offered. Each attempt has a new idempotency key, so a create that timed out after it was applied cannot be retried safely. A restored alarm also loses its skipped occurrence.
- Fix: Keep the alarm and one key until the create succeeds, and reopen the window on failure or when busy. S. Keeping the skip needs a server-side restore or a delayed delete. M.

## AND3-07. An editor restored after process death does not follow its item

- P2, bug, size S
- Where: `alarms/impl/…/alarms/presentation/AlarmEditorViewModel.kt:140`, `reminders/impl/…/reminders/presentation/ReminderEditorViewModel.kt:118`
- Problem: `start()` returns early when a draft was restored, so `closeWhenRemoved` is never registered. If the alarm or reminder is deleted on another device, or by the restored editor itself, the open editor stays on an item that no longer exists, and Save fails.
- Fix: Register the observer before the restored check, and load the item so that `dropWhile { it == null }` can pass. S.

## AND3-08. The editor cannot recover from a revision conflict

- P3, bug, size M
- Where: `alarms/impl/…/alarms/presentation/AlarmEditorViewModel.kt:180`, `reminders/impl/…/reminders/presentation/ReminderEditorViewModel.kt:159`
- Problem: The editor keeps the item it loaded first and sends that revision on every save. If the alarm rings, or another device changes it while the editor is open, each Save returns a conflict. The message says "Reload and try again", but the editor has no reload, so the user must leave and lose the edits.
- Fix: On a conflict fetch the item, take its new revision, keep the user's fields and offer Save again. M.

## AND3-09. A failure of one system endpoint hides Access, Secrets and Assistant

- P3, bug, size M
- Where: `system/impl/…/system/data/HttpSystemRepository.kt` (`combine`), `system/impl/…/system/presentation/SystemFragments.kt` (`rowsOf`), `system/impl/…/system/presentation/SystemRows.kt:67`
- Problem: The four system requests are merged so that any failure means no snapshot, and the overview builds no rows without one. If the first load of, for example, `/v1/system/cluster` fails, the screen shows only an error, and the links to Access, Secrets and Assistant are missing although they do not depend on that data. The app has no other link to these screens.
- Fix: Build the link rows from access state alone, and keep the sections that did load. M.

## AND3-10. Background polling shows the refresh spinner and repeats errors

- P3, bug, size S
- Where: `control/impl/…/control/data/CatalogRepository.kt:143`, `control/impl/…/control/presentation/ControlListRenderer.kt:55`, `system/impl/…/system/data/PollingSystemRepository.kt`, `system/impl/…/system/presentation/SystemViewModel.kt` (`publish`)
- Problem: Every 30 s poll sets `loading = true`, and both screens bind the pull-to-refresh spinner to it. In control the spinner can also appear for each of up to eight follow-up refreshes after a command. On the system screens each failed poll also shows a new failure notice, so an unreachable gateway produces one every 30 s.
- Fix: Mark refreshes requested by the user separately, and drive the spinner and the notice only from those. S.

## AND3-11. Pull-to-refresh on Home does not reload alarms

- P3, bug, size M
- Where: `control/impl/…/control/presentation/ControlScreenSources.kt:56`
- Problem: `refreshHub` reloads timers, reminders and scenarios. The alarm rows are a hosted section with no refresh intent, so after a missed push the pull gesture leaves a stale alarm on the same screen.
- Fix: Pass the host's refresh to hosted sections through the `ScreenSection` contract. M.

## AND3-12. A past one-shot item cannot be re-enabled, or edited while disabled

- P3, bug, size S
- Where: `alarms/impl/…/alarms/presentation/AlarmActions.kt:87`, `alarms/api/…/alarms/AlarmValidation.kt:29`, `reminders/api/…/reminders/ReminderValidation.kt:15`, `store/schedule.rs:389`
- Problem: Switching on an alarm whose date has passed always fails with "The server rejected the request." Renaming the same alarm while it is disabled is refused by the client because of the date, although the server accepts a disabled past item.
- Fix: Validate the date only for enabled drafts; on enabling a past alarm open the editor with the next valid date. S.

## AND3-13. A device command that is queued but never executed is not reported

- P3, design, size M
- Where: `control/impl/…/control/data/CatalogRepository.kt` (`command`, `followUp`), `control/impl/…/control/data/ControlRefreshPolicy.kt:10`
- Problem: Success means only that the scheduler stored the task. If the executor is down, the switch shows the requested state, follow-up refreshes end after 12 s, and the next poll after the 15 s limit moves it back with no message.
- Fix: When an expectation expires unmet, refresh once and emit a "device did not respond" event. M.

## AND3-14. The voice profile chip hides failures

- P3, bug, size S
- Where: `control/impl/…/control/presentation/VoiceProfileToolbarChip.kt:51`, `control/impl/…/control/presentation/VoiceProfileToolbarChip.kt:45`
- Problem: `switch` ignores the `Outcome` of `setWork`, so when the request fails the chip returns to its old state with no explanation. The chip also collects the profile while the activity is started, on every tab, although it is visible only on the control tab, so the 30 s catalog polling never stops while the app is open.
- Fix: Show the failure through `Notices`, and collect the profile only while the control tab is selected. S.

## AND3-15. Volume and light sheets keep their own state

- P3, design, size M
- Where: `control/impl/…/control/presentation/VolumeSheet.kt:64`, `control/impl/…/control/presentation/VolumeSheet.kt:108`
- Problem: The volume sheet flips `muted` and `level` locally and never receives the result, so after a failed command it shows the wrong state until closed. Holding a hardware volume key sends one durable scheduler task for each key repeat.
- Fix: Bind the sheets to the catalog entry with its expected state, and send the volume after a short debounce. M.

## AND3-16. The control hub ticks every second while Home is hidden

- P3, performance, size S
- Where: `control/impl/…/control/presentation/ControlScreenSources.kt:91`
- Problem: While a timer runs, the ViewModel rebuilds the hub and the whole control state every second, also when another tab is open. The Android README says tickers use `visibility.visible`.
- Fix: Switch the ticker on screen visibility, as the README describes. S.

## AND3-17. Dead code in control, alarms and timers

- P3, dead-code, size S
- Where: `control/impl/…/control/presentation/ScenarioHolder.kt:8`, `control/impl/…/control/presentation/ControlTaps.kt:38`, `control/impl/…/control/presentation/ControlTaps.kt:25`, `control/impl/…/control/ControlItems.kt:311`, `control/impl/…/control/presentation/DeviceGroupHolder.kt:35`, `alarms/impl/…/alarms/presentation/DefaultAlarmLabel.kt:8`, `timers/impl/…/timers/presentation/TimerAdapter.kt:22`
- Problem: No production code creates `ControlItem.Scenario`, so its holder, layout, view type, tap branch and `DeviceCommand.Run` are unused. `TapTarget.Tile` is created only in tests. `DeviceGroup.actions` is always `emptyList()`, so its view is never shown. `DefaultAlarmLabel` and `TimerRow.expired` have no callers.
- Fix: Delete the listed code and the tests that only build it. S.

## AND3-18. Control has seven pass-through use cases that decision 63 forbids

- P3, design, size S
- Where: `control/impl/…/control/domain/ControlUseCases.kt:9`
- Problem: Every class in the file forwards one call to `ControlRepository`. Decision 63 says a use case exists only when it adds a rule and that there are no pass-through wrappers.
- Fix: Call the repository from `DeviceCommands` and delete the file. S.

## AND3-19. Default favourites are chosen by the names of the owner's scenarios

- P3, workaround, size M
- Where: `control/impl/src/main/res/values/control_favorites.xml:3`, `control/impl/…/control/presentation/ControlFavorites.kt:33`
- Problem: The app matches scenario labels against four fixed strings in two languages. After a rename, a fresh install silently has no default scenario favourites.
- Fix: Mark default favourites in the scenario data on the server, or drop the scenario defaults. M.

## AND3-20. An alarm validation test has an empty body

- P3, tests, size S
- Where: `alarms/api/src/test/kotlin/dev/proflyder/home/feature/alarms/AlarmValidationTest.kt:79`
- Problem: `rejectsUnknownTimezone` contains no code, so it always passes and suggests coverage that does not exist.
- Fix: Delete it, since the draft has no time zone. S.
