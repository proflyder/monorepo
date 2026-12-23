use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use home_runtime::Supervisor;
use home_worker::{Event, Handler, LeaseRequest, Outcome};
use tokio_util::sync::CancellationToken;

use super::queue::{Enqueued, Producer};
use super::{Gateway, HaAnnouncer};
use crate::domain::announce::answer_text;
use crate::domain::clock::Clock;
use crate::domain::profile::Profile;
use crate::domain::queue_payload::{PendingResult, RESULT_QUEUE};
use crate::domain::routing::Announcement;

pub const RESUME_AFTER: Duration = Duration::from_secs(60);
const RESULT_LEASE_SECONDS: i32 = 60;
const RESULT_LEASE_LIMIT: i32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    Polling,
    Settled,
}

#[derive(Debug, Clone)]
pub struct ResultsOptions {
    pub max_chars: usize,
    pub timeout: Duration,
    pub wait: u64,
    pub retry: Duration,
    pub ttl_seconds: i64,
}

impl Default for ResultsOptions {
    fn default() -> Self {
        Self {
            max_chars: 200,
            timeout: Duration::from_secs(900),
            wait: 25,
            retry: Duration::from_secs(2),
            ttl_seconds: 10_800,
        }
    }
}

pub struct Results {
    gateway: Arc<Gateway>,
    announcer: Arc<HaAnnouncer>,
    producer: Option<Arc<Producer>>,
    options: ResultsOptions,
    supervisor: Supervisor,
    clock: Arc<dyn Clock>,
    progress: Mutex<HashMap<String, Progress>>,
}

impl std::fmt::Debug for Results {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Results")
            .field("options", &self.options)
            .field("queue", &self.producer.is_some())
            .finish_non_exhaustive()
    }
}

