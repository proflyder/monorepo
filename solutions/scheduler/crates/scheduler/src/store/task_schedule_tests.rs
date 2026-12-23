use rusqlite::params;

use crate::domain::{
    AckOutcome, ErrorKind, Event, EventState, Repeat, Schedule, ScheduleKind, SourceKind, WallTime,
};
use crate::store::{Config, Store, StoreError};

const BASE: i64 = 1_767_268_800;
const DAY: i64 = 86_400;
const FIRST: i64 = 1_767_324_600;
const QUEUE: &str = "maintenance";

fn store() -> Store {
    Store::open_in_memory(Config::default()).expect("store")
}

fn task() -> Schedule {
    Schedule {
        label: "nightly cleanup".to_owned(),
        kind: ScheduleKind::Task,
        at: WallTime {
            hour: 3,
            minute: 30,
            second: 0,
        },
        repeat: Repeat::Daily,
        enabled: true,
        payload_json: r#"{"scope":"logs"}"#.to_owned(),
        task_type: "cleanup.run".to_owned(),
        queue: QUEUE.to_owned(),
        ..Schedule::default()
    }
}

fn lease(store: &Store, now: i64) -> Vec<Event> {
    store
        .list_due_events("worker", 60, 50, QUEUE, now)
        .expect("lease")
}

