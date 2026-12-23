use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use backon::{BackoffBuilder, ExponentialBuilder};
use futures_util::stream::{FuturesUnordered, StreamExt as _};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

mod heartbeat;
mod scheduler_queue;

pub use heartbeat::Heartbeat;
pub use scheduler_queue::SchedulerQueue;

const SETTLE_DELAYS: [Duration; 2] = [Duration::from_millis(250), Duration::from_secs(1)];
const RETRY_AFTER_MAX_SECONDS: i32 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub source_id: String,
    pub task_type: String,
    pub queue: String,
    pub label: String,
    pub payload: String,
    pub action: Action,
    pub source: Source,
    pub attempts: i32,
    pub max_attempts: i32,
    pub due_unix: i64,
    pub occurrence_unix: i64,
    pub lease_until_unix: i64,
}

impl Event {
    #[must_use]
    pub fn is_last_attempt(&self) -> bool {
        self.max_attempts > 0 && self.attempts >= self.max_attempts
    }

    #[must_use]
    pub fn retry_after_seconds(&self) -> i32 {
        let exponent = u32::try_from(self.attempts.max(1)).unwrap_or(1);
        2_i32
            .checked_pow(exponent)
            .map_or(RETRY_AFTER_MAX_SECONDS, |delay| {
                delay.min(RETRY_AFTER_MAX_SECONDS)
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Fire,
    Stop,
    Other(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Unspecified,
    Alarm,
    Reminder,
    Timer,
    Scenario,
    Task,
    Other(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckOutcome {
    Delivered,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered(String),
    Failed(String),
    Skipped(String),
    Retry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseRequest {
    pub consumer_id: String,
    pub queue: String,
    pub lease_seconds: i32,
    pub limit: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ack {
    pub event_id: String,
    pub consumer_id: String,
    pub outcome: AckOutcome,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub event_id: String,
    pub consumer_id: String,
    pub retry_after_seconds: i32,
    pub not_started: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum QueueError {
    #[error("queue: {0}")]
    Client(#[from] home_proto::SchedulerError),
    #[error("queue: {detail}")]
    Other { detail: String },
}

impl QueueError {
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Client(error) => error.is_transient(),
            Self::Other { .. } => true,
        }
    }

    #[must_use]
    pub fn other(detail: impl Into<String>) -> Self {
        Self::Other {
            detail: detail.into(),
        }
    }
}

pub trait Queue: Send + Sync {
    fn lease(
        &self,
        request: LeaseRequest,
    ) -> impl Future<Output = Result<Vec<Event>, QueueError>> + Send;

    fn ack(&self, ack: Ack) -> impl Future<Output = Result<(), QueueError>> + Send;

    fn release(&self, _release: Release) -> impl Future<Output = Result<(), QueueError>> + Send {
        std::future::ready(Ok(()))
    }
}

pub trait Handler: Send + Sync {
    fn handle(&self, event: &Event) -> impl Future<Output = Outcome> + Send;

    fn order(&self, _events: &mut Vec<Event>) {}

    fn concurrent(&self, _event: &Event) -> bool {
        false
    }
}

impl<T: Handler + ?Sized> Handler for Arc<T> {
    fn handle(&self, event: &Event) -> impl Future<Output = Outcome> + Send {
        self.as_ref().handle(event)
    }

    fn order(&self, events: &mut Vec<Event>) {
        self.as_ref().order(events);
    }

    fn concurrent(&self, event: &Event) -> bool {
        self.as_ref().concurrent(event)
    }
}

pub trait Gate: Send + Sync {
    fn ready(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>>;
}

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub lease: LeaseRequest,
    pub poll_interval: Duration,
    pub retry_min: Duration,
    pub retry_max: Duration,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            lease: LeaseRequest {
                consumer_id: String::new(),
                queue: String::new(),
                lease_seconds: 120,
                limit: 10,
            },
            poll_interval: Duration::from_secs(1),
            retry_min: Duration::from_secs(2),
            retry_max: Duration::from_secs(60),
        }
    }
}

pub struct Worker<Q, H> {
    queue: Q,
    handler: H,
    gate: Option<Box<dyn Gate>>,
    heartbeat: Option<Heartbeat>,
    config: WorkerConfig,
}

impl<Q, H> Worker<Q, H>
where
    Q: Queue,
    H: Handler,
{
    #[must_use]
    pub fn new(queue: Q, handler: H, config: WorkerConfig) -> Self {
        Self {
            queue,
            handler,
            gate: None,
            heartbeat: None,
            config,
        }
    }

    #[must_use]
    pub fn with_gate(mut self, gate: impl Gate + 'static) -> Self {
        self.gate = Some(Box::new(gate));
        self
    }

    #[must_use]
    pub fn with_heartbeat(mut self, heartbeat: Heartbeat) -> Self {
        self.heartbeat = Some(heartbeat);
        self
    }

    pub async fn run(&self, cancel: CancellationToken) {
        let (sender, receiver) = mpsc::unbounded_channel();
        tokio::join!(
            self.lease_loop(sender, &cancel),
            self.concurrent_loop(receiver)
        );
    }

    async fn concurrent_loop(&self, mut events: mpsc::UnboundedReceiver<Event>) {
        let mut running = FuturesUnordered::new();
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Some(event) => running.push(async move {
                        let outcome = self.handler.handle(&event).await;
                        self.settle(&event, outcome).await;
                    }),
                    None => break,
                },
                Some(()) = running.next() => {}
            }
        }
        while running.next().await.is_some() {}
    }

    async fn lease_loop(
        &self,
        concurrent: mpsc::UnboundedSender<Event>,
        cancel: &CancellationToken,
    ) {
        let mut retry = backoff(self.config.retry_min, self.config.retry_max);
        let mut failing = false;
        loop {
            if cancel.is_cancelled() {
                return;
            }
            self.beat();

            if let Some(gate) = &self.gate {
                let ready = tokio::select! {
                    ready = gate.ready() => ready,
                    () = cancel.cancelled() => return,
                };
                if !ready {
                    if !wait(self.config.poll_interval, cancel).await {
                        return;
                    }
                    continue;
                }
            }

            let mut events = match tokio::select! {
                result = self.queue.lease(self.config.lease.clone()) => result,
                () = cancel.cancelled() => return,
            } {
                Ok(events) => {
                    if std::mem::take(&mut failing) {
                        tracing::info!(queue = %self.config.lease.queue, "leasing works again");
                    }
                    retry = backoff(self.config.retry_min, self.config.retry_max);
                    events
                }
                Err(error) => {
                    if !std::mem::replace(&mut failing, true) {
                        tracing::warn!(%error, queue = %self.config.lease.queue, "lease failed; retrying");
                    }
                    if !wait_retry(&mut retry, self.config.retry_max, cancel).await {
                        return;
                    }
                    continue;
                }
            };

            if events.is_empty() {
                if !wait(self.config.poll_interval, cancel).await {
                    return;
                }
                continue;
            }

            self.handler.order(&mut events);
            if !self.handle_batch(events, &concurrent, cancel).await
                && !wait_retry(&mut retry, self.config.retry_max, cancel).await
            {
                return;
            }
        }
    }

    async fn handle_batch(
        &self,
        events: Vec<Event>,
        concurrent: &mpsc::UnboundedSender<Event>,
        cancel: &CancellationToken,
    ) -> bool {
        let mut events = events.into_iter();
        while let Some(event) = events.next() {
            self.beat();
            if cancel.is_cancelled() {
                self.release_unstarted(std::iter::once(event).chain(events))
                    .await;
                return true;
            }
            if self.handler.concurrent(&event) {
                if let Err(unsent) = concurrent.send(event) {
                    self.release_unstarted(std::iter::once(unsent.0)).await;
                }
                continue;
            }
            let outcome = tokio::select! {
                outcome = self.handler.handle(&event) => outcome,
                () = cancel.cancelled() => {
                    self.release_unstarted(events).await;
                    return true;
                }
            };
            if !self.settle(&event, outcome).await {
                self.release_unstarted(events).await;
                return false;
            }
        }
        true
    }

    async fn settle(&self, event: &Event, outcome: Outcome) -> bool {
        let (outcome, detail) = match outcome {
            Outcome::Delivered(detail) => (AckOutcome::Delivered, detail),
            Outcome::Failed(detail) => (AckOutcome::Failed, detail),
            Outcome::Skipped(detail) => (AckOutcome::Skipped, detail),
            Outcome::Retry => {
                return self
                    .release(event, event.retry_after_seconds(), false)
                    .await;
            }
        };
        let ack = Ack {
            event_id: event.id.clone(),
            consumer_id: self.config.lease.consumer_id.clone(),
            outcome,
            detail,
        };
        let result = with_retries(|| self.queue.ack(ack.clone())).await;
        report("ack", event, result)
    }

    async fn release(&self, event: &Event, retry_after_seconds: i32, not_started: bool) -> bool {
        let release = Release {
            event_id: event.id.clone(),
            consumer_id: self.config.lease.consumer_id.clone(),
            retry_after_seconds,
            not_started,
        };
        let result = with_retries(|| self.queue.release(release.clone())).await;
        report("release", event, result)
    }

    async fn release_unstarted(&self, events: impl Iterator<Item = Event>) {
        for event in events {
            if !self.release(&event, 0, true).await {
                return;
            }
        }
    }

    fn beat(&self) {
        if let Some(heartbeat) = &self.heartbeat {
            heartbeat.beat();
        }
    }
}

async fn with_retries<F>(mut call: impl FnMut() -> F) -> Result<(), QueueError>
where
    F: Future<Output = Result<(), QueueError>>,
{
    for delay in SETTLE_DELAYS {
        match call().await {
            Err(error) if error.is_transient() => tokio::time::sleep(delay).await,
            result => return result,
        }
    }
    call().await
}

fn report(operation: &str, event: &Event, result: Result<(), QueueError>) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, event_id = %event.id, "event {operation} failed; the lease will expire");
            !error.is_transient()
        }
    }
}

