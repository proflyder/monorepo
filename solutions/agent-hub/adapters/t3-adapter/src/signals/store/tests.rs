use rand::rngs::StdRng;
use rand::{RngExt as _, SeedableRng as _};

use super::*;
use crate::t3::{EventId, RequestId};

const HOUR: i64 = 3_600_000;
const NOW: i64 = 1_000 * HOUR;

fn thread(name: &str) -> ThreadId {
    ThreadId::parse(name).expect("thread")
}

fn milestone(id: &str, name: &str, occurred_at_ms: i64, detail: Detail) -> Milestone {
    Milestone {
        id: EventId::parse(id).expect("event"),
        thread: thread(name),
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

async fn drain(store: &SignalStore) -> Vec<(SignalKind, Vec<u8>)> {
    let mut signals = Vec::new();
    while let Some(signal) = store.next().await.expect("next") {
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
    let first = apply(&store, milestone("e3", "t", NOW, resolved("a")), NOW).await;
    assert_eq!((first.queued, first.check), (0, true));
    apply(&store, milestone("e4", "t", NOW, resolved("b")), NOW).await;
    assert_eq!(
        kinds(&store).await,
        [
            SignalKind::SIGNAL_KIND_NEEDS_APPROVAL,
            SignalKind::SIGNAL_KIND_NEEDS_APPROVAL,
            SignalKind::SIGNAL_KIND_RESOLVED,
        ]
    );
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
    apply(&store, milestone("e2", "t", NOW + 5, resolved("a")), NOW).await;
    assert_eq!(
        kinds(&store).await,
        [
            SignalKind::SIGNAL_KIND_NEEDS_APPROVAL,
            SignalKind::SIGNAL_KIND_RESOLVED
        ]
    );
}

#[tokio::test]
async fn a_wait_that_vanished_is_resolved_and_a_dead_run_is_failed() {
    let store = SignalStore::in_memory().expect("store");
    apply(&store, milestone("e1", "t", NOW, waits_for("a")), NOW).await;
    let revision = store.revision().await.expect("revision");
    store
        .settle(revision, thread("t"), state(None, Activity::Stopped), NOW)
        .await
        .expect("settle");
    assert_eq!(
        kinds(&store).await,
        [
            SignalKind::SIGNAL_KIND_NEEDS_APPROVAL,
            SignalKind::SIGNAL_KIND_RESOLVED,
            SignalKind::SIGNAL_KIND_FAILED,
        ]
    );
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
    let first = store.next().await.expect("next").expect("signal");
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
        let signals = drain(&store).await;
        let count = |wanted| signals.iter().filter(|(kind, _)| *kind == wanted).count();
        let raised = count(SignalKind::SIGNAL_KIND_NEEDS_APPROVAL);
        assert!(count(SignalKind::SIGNAL_KIND_RESOLVED) <= raised);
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
