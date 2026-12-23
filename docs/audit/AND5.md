# AND5. Android: app, music, calls, push

Status: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Audited at `ec2d00fc`. Paths are shortened: `A/` is `projects/mobile/android/`, `K/` is
`packages/kotlin/core/src/main/kotlin/dev/proflyder/home/core/`. For Kotlin files under `A/` the
source root and package directories are left out; every file name is unique in the module.

## AND5-21. One-off data cleanups still run on every start

- P3, workaround, size S
- Where: `A/features/push/impl LegacyNotificationHistoryCleanup.kt`, `DataStorePushRegistrationStore.kt` (`forgetManualName`)
- Problem: two migrations that remove old preference keys run a DataStore edit on every process start and have no end date.
- Fix: delete both, with the note in `A/README.md`, once the owner confirms that every installed phone has started a build with them.
  The history cleanup was missing from the app graph until the PR that closed the rest of this
  file, so count only builds made after it. S