fn events(store: &Store, id: &str) -> Vec<(i64, EventState, String)> {
    let id = id.to_owned();
    store
        .read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT occurrence_unix, state, detail FROM events
                    WHERE source_id=? ORDER BY occurrence_unix",
            )?;
            let rows = statement.query_map(params![id], |row| {
                Ok((
                    row.get(0)?,
                    EventState::from_code(row.get(1)?).unwrap_or_default(),
                    row.get(2)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
        .expect("events")
}

fn kind_of<T: std::fmt::Debug>(result: Result<T, StoreError>) -> Option<ErrorKind> {
    result.expect_err("must fail").kind()
}

#[test]
fn an_occurrence_is_leased_and_acked_like_a_one_shot_task() {
    let store = store();
    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    assert_eq!(schedule.next_due_unix, FIRST);

    store.tick(FIRST - 1).expect("early tick");
    assert!(lease(&store, FIRST - 1).is_empty());
    store.tick(FIRST).expect("tick");
    store.tick(FIRST).expect("repeated tick");

    let leased = lease(&store, FIRST);
    assert_eq!(leased.len(), 1);
    let event = &leased[0];
    assert_eq!(event.source_kind, SourceKind::Task);
    assert_eq!(event.source_id, schedule.id);
    assert_eq!(event.occurrence_unix, FIRST);
    assert_eq!(event.task_type, "cleanup.run");
    assert_eq!(event.queue, QUEUE);
    assert_eq!(event.payload_json, r#"{"scope":"logs"}"#);

    store.tick(FIRST + 60).expect("lease expiry");
    let again = lease(&store, FIRST + 60);
    assert_eq!(again[0].id, event.id);
    assert_eq!(again[0].attempts, 2);
    let acked = store
        .ack_event(&event.id, "worker", AckOutcome::Delivered, "", FIRST + 61)
        .expect("ack");
    assert_eq!(acked.state, EventState::Delivered);

    let current = store.get_schedule(&schedule.id).expect("get");
    assert_eq!(current.next_due_unix, FIRST + DAY);
    assert_eq!(current.last_fired_unix, FIRST);
}

#[test]
fn an_occurrence_waits_for_its_executor_past_the_ring_window() {
    let store = store();
    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    store.tick(FIRST).expect("tick");
    let current = store.get_schedule(&schedule.id).expect("get");
    assert_eq!(current.active_occurrence_unix, 0);
    assert_eq!(current.active_until_unix, 0);
    assert_eq!(
        kind_of(store.snooze_schedule(&schedule.id, 5, FIRST)),
        Some(ErrorKind::Precondition)
    );
    assert_eq!(
        kind_of(store.stop_schedule(&schedule.id, FIRST)),
        Some(ErrorKind::Precondition)
    );

    store.tick(FIRST + 3_600).expect("later tick");
    store.tick(FIRST + DAY).expect("next day");
    let leased = lease(&store, FIRST + DAY);
    assert_eq!(
        leased
            .iter()
            .map(|event| event.occurrence_unix)
            .collect::<Vec<_>>(),
        vec![FIRST, FIRST + DAY]
    );
}

#[test]
fn a_restart_between_occurrences_neither_repeats_nor_loses_one() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("scheduler.db");
    let first = Store::open(&path, Config::default()).expect("open");
    let schedule = first.create_schedule(&task(), "key", BASE).expect("create");
    first.tick(FIRST).expect("tick");
    first.close().expect("close");

    let second = Store::open(&path, Config::default()).expect("reopen");
    let replay = second
        .create_schedule(&task(), "key", FIRST)
        .expect("replay after restart");
    assert_eq!(replay.id, schedule.id);
    assert_eq!(replay.task_type, "cleanup.run");
    assert_eq!(replay.queue, QUEUE);
    second.tick(FIRST + 1).expect("tick after restart");
    second.tick(FIRST + DAY).expect("next occurrence");
    assert_eq!(
        events(&second, &schedule.id),
        vec![
            (FIRST, EventState::Pending, String::new()),
            (FIRST + DAY, EventState::Pending, String::new()),
        ]
    );
}

#[test]
fn a_repeated_key_returns_the_schedule_and_rejects_another_task() {
    let store = store();
    let schedule = store.create_schedule(&task(), "key", BASE).expect("create");
    let replay = store.create_schedule(&task(), "key", BASE).expect("replay");
    assert_eq!(replay.id, schedule.id);

    let other_type = Schedule {
        task_type: "cleanup.other".to_owned(),
        ..task()
    };
    let other_queue = Schedule {
        queue: "tasks".to_owned(),
        ..task()
    };
    for other in [other_type, other_queue] {
        assert_eq!(
            kind_of(store.create_schedule(&other, "key", BASE)),
            Some(ErrorKind::Idempotency)
        );
    }
    let all = store
        .list_schedules(true, ScheduleKind::Task)
        .expect("list");
    assert_eq!(all.len(), 1);
}

#[test]
fn a_pause_keeps_the_queued_occurrence_and_resumes_in_the_future() {
    let store = store();
    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    store.tick(FIRST).expect("tick");
    store
        .set_schedule_enabled(&schedule.id, false, FIRST + 1)
        .expect("pause");
    store.tick(FIRST + 3 * DAY).expect("paused tick");
    let resumed = store
        .set_schedule_enabled(&schedule.id, true, FIRST + 3 * DAY + 1)
        .expect("resume");
    assert_eq!(resumed.next_due_unix, FIRST + 4 * DAY);
    store.tick(FIRST + 3 * DAY + 2).expect("tick");
    assert_eq!(
        events(&store, &schedule.id),
        vec![(FIRST, EventState::Pending, String::new())]
    );
}

#[test]
fn a_delete_cancels_the_queued_occurrence_but_not_a_running_one() {
    let store = store();
    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    store.tick(FIRST).expect("tick");
    let running = lease(&store, FIRST + DAY - 1);
    store.tick(FIRST + DAY).expect("second occurrence");
    assert!(
        store
            .delete_schedule(&schedule.id, FIRST + DAY)
            .expect("delete")
    );
    store
        .ack_event(
            &running[0].id,
            "worker",
            AckOutcome::Delivered,
            "done",
            FIRST + DAY + 1,
        )
        .expect("ack");
    store.tick(FIRST + 5 * DAY).expect("tick after delete");
    assert_eq!(
        events(&store, &schedule.id),
        vec![
            (FIRST, EventState::Delivered, "done".to_owned()),
            (FIRST + DAY, EventState::Skipped, "deleted".to_owned()),
        ]
    );
}

#[test]
fn one_missed_occurrence_runs_within_grace_and_is_skipped_after_it() {
    for (late, state) in [(600, EventState::Pending), (601, EventState::Skipped)] {
        let store = store();
        let schedule = store.create_schedule(&task(), "", BASE).expect("create");
        store.tick(FIRST + late).expect("tick");
        let recorded = events(&store, &schedule.id);
        assert_eq!(recorded.len(), 1);
        assert_eq!((recorded[0].0, recorded[0].1), (FIRST, state));
        let current = store.get_schedule(&schedule.id).expect("get");
        assert_eq!(current.next_due_unix, FIRST + DAY);
        assert!(current.enabled);
    }
}

#[test]
fn several_missed_occurrences_leave_one_skipped_event() {
    let store = store();
    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    let back = FIRST + 3 * DAY + 60;
    store.tick(back).expect("tick after downtime");
    store.tick(back + 1).expect("second tick");
    let recorded = events(&store, &schedule.id);
    assert_eq!(recorded.len(), 1);
    assert_eq!((recorded[0].0, recorded[0].1), (FIRST, EventState::Skipped));
    assert!(recorded[0].2.starts_with("missed_grace"));
    let current = store.get_schedule(&schedule.id).expect("get");
    assert_eq!(current.next_due_unix, FIRST + 4 * DAY);
}

#[test]
fn occurrences_keep_their_utc_time_over_month_ends_and_dst_changes() {
    for (start, expected) in [
        (
            "2028-02-28T00:00:00Z",
            ["2028-02-28", "2028-02-29", "2028-03-01"],
        ),
        (
            "2026-04-30T00:00:00Z",
            ["2026-04-30", "2026-05-01", "2026-05-02"],
        ),
        (
            "2026-03-28T00:00:00Z",
            ["2026-03-28", "2026-03-29", "2026-03-30"],
        ),
        (
            "2026-10-24T00:00:00Z",
            ["2026-10-24", "2026-10-25", "2026-10-26"],
        ),
    ] {
        let store = store();
        let start: jiff::Timestamp = start.parse().expect("start");
        let mut due = store
            .create_schedule(&task(), "", start.as_second())
            .expect("create");
        for date in expected {
            let next = jiff::Timestamp::from_second(due.next_due_unix).expect("timestamp");
            assert_eq!(next.to_string(), format!("{date}T03:30:00Z"));
            store.tick(due.next_due_unix).expect("tick");
            due = store.get_schedule(&due.id).expect("get");
        }
        assert_eq!(events(&store, &due.id).len(), expected.len());
    }
}

#[test]
fn an_update_changes_later_occurrences_only() {
    let store = store();
    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    store.tick(FIRST).expect("tick");
    let changed = Schedule {
        id: schedule.id,
        task_type: "cleanup.deep".to_owned(),
        queue: String::new(),
        ..task()
    };
    let updated = store
        .update_schedule(&changed, 0, FIRST + 1)
        .expect("update");
    assert_eq!(updated.queue, "tasks");
    store.tick(FIRST + DAY).expect("tick");
    assert_eq!(lease(&store, FIRST + DAY)[0].task_type, "cleanup.run");
    let later = store
        .list_due_events("worker", 60, 50, "tasks", FIRST + DAY)
        .expect("lease");
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].task_type, "cleanup.deep");
}

#[test]
fn a_skip_moves_to_the_following_occurrence() {
    let store = store();
    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    let skipped = store
        .skip_next_occurrence(&schedule.id, BASE)
        .expect("skip");
    assert_eq!(skipped.next_due_unix, FIRST + DAY);
}

#[test]
fn invalid_task_schedules_are_rejected() {
    let store = store();
    let once = Schedule {
        repeat: Repeat::Once,
        once_unix: FIRST,
        ..task()
    };
    let no_type = Schedule {
        task_type: String::new(),
        ..task()
    };
    let bad_queue = Schedule {
        queue: "Bad Queue".to_owned(),
        ..task()
    };
    let alarm_with_queue = Schedule {
        kind: ScheduleKind::Alarm,
        ..task()
    };
    for invalid in [once, no_type, bad_queue, alarm_with_queue] {
        assert_eq!(
            kind_of(store.create_schedule(&invalid, "", BASE)),
            Some(ErrorKind::InvalidArgument)
        );
    }

    let schedule = store.create_schedule(&task(), "", BASE).expect("create");
    let as_alarm = Schedule {
        id: schedule.id,
        kind: ScheduleKind::Alarm,
        task_type: String::new(),
        queue: String::new(),
        ..task()
    };
    assert_eq!(
        kind_of(store.update_schedule(&as_alarm, 0, BASE)),
        Some(ErrorKind::InvalidArgument)
    );
}

#[test]
fn lists_without_a_kind_hide_task_schedules() {
    let store = store();
    store.create_schedule(&task(), "", BASE).expect("create");
    assert!(
        store
            .list_schedules(true, ScheduleKind::Unspecified)
            .expect("list")
            .is_empty()
    );
}