impl Results {
    #[must_use]
    pub fn new(
        gateway: Arc<Gateway>,
        announcer: Arc<HaAnnouncer>,
        producer: Option<Arc<Producer>>,
        options: ResultsOptions,
        supervisor: Supervisor,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            gateway,
            announcer,
            producer,
            options,
            supervisor,
            clock,
            progress: Mutex::new(HashMap::new()),
        }
    }

    pub fn start(self: &Arc<Self>, announcement: &Announcement, profile: Profile) {
        let timeout = i64::try_from(self.options.timeout.as_secs()).unwrap_or(i64::MAX);
        let pending = PendingResult {
            thread_id: announcement.thread_id.clone(),
            after_seq: announcement.after_seq,
            profile: profile.as_str().to_owned(),
            deadline_unix: self.now().saturating_add(timeout),
        };
        if !self.begin(&pending) {
            return;
        }
        let this = Arc::clone(self);
        self.supervisor.spawn("result", async move {
            let (enqueued, settled) =
                tokio::join!(this.remember(&pending), this.follow(&pending, profile));
            this.finish(&pending, settled && enqueued != Enqueued::Refused);
        });
    }

    fn resume(self: &Arc<Self>, pending: PendingResult, profile: Profile) {
        if !self.begin(&pending) {
            return;
        }
        let this = Arc::clone(self);
        self.supervisor.spawn("result", async move {
            let settled = this.follow(&pending, profile).await;
            this.finish(&pending, settled);
        });
    }

    async fn follow(&self, pending: &PendingResult, profile: Profile) -> bool {
        let left = pending.deadline_unix.saturating_sub(self.now());
        let budget = Duration::from_secs(u64::try_from(left).unwrap_or(0))
            .max(self.options.retry * 2 + Duration::from_secs(self.options.wait));
        self.poll(
            &Announcement {
                thread_id: pending.thread_id.clone(),
                after_seq: pending.after_seq,
            },
            profile,
            budget.min(self.options.timeout),
            &self.supervisor.token(),
        )
        .await
    }

    fn finish(&self, pending: &PendingResult, awaits_reminder: bool) {
        let mut progress = self.progress();
        if awaits_reminder {
            progress.insert(pending.key(), Progress::Settled);
        } else {
            progress.remove(&pending.key());
        }
    }

    fn begin(&self, pending: &PendingResult) -> bool {
        let mut progress = self.progress();
        if progress.contains_key(&pending.key()) {
            return false;
        }
        progress.insert(pending.key(), Progress::Polling);
        true
    }

    fn progress(&self) -> std::sync::MutexGuard<'_, HashMap<String, Progress>> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> i64 {
        self.clock.now().unix_timestamp()
    }

    async fn remember(&self, pending: &PendingResult) -> Enqueued {
        match &self.producer {
            Some(producer) => producer.remember(pending, RESUME_AFTER).await,
            None => Enqueued::Refused,
        }
    }

    pub async fn poll(
        &self,
        announcement: &Announcement,
        profile: Profile,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        let mut status = String::from("timeout");
        let mut speech = String::new();
        let mut completed_seq = None;
        let mut finished = false;

        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait = self.options.wait.min(remaining.as_secs().max(1));
            let result = tokio::select! {
                () = cancel.cancelled() => return false,
                result = self.gateway.result(&announcement.thread_id, announcement.after_seq, wait) => result,
            };
            match result {
                Err(_) => {
                    status.clear();
                    status.push_str("gateway_error");
                    if Instant::now() + self.options.retry >= deadline {
                        finished = true;
                        break;
                    }
                    if !sleep(cancel, self.options.retry).await {
                        return false;
                    }
                }
                Ok(response) => {
                    status = response.status;
                    if status == "running" || status == "starting" {
                        status.clear();
                        status.push_str("running");
                        continue;
                    }
                    speech = response.speech.unwrap_or_default();
                    completed_seq = response.completed_seq;
                    finished = true;
                    break;
                }
            }
        }
        if !finished {
            status.clear();
            status.push_str("timeout");
        }

        let Some(text) = answer_text(&status, &speech, self.options.max_chars) else {
            tracing::info!(
                event = "announce",
                thread = %announcement.thread_id,
                outcome = %status_or_unknown(&status),
                announced = false,
                listen = false,
                "late answer not spoken"
            );
            return true;
        };

        if let Some(producer) = &self.producer
            && producer.enabled()
        {
            let seq = completed_seq.map_or_else(
                || format!("after:{}", announcement.after_seq),
                |seq| format!("done:{seq}"),
            );
            let enqueued = producer
                .enqueue(&text, profile, &announcement.thread_id, &seq)
                .await;
            tracing::info!(
                event = "queue_enqueue",
                thread = %announcement.thread_id,
                profile = profile.as_str(),
                outcome = %status_or_unknown(&status),
                enqueued = ?enqueued,
                "late answer sent to the queue"
            );
            match enqueued {
                Enqueued::Stored => return true,
                Enqueued::Unknown => return false,
                Enqueued::Refused => {}
            }
        }

        let (announced, listening) = self.announcer.announce(&text).await;
        tracing::info!(
            event = "announce",
            thread = %announcement.thread_id,
            outcome = %status_or_unknown(&status),
            announced,
            listen = listening,
            "late answer announced"
        );
        true
    }
}

#[derive(Debug, Clone)]
pub struct PendingResultHandler {
    results: Arc<Results>,
}

impl PendingResultHandler {
    #[must_use]
    pub fn new(results: Arc<Results>) -> Self {
        Self { results }
    }
}

impl Handler for PendingResultHandler {
    async fn handle(&self, event: &Event) -> Outcome {
        let Ok(pending) = serde_json::from_str::<PendingResult>(&event.payload) else {
            return Outcome::Skipped("invalid_payload".to_owned());
        };
        let Some(profile) = Profile::parse(&pending.profile) else {
            return Outcome::Skipped("invalid_payload".to_owned());
        };
        let results = &self.results;
        let settled = {
            let mut progress = results.progress();
            let settled = progress.get(&pending.key()) == Some(&Progress::Settled);
            if settled {
                progress.remove(&pending.key());
            }
            settled
        };
        if settled {
            return Outcome::Delivered(String::new());
        }
        let expires = pending
            .deadline_unix
            .saturating_add(results.options.ttl_seconds);
        if results.now() > expires {
            return Outcome::Skipped("stale".to_owned());
        }
        if results.remember(&pending).await != Enqueued::Stored {
            return Outcome::Retry;
        }
        results.resume(pending, profile);
        Outcome::Delivered("following".to_owned())
    }
}

