use rand::rngs::StdRng;
use rand::{RngExt as _, SeedableRng as _};

use super::*;
use crate::t3::{EventId, RequestId};

const HOUR: i64 = 3_600_000;
const NOW: i64 = 1_000 * HOUR;
const HOLD: Duration = Duration::from_secs(15);
const LATER: i64 = NOW + 60_000;
const NEEDS_APPROVAL: SignalKind = SignalKind::SIGNAL_KIND_NEEDS_APPROVAL;
const RESOLVED: SignalKind = SignalKind::SIGNAL_KIND_RESOLVED;
const FAILED: SignalKind = SignalKind::SIGNAL_KIND_FAILED;

fn thread(name: &str) -> ThreadId {
    ThreadId::parse(name).expect("thread")
}

fn milestone(id: &str, name: &str, occurred_at_ms: i64, detail: Detail) -> Milestone {
    Milestone {
        id: EventId::parse(id).expect("event"),
        thread: thread(name),
        run: None,
        occurred_at_ms,
        detail,
    }
}

fn waits_for(request: &str) -> Detail {
    Detail::Waits {
        request: RequestId::parse(request).expect("request"),
        kind: WaitKind::Approval,
    }
}

fn resolved(request: &str) -> Detail {
    Detail::Resolved {
        request: RequestId::parse(request).expect("request"),
    }
}

const fn state(waits: Option<WaitKind>, activity: Activity) -> ThreadState {
    ThreadState {
        activity,
        waits,
        updated_at_ms: NOW,
    }
}

async fn apply(store: &SignalStore, milestone: Milestone, now: i64) -> Change {
    store
        .apply(Topic::NeedsInput, Some("c".to_owned()), milestone, now)
        .await
        .expect("apply")
}

async fn next(store: &SignalStore, now: i64) -> Next {
    store.next(now, HOLD).await.expect("next")
}

async fn drain(store: &SignalStore) -> Vec<(SignalKind, Vec<u8>)> {
    let mut signals = Vec::new();
    while let Next::Ready(signal) = next(store, LATER).await {
        assert_eq!((signal.id.len(), signal.reference.len()), (16, 16));
        store.delivered(signal.id).await.expect("delivered");
        signals.push((signal.kind, signal.reference));
    }
    signals
}

async fn kinds(store: &SignalStore) -> Vec<SignalKind> {
    drain(store)
        .await
        .into_iter()
        .map(|(kind, _)| kind)
        .collect()
}

#[tokio::test]
async fn a_replayed_event_gives_one_signal_and_a_thread_keeps_its_reference() {
    let store = SignalStore::in_memory().expect("store");
    let finished = milestone("e1", "t1", NOW, Detail::Completed);
    assert_eq!(apply(&store, finished.clone(), NOW).await.queued, 1);
    assert_eq!(apply(&store, finished, NOW).await.queued, 0);
    apply(&store, milestone("e2", "t1", NOW, Detail::Failed), NOW).await;
    apply(&store, milestone("e3", "t2", NOW, Detail::Failed), NOW).await;
    apply(&store, milestone("e4", "t2", NOW, Detail::Ended), NOW).await;
    let signals = drain(&store).await;
    assert_eq!(signals.len(), 3);
    assert_eq!(signals[0].1, signals[1].1);
    assert_ne!(signals[1].1, signals[2].1);
}

#[tokio::test]
async fn the_last_answer_in_a_thread_resolves_it() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    apply(&store, milestone("e2", "t", NOW, waits_for("b")), NOW).await;
    assert_eq!(kinds(&store).await, [NEEDS_APPROVAL, NEEDS_APPROVAL]);
    let first = apply(&store, milestone("e3", "t", NOW, resolved("a")), NOW).await;
    assert_eq!((first.queued, first.check), (0, true));
    apply(&store, milestone("e4", "t", NOW, resolved("b")), NOW).await;
    assert_eq!(kinds(&store).await, [RESOLVED]);
}

#[tokio::test]
async fn an_approval_is_held_for_fifteen_seconds_and_a_failure_is_not() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    assert_eq!(next(&store, NOW).await, Next::Held(HOLD));
    let left = Duration::from_millis(1);
    assert_eq!(next(&store, NOW + 14_999).await, Next::Held(left));
    apply(&store, milestone("e2", "u", NOW, Detail::Failed), NOW).await;
    let Next::Ready(failed) = next(&store, NOW).await else {
        panic!("a failure waits for nothing");
    };
    assert_eq!(failed.kind, FAILED);
    store.delivered(failed.id).await.expect("delivered");
    let Next::Ready(due) = next(&store, NOW + 15_000).await else {
        panic!("the time is over");
    };
    assert_eq!(due.kind, NEEDS_APPROVAL);
}

#[tokio::test]
async fn an_answer_in_time_withdraws_only_its_own_approval() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    let later = NOW + 10_000;
    apply(&store, milestone("e2", "t", later, waits_for("b")), later).await;
    apply(&store, milestone("e3", "t", later, resolved("a")), later).await;
    let left = Duration::from_secs(10);
    assert_eq!(next(&store, NOW + 15_000).await, Next::Held(left));
    apply(&store, milestone("e4", "t", later, resolved("b")), later).await;
    assert_eq!(kinds(&store).await, [RESOLVED]);
}

#[tokio::test]
async fn an_approval_found_in_the_list_stays_when_another_is_answered() {
    let store = SignalStore::in_memory().expect("store");
    let waiting = state(Some(WaitKind::Approval), Activity::Running);
    store
        .settle(0, thread("t"), waiting, NOW)
        .await
        .expect("settle");
    apply(&store, milestone("e1", "t", NOW - 5, waits_for("a")), NOW).await;
    apply(&store, milestone("e2", "t", NOW + 1, waits_for("b")), NOW).await;
    apply(&store, milestone("e3", "t", NOW + 2, resolved("b")), NOW).await;
    assert_eq!(kinds(&store).await, [NEEDS_APPROVAL]);
}

