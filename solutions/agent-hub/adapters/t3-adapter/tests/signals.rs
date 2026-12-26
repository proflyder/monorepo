mod support;

use std::time::Duration;

use hub_protocol::common::SignalKind;
use serde_json::json;
use support::{Bench, CANARY};
use t3_adapter::app;
use t3_adapter::signals::Quiet;

const QUICK: Quiet = Quiet {
    shortest_turn: Duration::from_secs(30),
    answered_within: Duration::from_millis(500),
};
const SETTLED: &str = "thread.run_settled";
const NEEDS_INPUT: &str = "thread.needs_input";
const RESOLVED: &str = "thread.input_resolved";

async fn opened(bench: &Bench, count: usize) {
    let wait = async {
        while bench.t3.world().cursors.len() < count {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(support::PATIENCE, wait)
        .await
        .expect("streams open");
}

#[tokio::test]
async fn events_become_signals_without_content() {
    let bench = Bench::new().await;
    app::signals(&bench.supervisor, &bench.common(), bench.pairing(), QUICK)
        .await
        .expect("start");
    opened(&bench, 3).await;
    let mut guard = bench.guard.accept().await;
    bench.t3.put("t-1", "running", true);
    bench.t3.emit(
        NEEDS_INPUT,
        "t-1",
        &json!({ "requestId": "r-1", "kind": "approval" }),
    );
    let mut kinds = Vec::new();
    let mut references = Vec::new();
    for step in 0..3 {
        let signal = guard.signal().await;
        assert!(!format!("{signal:?}").contains(CANARY));
        assert_eq!((signal.signal_id.len(), signal.r#ref.len()), (16, 16));
        guard.acknowledge(&signal).await;
        kinds.push(signal.kind.as_known().expect("kind"));
        references.push(signal.r#ref.clone());
        if step == 0 {
            bench.t3.put("t-1", "running", false);
            bench.t3.emit(
                RESOLVED,
                "t-1",
                &json!({ "requestId": "r-1", "kind": "approval" }),
            );
        } else if step == 1 {
            bench
                .t3
                .emit(SETTLED, "t-1", &json!({ "outcome": "completed" }));
        }
    }
    assert_eq!(
        kinds,
        [
            SignalKind::SIGNAL_KIND_NEEDS_APPROVAL,
            SignalKind::SIGNAL_KIND_RESOLVED,
            SignalKind::SIGNAL_KIND_FINISHED,
        ]
    );
    assert!(
        references
            .iter()
            .all(|reference| *reference == references[0])
    );
    bench.stop().await;
    assert_eq!(bench.t3.world().accesses, ["read-only"]);
    assert!(
        bench
            .t3
            .tools()
            .iter()
            .all(|tool| { matches!(tool.as_str(), "t3_thread_list" | "t3_thread_read") })
    );
    bench.assert_nowhere(&[CANARY, "secret-token", "PAIRING"]);
}

#[tokio::test]
async fn an_approval_lost_in_a_restart_is_noticed() {
    let bench = Bench::new().await;
    app::signals(&bench.supervisor, &bench.common(), bench.pairing(), QUICK)
        .await
        .expect("start");
    opened(&bench, 3).await;
    bench
        .t3
        .emit(SETTLED, "t-0", &json!({ "outcome": "failed" }));
    let mut guard = bench.guard.accept().await;
    let failed = guard.signal().await;
    guard.acknowledge(&failed).await;
    bench.t3.put("t-0", "running", false);
    bench.t3.put("t-2", "running", true);
    bench.t3.restart();
    let found = guard.signal().await;
    guard.acknowledge(&found).await;
    assert_eq!(
        found.kind.as_known(),
        Some(SignalKind::SIGNAL_KIND_NEEDS_APPROVAL)
    );
    let resumed = bench
        .t3
        .world()
        .cursors
        .iter()
        .any(|(topic, cursor)| topic == SETTLED && *cursor == json!("0.1"));
    assert!(resumed);
    bench.stop().await;
    bench.assert_nowhere(&[CANARY, "secret-token"]);
}

#[tokio::test]
async fn a_signal_without_an_acknowledgement_is_sent_again() {
    let bench = Bench::new().await;
    app::signals(&bench.supervisor, &bench.common(), bench.pairing(), QUICK)
        .await
        .expect("start");
    opened(&bench, 3).await;
    bench
        .t3
        .emit(SETTLED, "t-1", &json!({ "outcome": "failed" }));
    let first = bench.guard.accept().await.signal().await;
    let mut guard = bench.guard.accept().await;
    let again = guard.signal().await;
    assert_eq!(first, again);
    guard.acknowledge(&again).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_rejected_token_is_replaced_and_the_streams_return() {
    let bench = Bench::new().await;
    app::signals(&bench.supervisor, &bench.common(), bench.pairing(), QUICK)
        .await
        .expect("start");
    opened(&bench, 3).await;
    bench.t3.forget_tokens();
    opened(&bench, 6).await;
    bench
        .t3
        .emit(SETTLED, "t-1", &json!({ "outcome": "failed" }));
    let mut guard = bench.guard.accept().await;
    let signal = guard.signal().await;
    guard.acknowledge(&signal).await;
    assert_eq!(bench.t3.world().accesses.len(), 2);
    bench.stop().await;
}

#[tokio::test]
async fn a_token_with_other_scopes_is_revoked_and_never_used() {
    let bench = Bench::new().await;
    bench.t3.world().granted = Some("orchestration:read orchestration:operate");
    app::signals(&bench.supervisor, &bench.common(), bench.pairing(), QUICK)
        .await
        .expect("start");
    let wait = async {
        while bench.t3.world().revoked == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(support::PATIENCE, wait)
        .await
        .expect("the token is revoked");
    bench.stop().await;
    assert!(bench.t3.world().tokens.is_empty());
    assert!(bench.t3.world().cursors.is_empty());
    assert!(!bench.state_dir().join("token.json").exists());
}

#[tokio::test]
async fn a_short_turn_ends_in_silence_and_an_unknown_one_does_not() {
    let bench = Bench::new().await;
    app::signals(&bench.supervisor, &bench.common(), bench.pairing(), QUICK)
        .await
        .expect("start");
    opened(&bench, 3).await;
    bench.t3.finish("t-short", "run-1", 5);
    bench.t3.finish("t-long", "run-1", 31);
    bench.t3.finish("t-unknown", "run-9", 5);
    let mut guard = bench.guard.accept().await;
    let mut references = Vec::new();
    for _ in 0..2 {
        let signal = guard.signal().await;
        guard.acknowledge(&signal).await;
        assert_eq!(
            signal.kind.as_known(),
            Some(SignalKind::SIGNAL_KIND_FINISHED)
        );
        references.push(signal.r#ref.clone());
    }
    assert_ne!(references[0], references[1]);
    let silence = tokio::time::timeout(Duration::from_millis(500), guard.signal()).await;
    assert!(silence.is_err());
    bench.stop().await;
    bench.assert_nowhere(&[CANARY]);
}

#[tokio::test]
async fn an_approval_answered_in_time_is_never_reported() {
    let bench = Bench::new().await;
    let patient = Quiet {
        answered_within: Duration::from_secs(5),
        ..QUICK
    };
    app::signals(&bench.supervisor, &bench.common(), bench.pairing(), patient)
        .await
        .expect("start");
    opened(&bench, 3).await;
    let mut guard = bench.guard.accept().await;
    let request = json!({ "requestId": "r-1", "kind": "approval" });
    bench.t3.put("t-1", "running", true);
    bench.t3.emit(NEEDS_INPUT, "t-1", &request);
    tokio::time::sleep(Duration::from_millis(500)).await;
    bench.t3.put("t-1", "running", false);
    bench.t3.emit(RESOLVED, "t-1", &request);
    let first = guard.signal().await;
    assert_eq!(
        first.kind.as_known(),
        Some(SignalKind::SIGNAL_KIND_RESOLVED)
    );
    guard.acknowledge(&first).await;
    bench.stop().await;
}

#[test]
fn the_times_are_thirty_and_fifteen_seconds() {
    let quiet = Quiet::default();
    assert_eq!(quiet.shortest_turn, Duration::from_secs(30));
    assert_eq!(quiet.answered_within, Duration::from_secs(15));
}