#[must_use]
pub fn result_lease_request(consumer_id: &str) -> LeaseRequest {
    LeaseRequest {
        consumer_id: consumer_id.to_owned(),
        queue: RESULT_QUEUE.to_owned(),
        lease_seconds: RESULT_LEASE_SECONDS,
        limit: RESULT_LEASE_LIMIT,
    }
}

fn status_or_unknown(status: &str) -> &str {
    if status.is_empty() { "unknown" } else { status }
}

pub async fn sleep(cancel: &CancellationToken, delay: Duration) -> bool {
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
    use std::sync::Arc;
    use std::time::Duration;

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::{IntoResponse as _, Response};
    use axum::routing::post;
    use axum::{Json, Router};
    use home_worker::{Action, Event, Handler as _, Outcome, Source};
    use serde_json::{Value, json};
    use tokio_util::sync::CancellationToken;

    use super::{PendingResultHandler, RESULT_QUEUE, Results, ResultsOptions};
    use crate::domain::clock::SystemClock;
    use crate::domain::profile::Profile;
    use crate::domain::queue_payload::PendingResult;
    use crate::domain::routing::Announcement;
    use crate::services::{Gateway, HaAccess, HaAnnouncer, Producer, SchedulerAccess};

    #[derive(Clone, Default)]
    struct Spoken(Arc<std::sync::Mutex<Vec<String>>>);

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        format!("http://{address}")
    }

    fn gateway(base: &str) -> Arc<Gateway> {
        Arc::new(
            Gateway::new(
                base,
                Arc::new(|| "token".to_owned()),
                Duration::from_secs(2),
            )
            .expect("gateway"),
        )
    }

    fn announcer(base: &str) -> Arc<HaAnnouncer> {
        Arc::new(HaAnnouncer::new(
            Arc::new(HaAccess::new(
                base,
                Duration::from_secs(2),
                Arc::new(|| "token".to_owned()),
            )),
            "script.announce",
            "assist.satellite",
        ))
    }

    async fn script(State(spoken): State<Spoken>, Json(body): Json<Value>) -> StatusCode {
        if let Some(message) = body["variables"]["message"].as_str() {
            spoken.0.lock().expect("lock").push(message.to_owned());
        }
        StatusCode::OK
    }

    fn results(
        gateway: Arc<Gateway>,
        announcer: Arc<HaAnnouncer>,
        producer: Option<Arc<Producer>>,
    ) -> Results {
        Results::new(
            gateway,
            announcer,
            producer,
            ResultsOptions {
                wait: 1,
                retry: Duration::from_millis(10),
                ..ResultsOptions::default()
            },
            home_runtime::Supervisor::new(),
            Arc::new(SystemClock),
        )
    }

    #[tokio::test]
    async fn a_finished_turn_is_sanitised_and_spoken() {
        let spoken = Spoken::default();
        let ha = serve(
            Router::new()
                .route("/api/services/script/turn_on", post(script))
                .with_state(spoken.clone()),
        )
        .await;
        let gw = serve(Router::new().route(
            "/v1/voice/result",
            post(|| async {
                Json(json!({"status": "done", "speech": "**Готово**.", "completedSeq": 9}))
            }),
        ))
        .await;
        let results = results(gateway(&gw), announcer(&ha), None);
        results
            .poll(
                &Announcement {
                    thread_id: "thr_1".to_owned(),
                    after_seq: 7,
                },
                Profile::Work,
                Duration::from_secs(2),
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(spoken.0.lock().expect("lock").as_slice(), ["Готово."]);
    }

    #[tokio::test]
    async fn timeout_and_running_speak_nothing() {
        let spoken = Spoken::default();
        let ha = serve(
            Router::new()
                .route("/api/services/script/turn_on", post(script))
                .with_state(spoken.clone()),
        )
        .await;
        let gw = serve(Router::new().route(
            "/v1/voice/result",
            post(|| async { Json(json!({"status": "running"})) }),
        ))
        .await;
        let results = results(gateway(&gw), announcer(&ha), None);
        results
            .poll(
                &Announcement {
                    thread_id: "thr_1".to_owned(),
                    after_seq: 7,
                },
                Profile::Personal,
                Duration::from_millis(150),
                &CancellationToken::new(),
            )
            .await;
        assert!(spoken.0.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn an_empty_success_speaks_done() {
        let spoken = Spoken::default();
        let ha = serve(
            Router::new()
                .route("/api/services/script/turn_on", post(script))
                .with_state(spoken.clone()),
        )
        .await;
        let gw = serve(Router::new().route(
            "/v1/voice/result",
            post(|| async { Json(json!({"status": "done", "speech": ""})) }),
        ))
        .await;
        let results = results(gateway(&gw), announcer(&ha), None);
        results
            .poll(
                &Announcement {
                    thread_id: "thr_1".to_owned(),
                    after_seq: 1,
                },
                Profile::Work,
                Duration::from_secs(1),
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(spoken.0.lock().expect("lock").as_slice(), ["Готово."]);
    }

    type Tasks = Arc<std::sync::Mutex<Vec<Value>>>;

    #[derive(Clone)]
    struct Scheduler {
        tasks: Tasks,
        failures: Arc<std::sync::Mutex<Vec<&'static str>>>,
    }

    async fn enqueue(State(scheduler): State<Scheduler>, Json(body): Json<Value>) -> Response {
        scheduler.tasks.lock().expect("lock").push(body);
        let failure = scheduler.failures.lock().expect("lock").pop();
        if let Some(code) = failure {
            let body = Json(json!({"code": code, "message": "lost"}));
            return (StatusCode::INTERNAL_SERVER_ERROR, body).into_response();
        }
        Json(json!({"event": {"id": "ev_1"}})).into_response()
    }

    struct Home {
        results: Arc<Results>,
        spoken: Spoken,
        tasks: Tasks,
    }

    impl Home {
        fn queued(&self, queue: &str) -> Vec<Value> {
            let tasks = self.tasks.lock().expect("lock");
            tasks
                .iter()
                .filter(|task| task["queue"] == queue)
                .cloned()
                .collect()
        }

        async fn poll(&self) -> bool {
            self.results
                .poll(
                    &announcement(),
                    Profile::Work,
                    Duration::from_secs(2),
                    &CancellationToken::new(),
                )
                .await
        }
    }

    fn announcement() -> Announcement {
        Announcement {
            thread_id: "thr_1".to_owned(),
            after_seq: 7,
        }
    }

    async fn home(answers: Vec<Value>, failures: Vec<&'static str>) -> Home {
        let spoken = Spoken::default();
        let tasks = Tasks::default();
        let ha = serve(
            Router::new()
                .route("/api/services/script/turn_on", post(script))
                .with_state(spoken.clone()),
        )
        .await;
        let answers = Arc::new(std::sync::Mutex::new(answers));
        let gw = serve(Router::new().route(
            "/v1/voice/result",
            post(move || {
                let mut answers = answers.lock().expect("lock");
                let answer = if answers.len() > 1 {
                    answers.remove(0)
                } else {
                    answers[0].clone()
                };
                drop(answers);
                async move {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Json(answer)
                }
            }),
        ))
        .await;
        let scheduler = serve(Router::new().fallback(post(enqueue)).with_state(Scheduler {
            tasks: Arc::clone(&tasks),
            failures: Arc::new(std::sync::Mutex::new(failures)),
        }))
        .await;
        let access = SchedulerAccess::new(
            &scheduler,
            Duration::from_secs(2),
            Arc::new(|| "token".to_owned()),
        );
        let producer = Producer::new(Arc::new(access), true, Arc::new(SystemClock));
        Home {
            results: Arc::new(results(
                gateway(&gw),
                announcer(&ha),
                Some(Arc::new(producer)),
            )),
            spoken,
            tasks,
        }
    }

    fn done() -> Value {
        json!({"status": "done", "speech": "Собрал.", "completedSeq": 9})
    }

    fn reminder(deadline_unix: i64) -> Event {
        let pending = PendingResult {
            thread_id: "thr_1".to_owned(),
            after_seq: 7,
            profile: "work".to_owned(),
            deadline_unix,
        };
        Event {
            id: "event".to_owned(),
            source_id: String::new(),
            task_type: "voice.result".to_owned(),
            queue: RESULT_QUEUE.to_owned(),
            label: String::new(),
            payload: serde_json::to_string(&pending).expect("payload"),
            action: Action::Fire,
            source: Source::Task,
            attempts: 1,
            max_attempts: 10,
            due_unix: 0,
            occurrence_unix: 0,
            lease_until_unix: 0,
        }
    }

    fn unix_now() -> i64 {
        time::OffsetDateTime::now_utc().unix_timestamp()
    }

    async fn until(condition: impl Fn() -> bool) {
        for _ in 0..200 {
            if condition() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("condition was not reached");
    }

    #[tokio::test]
    async fn an_unreadable_reply_does_not_end_the_wait() {
        let home = home(vec![json!({"unexpected": true}), done()], Vec::new()).await;
        assert!(home.poll().await);
        assert_eq!(home.queued("voice-work").len(), 1);
    }

    #[tokio::test]
    async fn a_lost_enqueue_answer_repeats_the_same_task_and_speaks_nothing_itself() {
        let home = home(vec![done()], vec!["deadline_exceeded"]).await;
        assert!(home.poll().await);
        let tasks = home.queued("voice-work");
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0], tasks[1]);
        assert!(home.spoken.0.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn an_answer_that_may_be_queued_is_never_spoken_directly() {
        let home = home(vec![done()], vec!["deadline_exceeded"; 3]).await;
        assert!(!home.poll().await);
        assert!(home.spoken.0.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn a_scheduler_that_refuses_the_task_leaves_the_direct_announcement() {
        let home = home(vec![done()], vec!["permission_denied"]).await;
        assert!(home.poll().await);
        assert_eq!(home.spoken.0.lock().expect("lock").as_slice(), ["Собрал."]);
    }

    #[tokio::test]
    async fn a_new_process_takes_over_a_pending_answer() {
        let before = home(vec![json!({"status": "running"})], Vec::new()).await;
        before.results.start(&announcement(), Profile::Work);
        until(|| !before.queued(RESULT_QUEUE).is_empty()).await;
        let stored = before.queued(RESULT_QUEUE).remove(0);
        assert!(stored["runAtUnix"].as_str().expect("run at") > unix_now().to_string().as_str());

        let after = home(vec![done()], Vec::new()).await;
        let mut event = reminder(0);
        event.payload = stored["payloadJson"].as_str().expect("payload").to_owned();
        let handler = PendingResultHandler::new(Arc::clone(&after.results));
        assert_eq!(
            handler.handle(&event).await,
            Outcome::Delivered("following".to_owned())
        );
        until(|| !after.queued("voice-work").is_empty()).await;
        assert_eq!(after.queued(RESULT_QUEUE).len(), 1);

        until(|| {
            !after
                .results
                .progress()
                .values()
                .any(|state| *state == super::Progress::Polling)
        })
        .await;
        assert_eq!(
            handler.handle(&event).await,
            Outcome::Delivered(String::new())
        );
        assert_eq!(after.queued("voice-work").len(), 1);
        assert_eq!(after.queued(RESULT_QUEUE).len(), 1);
    }

    #[tokio::test]
    async fn an_answer_older_than_the_announcement_ttl_is_dropped() {
        let home = home(vec![done()], Vec::new()).await;
        let handler = PendingResultHandler::new(Arc::clone(&home.results));
        assert_eq!(
            handler.handle(&reminder(unix_now() - 20_000)).await,
            Outcome::Skipped("stale".to_owned())
        );
        assert!(home.queued(RESULT_QUEUE).is_empty());
    }
}
