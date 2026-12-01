use std::sync::Arc;
use std::time::Duration;

use crate::runner::{Event, FailureKind, Runner, RunnerError, SessionId, SessionSpec, TurnInput};

const EVENT_DEADLINE: Duration = Duration::from_secs(20);

pub struct Fixture {
    pub runner: Arc<dyn Runner>,
    pub instance: String,
    pub channel: String,
    pub hold_prompt: String,
}

pub type Factory<'a> = &'a dyn Fn() -> Fixture;

pub async fn run_all(factory: Factory<'_>) {
    session_ids_are_never_reused(factory).await;
    turn_ends_with_one_completion(factory).await;
    second_turn_resumes(factory).await;
    one_active_turn_per_session(factory).await;
    cancel_ends_the_turn_and_frees_the_session(factory).await;
    unknown_sessions_and_duplicates_are_rejected(factory).await;
    session_survives_a_new_runner(factory).await;
}

async fn collect(runner: &dyn Runner, id: &SessionId, text: &str) -> Vec<Event> {
    let stream = runner
        .turn(id.clone(), TurnInput::text(text))
        .await
        .expect("turn starts");
    tokio::time::timeout(EVENT_DEADLINE, stream.collect())
        .await
        .expect("turn finishes in time")
}

fn assert_completed(events: &[Event]) -> String {
    let terminals = events.iter().filter(|event| event.is_terminal()).count();
    assert_eq!(terminals, 1, "exactly one terminal event: {events:?}");
    let Some(Event::Completed { text, .. }) = events.last() else {
        panic!("turn must complete: {events:?}");
    };
    let deltas: String = events
        .iter()
        .filter_map(|event| match event {
            Event::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    if !deltas.is_empty() {
        assert_eq!(&deltas, text, "deltas add up to the final text");
    }
    text.clone()
}

pub async fn session_ids_are_never_reused(factory: Factory<'_>) {
    let first = factory();
    let second = factory();
    let spec = SessionSpec::new("conversation-a", first.channel.clone());
    let a = first.runner.start(spec.clone()).await.expect("start");
    let b = second.runner.start(spec).await.expect("start");
    assert_eq!(a.id, b.id);
    let again = second
        .runner
        .start(SessionSpec::new("conversation-a", first.channel.clone()))
        .await
        .expect("start");
    assert_ne!(a.id, again.id);
    assert!(!a.established);
    let other = first
        .runner
        .start(SessionSpec::new("conversation-b", first.channel.clone()))
        .await
        .expect("start");
    assert_ne!(a.id, other.id);
    assert!(first.runner.capabilities().cancel);
    first.runner.shutdown().await;
    second.runner.shutdown().await;
}

pub async fn turn_ends_with_one_completion(factory: Factory<'_>) {
    let fixture = factory();
    let handle = fixture
        .runner
        .start(SessionSpec::new("complete", fixture.channel.clone()))
        .await
        .expect("start");
    let text = assert_completed(&collect(fixture.runner.as_ref(), &handle.id, "hello").await);
    assert!(!text.is_empty());
    assert!(
        fixture
            .runner
            .session(&handle.id)
            .expect("known")
            .established
    );
    fixture.runner.shutdown().await;
}

pub async fn second_turn_resumes(factory: Factory<'_>) {
    let fixture = factory();
    let handle = fixture
        .runner
        .start(SessionSpec::new("resume", fixture.channel.clone()))
        .await
        .expect("start");
    assert_completed(&collect(fixture.runner.as_ref(), &handle.id, "first").await);
    let text = assert_completed(&collect(fixture.runner.as_ref(), &handle.id, "second").await);
    assert!(
        text.contains("resumed"),
        "second turn runs on the established session: {text}"
    );
    fixture.runner.shutdown().await;
}

pub async fn one_active_turn_per_session(factory: Factory<'_>) {
    let fixture = factory();
    let handle = fixture
        .runner
        .start(SessionSpec::new("busy", fixture.channel.clone()))
        .await
        .expect("start");
    let held = fixture
        .runner
        .turn(handle.id.clone(), TurnInput::text(&fixture.hold_prompt))
        .await
        .expect("turn");
    let second = fixture
        .runner
        .turn(handle.id.clone(), TurnInput::text("again"));
    tokio::pin!(second);
    for _ in 0..20 {
        assert!(
            futures::poll!(second.as_mut()).is_pending(),
            "second concurrent turn waits for the first"
        );
        tokio::task::yield_now().await;
    }
    assert!(
        fixture
            .runner
            .cancel(handle.id.clone())
            .await
            .expect("cancel")
    );
    let _ = tokio::time::timeout(EVENT_DEADLINE, held.collect()).await;
    let queued = tokio::time::timeout(EVENT_DEADLINE, second)
        .await
        .expect("queued turn starts")
        .expect("queued turn");
    let events = tokio::time::timeout(EVENT_DEADLINE, queued.collect())
        .await
        .expect("queued turn ends");
    assert!(
        matches!(events.last(), Some(Event::Completed { .. })),
        "queued turn completes after the first: {events:?}"
    );
    fixture.runner.shutdown().await;
}

pub async fn cancel_ends_the_turn_and_frees_the_session(factory: Factory<'_>) {
    let fixture = factory();
    let handle = fixture
        .runner
        .start(SessionSpec::new("cancel", fixture.channel.clone()))
        .await
        .expect("start");
    assert!(
        !fixture
            .runner
            .cancel(handle.id.clone())
            .await
            .expect("idle cancel")
    );
    let held = fixture
        .runner
        .turn(handle.id.clone(), TurnInput::text(&fixture.hold_prompt))
        .await
        .expect("turn");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        fixture
            .runner
            .cancel(handle.id.clone())
            .await
            .expect("cancel")
    );
    let events = tokio::time::timeout(EVENT_DEADLINE, held.collect())
        .await
        .expect("cancel is prompt");
    assert!(
        matches!(
            events.last(),
            Some(Event::Failed {
                kind: FailureKind::Cancelled,
                ..
            })
        ),
        "cancelled turn ends with Cancelled: {events:?}"
    );
    assert_completed(&collect(fixture.runner.as_ref(), &handle.id, "after cancel").await);
    fixture.runner.shutdown().await;
}

pub async fn unknown_sessions_and_duplicates_are_rejected(factory: Factory<'_>) {
    let fixture = factory();
    let unknown = SessionId::derive(&fixture.instance, "never-started", 0);
    assert!(matches!(
        fixture
            .runner
            .turn(unknown.clone(), TurnInput::text("x"))
            .await,
        Err(RunnerError::UnknownSession(_))
    ));
    assert!(matches!(
        fixture.runner.cancel(unknown).await,
        Err(RunnerError::UnknownSession(_))
    ));
    let spec = SessionSpec::new("duplicate", fixture.channel.clone());
    fixture.runner.start(spec.clone()).await.expect("start");
    assert!(matches!(
        fixture.runner.start(spec).await,
        Err(RunnerError::SessionExists(_))
    ));
    fixture.runner.shutdown().await;
}

pub async fn session_survives_a_new_runner(factory: Factory<'_>) {
    let first = factory();
    let handle = first
        .runner
        .start(SessionSpec::new("restart", first.channel.clone()))
        .await
        .expect("start");
    assert_completed(&collect(first.runner.as_ref(), &handle.id, "before restart").await);
    let stored = first.runner.session(&handle.id).expect("known");
    first.runner.shutdown().await;
    let second = factory();
    let resumed = second.runner.resume(stored).await.expect("resume");
    assert!(resumed.established);
    let text =
        assert_completed(&collect(second.runner.as_ref(), &resumed.id, "after restart").await);
    assert!(text.contains("resumed"), "{text}");
    second.runner.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeRunner, HOLD_PROMPT};

    #[tokio::test]
    async fn fake_runner_satisfies_the_contract() {
        let factory = || Fixture {
            runner: FakeRunner::new(),
            instance: "contract".into(),
            channel: "chat".into(),
            hold_prompt: HOLD_PROMPT.into(),
        };
        run_all(&factory).await;
    }
}