#[tokio::test]
async fn a_clock_that_goes_back_does_not_hold_an_approval_longer() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    assert!(matches!(next(&store, NOW - 60_000).await, Next::Ready(_)));
}

#[tokio::test]
async fn an_answer_that_overtakes_its_question_silences_it() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, resolved("a")), NOW).await;
    apply(&store, milestone("e2", "t", NOW, waits_for("a")), NOW).await;
    assert!(kinds(&store).await.is_empty());
    assert_eq!(
        store.differences(0, Vec::new()).await.expect("differences"),
        Differences::default()
    );
}

#[tokio::test]
async fn a_lost_approval_is_found_once_and_its_late_event_is_silent() {
    let store = SignalStore::in_memory().expect("store");
    let found = store
        .differences(0, vec![thread("t")])
        .await
        .expect("differences");
    assert_eq!(found.threads, [thread("t")]);
    let waiting = state(Some(WaitKind::Approval), Activity::Running);
    for expected in [1, 0] {
        let revision = store.revision().await.expect("revision");
        let change = store
            .settle(revision, thread("t"), waiting, NOW)
            .await
            .expect("settle");
        assert_eq!(change.queued, expected);
    }
    apply(&store, milestone("e1", "t", NOW - 5, waits_for("a")), NOW).await;
    assert_eq!(kinds(&store).await, [NEEDS_APPROVAL]);
    apply(&store, milestone("e2", "t", NOW + 5, resolved("a")), NOW).await;
    assert_eq!(kinds(&store).await, [RESOLVED]);
}

#[tokio::test]
async fn a_wait_that_vanished_is_resolved_and_a_dead_run_is_failed() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    assert_eq!(kinds(&store).await, [NEEDS_APPROVAL]);
    let revision = store.revision().await.expect("revision");
    store
        .settle(revision, thread("t"), state(None, Activity::Stopped), NOW)
        .await
        .expect("settle");
    assert_eq!(kinds(&store).await, [RESOLVED, FAILED]);
}

#[tokio::test]
async fn an_event_newer_than_the_thread_list_wins() {
    let store = SignalStore::in_memory().expect("store");
    let revision = store.revision().await.expect("revision");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    let change = store
        .settle(revision, thread("t"), state(None, Activity::Running), NOW)
        .await
        .expect("settle");
    assert_eq!(change, Change::default());
}

#[tokio::test]
async fn an_undelivered_approval_expires_but_is_raised_again() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    let kept = store.trim(NOW + HOUR - 1).await.expect("trim");
    assert_eq!(kept, Change::default());
    let change = store.trim(NOW + HOUR).await.expect("trim");
    assert_eq!((change.dropped, change.check), (1, true));
    let found = store
        .differences(0, vec![thread("t")])
        .await
        .expect("differences");
    assert_eq!(found.threads, [thread("t")]);
}

#[tokio::test]
async fn old_results_are_skipped_but_old_questions_are_not() {
    let store = SignalStore::in_memory().expect("store");
    let old = NOW - 2 * HOUR;
    apply(&store, milestone("e1", "t", old, Detail::Completed), NOW).await;
    apply(&store, milestone("e2", "t", old, waits_for("a")), NOW).await;
    assert_eq!(
        kinds(&store).await,
        [SignalKind::SIGNAL_KIND_NEEDS_APPROVAL]
    );
}

#[tokio::test]
async fn the_queue_stays_bounded_and_keeps_the_newest() {
    let store = SignalStore::in_memory().expect("store");
    let mut dropped = 0;
    for number in 0..MAX_QUEUED + 50 {
        let event = milestone(&format!("e{number}"), "t", NOW + number, Detail::Completed);
        dropped += apply(&store, event, NOW + number).await.dropped;
    }
    let Next::Ready(first) = next(&store, LATER).await else {
        panic!("no signal");
    };
    let left = i64::try_from(drain(&store).await.len()).expect("count");
    assert!(left <= MAX_QUEUED);
    assert_eq!(
        left + i64::try_from(dropped).expect("count"),
        MAX_QUEUED + 50
    );
    assert_eq!(first.occurred_at_ms, NOW + 50 + MAX_QUEUED - left);
}

#[tokio::test]
async fn any_order_of_events_leaves_no_wait_behind() {
    let mut random = StdRng::seed_from_u64(11);
    for round in 0..60 {
        let store = SignalStore::in_memory().expect("store");
        let mut events: Vec<_> = (0..6)
            .flat_map(|number| {
                let request = format!("r{number}");
                let name = format!("t{}", number % 2);
                [
                    milestone(&format!("w{number}"), &name, NOW, waits_for(&request)),
                    milestone(&format!("d{number}"), &name, NOW, resolved(&request)),
                ]
            })
            .collect();
        for index in (1..events.len()).rev() {
            events.swap(index, random.random_range(0..=index));
        }
        for event in events {
            apply(&store, event, NOW).await;
        }
        let left = store.differences(0, Vec::new()).await.expect("differences");
        assert!(left.threads.is_empty(), "round {round}");
        assert!(!kinds(&store).await.contains(&NEEDS_APPROVAL));
    }
}

#[tokio::test]
async fn a_cursor_moves_with_its_event() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, Detail::Ended), NOW).await;
    let cursor = store.cursor(Topic::NeedsInput).await.expect("cursor");
    assert_eq!(cursor.as_deref(), Some("c"));
    store
        .move_cursor(Topic::NeedsInput, None)
        .await
        .expect("forget");
    assert_eq!(store.cursor(Topic::NeedsInput).await.expect("cursor"), None);
}
