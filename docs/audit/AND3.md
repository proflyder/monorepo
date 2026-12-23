# AND3. Android: alarms, control

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths starting with `alarms/`, `reminders/`, `timers/`, `control/` or `system/` are relative to `projects/mobile/android/features/`, and `…` stands for `src/main/kotlin/dev/proflyder/home/feature`. Scheduler paths are relative to `solutions/scheduler/crates/scheduler/src/`.

## AND3-19. Default favourites are chosen by the names of the owner's scenarios

- P3, workaround, size M
- Where: `control/impl/src/main/res/values/control_favorites.xml:3`, `control/impl/…/control/presentation/ControlFavorites.kt:33`
- Problem: The app matches scenario labels against four fixed strings in two languages. After a rename, a fresh install silently has no default scenario favourites.
- Fix: Mark default favourites in the scenario data on the server, or drop the scenario defaults. M.
- Open, needs a decision by the owner: should the server mark the default scenarios (a new field in the scenario contract), or should a fresh install start with device favourites only?