fn backoff(min: Duration, max: Duration) -> impl backon::Backoff {
    ExponentialBuilder::new()
        .with_min_delay(min)
        .with_max_delay(max)
        .with_factor(2.0)
        .with_jitter()
        .without_max_times()
        .build()
}

async fn wait_retry(
    retry: &mut impl backon::Backoff,
    max: Duration,
    cancel: &CancellationToken,
) -> bool {
    let delay = retry.next().unwrap_or(max);
    wait(delay, cancel).await
}

async fn wait(delay: Duration, cancel: &CancellationToken) -> bool {
    if delay.is_zero() {
        return !cancel.is_cancelled();
    }
    tokio::select! {
        () = cancel.cancelled() => false,
        () = tokio::time::sleep(delay) => true,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio_util::sync::CancellationToken;

    use super::{
        Ack, AckOutcome, Action, Event, Gate, Handler, LeaseRequest, Outcome, Queue, QueueError,
        Release, Source, Worker, WorkerConfig, backoff,
    };

    #[derive(Default)]
    struct FakeQueue {
        leases: Mutex<VecDeque<Result<Vec<Event>, QueueError>>>,
        acks: Mutex<Vec<Ack>>,
        releases: Mutex<Vec<Release>>,
        ack_failures: AtomicUsize,
        lease_calls: AtomicUsize,
    }

    impl FakeQueue {
        fn with(leases: Vec<Result<Vec<Event>, QueueError>>) -> Arc<Self> {
            Arc::new(Self {
                leases: Mutex::new(leases.into_iter().collect()),
                ..Self::default()
            })
        }

        fn ack_count(&self) -> usize {
            self.acks.lock().expect("lock").len()
        }

        fn acked(&self) -> Vec<Ack> {
            self.acks.lock().expect("lock").clone()
        }

        fn released(&self) -> Vec<Release> {
            self.releases.lock().expect("lock").clone()
        }

        fn lease_calls(&self) -> usize {
            self.lease_calls.load(Ordering::SeqCst)
        }
    }

    impl Queue for Arc<FakeQueue> {
        fn lease(
            &self,
            _request: LeaseRequest,
        ) -> impl std::future::Future<Output = Result<Vec<Event>, QueueError>> + Send {
            self.lease_calls.fetch_add(1, Ordering::SeqCst);
            let next = self.leases.lock().expect("lock").pop_front();
            async move { next.unwrap_or(Ok(Vec::new())) }
        }

        fn ack(
            &self,
            ack: Ack,
        ) -> impl std::future::Future<Output = Result<(), QueueError>> + Send {
            let fails = self
                .ack_failures
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
            if !fails {
                self.acks.lock().expect("lock").push(ack);
            }
            std::future::ready(if fails {
                Err(QueueError::other("ack"))
            } else {
                Ok(())
            })
        }

        fn release(
            &self,
            release: Release,
        ) -> impl std::future::Future<Output = Result<(), QueueError>> + Send {
            self.releases.lock().expect("lock").push(release);
            std::future::ready(Ok(()))
        }
    }

    struct FakeHandler {
        outcomes: Mutex<VecDeque<Outcome>>,
        seen: Mutex<Vec<String>>,
    }

    impl FakeHandler {
        fn with(outcomes: Vec<Outcome>) -> Arc<Self> {
            Arc::new(Self {
                outcomes: Mutex::new(outcomes.into_iter().collect()),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl Handler for FakeHandler {
        fn handle(&self, event: &Event) -> impl Future<Output = Outcome> + Send {
            self.seen.lock().expect("lock").push(event.id.clone());
            let next = self
                .outcomes
                .lock()
                .expect("lock")
                .pop_front()
                .unwrap_or(Outcome::Retry);
            std::future::ready(next)
        }
    }

    struct OrderingHandler {
        seen: Mutex<Vec<String>>,
    }

    impl OrderingHandler {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl Handler for OrderingHandler {
        fn handle(&self, event: &Event) -> impl Future<Output = Outcome> + Send {
            self.seen.lock().expect("lock").push(event.id.clone());
            std::future::ready(Outcome::Delivered(String::new()))
        }

        fn order(&self, events: &mut Vec<Event>) {
            events.reverse();
        }
    }

    struct ClosedGate;

    impl Gate for ClosedGate {
        fn ready(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
            Box::pin(std::future::ready(false))
        }
    }

    struct OpenGate;

    impl Gate for OpenGate {
        fn ready(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
            Box::pin(std::future::ready(true))
        }
    }

    fn event(id: &str) -> Event {
        Event {
            id: id.to_owned(),
            source_id: "source-1".to_owned(),
            task_type: "test.ping".to_owned(),
            queue: "test".to_owned(),
            label: String::new(),
            payload: "{}".to_owned(),
            action: Action::Fire,
            source: Source::Task,
            attempts: 1,
            max_attempts: 10,
            due_unix: 0,
            occurrence_unix: 0,
            lease_until_unix: 0,
        }
    }

    fn config() -> WorkerConfig {
        WorkerConfig {
            lease: LeaseRequest {
                consumer_id: "executor".to_owned(),
                queue: "test".to_owned(),
                lease_seconds: 120,
                limit: 1,
            },
            poll_interval: Duration::from_millis(5),
            retry_min: Duration::from_millis(5),
            retry_max: Duration::from_millis(20),
        }
    }

    async fn wait_for(condition: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while !condition() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("condition timed out");
    }

    #[tokio::test]
    async fn delivered_outcome_acks_delivered() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1")])]);
        let handler = FakeHandler::with(vec![Outcome::Delivered("done".to_owned())]);
        let worker = Worker::new(queue.clone(), handler, config());
        let cancel = CancellationToken::new();

        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 1).await;
        cancel.cancel();
        run.await.expect("join");

        let acks = queue.acked();
        assert_eq!(acks.len(), 1);
        assert_eq!(acks[0].event_id, "ev_1");
        assert_eq!(acks[0].consumer_id, "executor");
        assert_eq!(acks[0].outcome, AckOutcome::Delivered);
        assert_eq!(acks[0].detail, "done");
    }

    #[tokio::test]
    async fn failed_outcome_acks_failed() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1")])]);
        let handler = FakeHandler::with(vec![Outcome::Failed("bad payload".to_owned())]);
        let worker = Worker::new(queue.clone(), handler, config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 1).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(queue.acked()[0].outcome, AckOutcome::Failed);
        assert_eq!(queue.acked()[0].detail, "bad payload");
    }

    #[tokio::test]
    async fn skipped_outcome_acks_skipped() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1")])]);
        let handler = FakeHandler::with(vec![Outcome::Skipped("stale".to_owned())]);
        let worker = Worker::new(queue.clone(), handler, config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 1).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(queue.acked()[0].outcome, AckOutcome::Skipped);
        assert_eq!(queue.acked()[0].detail, "stale");
    }

    #[tokio::test]
    async fn retry_releases_the_event_with_a_growing_delay() {
        let mut second = event("ev_1");
        second.attempts = 5;
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1")]), Ok(vec![second])]);
        let handler = FakeHandler::with(vec![Outcome::Retry, Outcome::Retry]);
        let worker = Worker::new(queue.clone(), handler, config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.released().len() == 2).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(queue.ack_count(), 0, "retry must not ack");
        let released = queue.released();
        assert_eq!(released[0].consumer_id, "executor");
        assert_eq!(released[0].retry_after_seconds, 2);
        assert_eq!(released[1].retry_after_seconds, 32);
        assert!(released.iter().all(|release| !release.not_started));
    }

    #[tokio::test]
    async fn a_short_ack_failure_is_repeated_and_the_batch_goes_on() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1"), event("ev_2")])]);
        queue.ack_failures.store(1, Ordering::SeqCst);
        let handler = FakeHandler::with(vec![
            Outcome::Delivered(String::new()),
            Outcome::Delivered(String::new()),
        ]);
        let worker = Worker::new(queue.clone(), handler.clone(), config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 2).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(*handler.seen.lock().expect("lock"), ["ev_1", "ev_2"]);
    }

    #[tokio::test]
    async fn a_failed_ack_gives_the_rest_of_the_batch_back() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1"), event("ev_2"), event("ev_3")])]);
        queue.ack_failures.store(3, Ordering::SeqCst);
        let handler = FakeHandler::with(vec![Outcome::Delivered(String::new())]);
        let worker = Worker::new(queue.clone(), handler.clone(), config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.released().len() == 2).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(*handler.seen.lock().expect("lock"), ["ev_1"]);
        for (release, id) in queue.released().iter().zip(["ev_2", "ev_3"]) {
            assert_eq!(release.event_id, id);
            assert_eq!(release.retry_after_seconds, 0);
            assert!(release.not_started);
        }
    }

    struct SlowHandler {
        concurrent: bool,
        finish: CancellationToken,
    }

    impl Handler for SlowHandler {
        async fn handle(&self, event: &Event) -> Outcome {
            if event.action == Action::Fire {
                self.finish.cancelled().await;
            } else {
                self.finish.cancel();
            }
            Outcome::Delivered(event.id.clone())
        }

        fn concurrent(&self, event: &Event) -> bool {
            self.concurrent && event.action == Action::Fire
        }
    }

    #[tokio::test]
    async fn a_concurrent_event_does_not_hold_up_a_later_stop() {
        let mut stop = event("ev_stop");
        stop.action = Action::Stop;
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_run")]), Ok(vec![stop])]);
        let handler = SlowHandler {
            concurrent: true,
            finish: CancellationToken::new(),
        };
        let worker = Worker::new(queue.clone(), handler, config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 2).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(queue.acked()[0].event_id, "ev_stop");
    }

    #[tokio::test]
    async fn shutdown_gives_back_the_events_that_were_not_started() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1"), event("ev_2")])]);
        let handler = SlowHandler {
            concurrent: false,
            finish: CancellationToken::new(),
        };
        let worker = Worker::new(queue.clone(), handler, config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.lease_calls() == 1).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
        run.await.expect("join");
        let released = queue.released();
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].event_id, "ev_2");
    }

    #[test]
    fn the_retry_delay_is_capped() {
        let delays: Vec<i32> = [0, 1, 2, 8, 9, 40]
            .into_iter()
            .map(|attempts| {
                let mut event = event("ev_1");
                event.attempts = attempts;
                event.retry_after_seconds()
            })
            .collect();
        assert_eq!(delays, [2, 2, 4, 256, 300, 300]);
    }

    #[tokio::test]
    async fn a_closed_gate_never_leases() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1")])]);
        let handler = FakeHandler::with(vec![Outcome::Delivered(String::new())]);
        let worker = Worker::new(queue.clone(), handler, config()).with_gate(ClosedGate);
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(queue.lease_calls(), 0);
        assert_eq!(queue.ack_count(), 0);
    }

    #[tokio::test]
    async fn an_open_gate_leases_normally() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1")])]);
        let handler = FakeHandler::with(vec![Outcome::Delivered(String::new())]);
        let worker = Worker::new(queue.clone(), handler, config()).with_gate(OpenGate);
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 1).await;
        cancel.cancel();
        run.await.expect("join");
    }

    #[tokio::test]
    async fn the_order_hook_reorders_the_batch_before_handling() {
        let queue = FakeQueue::with(vec![Ok(vec![event("ev_1"), event("ev_2")])]);
        let handler = OrderingHandler::new();
        let worker = Worker::new(queue.clone(), handler.clone(), config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 2).await;
        cancel.cancel();
        run.await.expect("join");
        assert_eq!(
            *handler.seen.lock().expect("lock"),
            vec!["ev_2".to_owned(), "ev_1".to_owned()]
        );
        let acks = queue.acked();
        assert_eq!(acks[0].event_id, "ev_2");
        assert_eq!(acks[1].event_id, "ev_1");
    }

    #[tokio::test]
    async fn cancellation_stops_a_waiting_worker() {
        let queue = FakeQueue::with(Vec::new());
        let handler = FakeHandler::with(Vec::new());
        let mut config = config();
        config.poll_interval = Duration::from_secs(3600);
        let worker = Worker::new(queue.clone(), handler, config);
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.lease_calls() >= 1).await;
        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(1), run)
            .await
            .expect("worker stopped on cancellation")
            .expect("join");
    }

    #[tokio::test]
    async fn queue_errors_back_off_and_the_worker_recovers() {
        let queue = FakeQueue::with(vec![
            Err(QueueError::other("dial")),
            Err(QueueError::other("dial")),
            Ok(vec![event("ev_1")]),
        ]);
        let handler = FakeHandler::with(vec![Outcome::Delivered(String::new())]);
        let worker = Worker::new(queue.clone(), handler, config());
        let cancel = CancellationToken::new();
        let run = tokio::spawn({
            let cancel = cancel.clone();
            async move { worker.run(cancel).await }
        });
        wait_for(|| queue.ack_count() == 1).await;
        cancel.cancel();
        run.await.expect("join");
        assert!(queue.lease_calls() >= 3);
    }

    #[test]
    fn backoff_starts_at_the_minimum_and_is_capped() {
        let mut retry = backoff(Duration::from_millis(10), Duration::from_millis(60));
        let delays: Vec<Duration> = std::iter::from_fn(|| retry.next()).take(6).collect();
        assert_eq!(delays.len(), 6);
        assert!(delays[0] >= Duration::from_millis(10));
        assert!(delays[0] <= Duration::from_millis(20));
        assert!(delays[1] >= Duration::from_millis(20));
        assert!(delays[1] <= Duration::from_millis(40));
        assert!(delays[2] >= Duration::from_millis(40));
        assert!(delays[2] <= Duration::from_millis(80));
        assert!(
            delays
                .iter()
                .all(|delay| *delay <= Duration::from_millis(120)),
            "jitter must stay within the cap: {delays:?}"
        );
    }
}
