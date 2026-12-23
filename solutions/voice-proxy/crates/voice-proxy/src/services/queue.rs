use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use home_proto::v1::EnqueueTaskRequest;
use home_proto::{SchedulerClient, SchedulerError};
use home_worker::{Ack, Event, Handler, LeaseRequest, Outcome, Queue, QueueError, Release};

use super::{HaAnnouncer, ProfileReader, TokenProvider};
use crate::domain::announce::with_stale_prefix;
use crate::domain::clock::Clock;
use crate::domain::profile::Profile;
use crate::domain::queue_payload::{
    self, AnnouncePayload, PendingResult, RESULT_QUEUE, RESULT_TASK_TYPE, TASK_TYPE,
};
use crate::domain::sanitize::trim_space;

pub const LEASE_SECONDS: i32 = 120;
pub const STALE_AFTER: Duration = Duration::from_secs(120);
pub const BUSY_GRACE: Duration = Duration::from_secs(10);
const ENQUEUE_ATTEMPTS: u32 = 3;
const ENQUEUE_PAUSE: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enqueued {
    Stored,
    Unknown,
    Refused,
}

pub struct SchedulerAccess {
    url: String,
    timeout: Duration,
    token: TokenProvider,
    cache: Mutex<Option<(String, SchedulerClient)>>,
}

impl std::fmt::Debug for SchedulerAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SchedulerAccess")
            .field("url", &self.url)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl SchedulerAccess {
    #[must_use]
    pub fn new(url: &str, timeout: Duration, token: TokenProvider) -> Self {
        Self {
            url: url.trim().trim_end_matches('/').to_owned(),
            timeout,
            token,
            cache: Mutex::new(None),
        }
    }

    fn client(&self) -> Result<SchedulerClient, SchedulerError> {
        let token = (self.token)();
        let cached_client = {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            cache
                .as_ref()
                .filter(|(cached, _)| *cached == token)
                .map(|(_, client)| client.clone())
        };
        if let Some(client) = cached_client {
            return Ok(client);
        }
        let client = SchedulerClient::new(
            &self.url,
            home_secret::Token::new(token.clone()),
            self.timeout,
        )?;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        *cache = Some((token, client.clone()));
        drop(cache);
        Ok(client)
    }
}

pub struct Producer {
    access: Arc<SchedulerAccess>,
    enabled: bool,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for Producer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Producer")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

impl Producer {
    #[must_use]
    pub fn new(access: Arc<SchedulerAccess>, enabled: bool, clock: Arc<dyn Clock>) -> Self {
        Self {
            access,
            enabled,
            clock,
        }
    }

    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub async fn enqueue(
        &self,
        speech: &str,
        profile: Profile,
        thread_id: &str,
        seq: &str,
    ) -> Enqueued {
        let now = self.clock.now().unix_timestamp();
        let payload = AnnouncePayload::new(speech, profile.as_str(), thread_id, seq, now);
        let Ok(payload_json) = payload.encode() else {
            return Enqueued::Refused;
        };
        self.store(EnqueueTaskRequest {
            task_type: TASK_TYPE.to_owned(),
            payload_json,
            run_at_unix: now,
            queue: queue_payload::queue_name(profile.as_str()),
            idempotency_key: queue_payload::idempotency_key(thread_id, seq),
            ..Default::default()
        })
        .await
    }

    pub async fn remember(&self, pending: &PendingResult, resume_after: Duration) -> Enqueued {
        let delay = i64::try_from(resume_after.as_secs()).unwrap_or(i64::MAX);
        let run_at = self.clock.now().unix_timestamp().saturating_add(delay);
        let Ok(payload_json) = serde_json::to_string(pending) else {
            return Enqueued::Refused;
        };
        self.store(EnqueueTaskRequest {
            task_type: RESULT_TASK_TYPE.to_owned(),
            payload_json,
            run_at_unix: run_at,
            queue: RESULT_QUEUE.to_owned(),
            idempotency_key: format!("voice-result:{}:{run_at}", pending.key()),
            ..Default::default()
        })
        .await
    }

    async fn store(&self, request: EnqueueTaskRequest) -> Enqueued {
        if !self.enabled {
            return Enqueued::Refused;
        }
        let mut may_be_stored = false;
        for attempt in 1..=ENQUEUE_ATTEMPTS {
            let Ok(client) = self.access.client() else {
                break;
            };
            match client.enqueue_task(request.clone()).await {
                Ok(_) => return Enqueued::Stored,
                Err(SchedulerError::Rpc { code, .. }) if code.as_str() == "already_exists" => {
                    return Enqueued::Stored;
                }
                Err(error) if error.is_transient() => {
                    may_be_stored |= !matches!(
                        &error,
                        SchedulerError::Rpc { code, .. } if code.as_str() == "unavailable"
                    );
                }
                Err(_) => break,
            }
            if attempt < ENQUEUE_ATTEMPTS {
                tokio::time::sleep(ENQUEUE_PAUSE).await;
            }
        }
        if may_be_stored {
            Enqueued::Unknown
        } else {
            Enqueued::Refused
        }
    }
}

#[derive(Debug, Clone)]
pub struct SchedulerQueue {
    access: Arc<SchedulerAccess>,
}

impl SchedulerQueue {
    #[must_use]
    pub fn new(access: Arc<SchedulerAccess>) -> Self {
        Self { access }
    }

    fn inner(&self) -> Result<home_worker::SchedulerQueue, QueueError> {
        Ok(home_worker::SchedulerQueue::new(self.access.client()?))
    }
}

impl Queue for SchedulerQueue {
    async fn lease(&self, request: LeaseRequest) -> Result<Vec<Event>, QueueError> {
        self.inner()?.lease(request).await
    }

    async fn ack(&self, ack: Ack) -> Result<(), QueueError> {
        self.inner()?.ack(ack).await
    }

    async fn release(&self, release: Release) -> Result<(), QueueError> {
        self.inner()?.release(release).await
    }
}

#[derive(Debug, Clone, Copy)]
struct Announced {
    at: Instant,
    busy_seen: bool,
}

pub struct Station {
    profile: Arc<ProfileReader>,
    satellite: String,
    media_player: String,
    announced: Mutex<Option<Announced>>,
    busy_grace: Duration,
}

impl Station {
    #[must_use]
    pub fn new(
        profile: Arc<ProfileReader>,
        satellite: impl Into<String>,
        media_player: impl Into<String>,
    ) -> Self {
        Self {
            profile,
            satellite: satellite.into(),
            media_player: media_player.into(),
            announced: Mutex::new(None),
            busy_grace: BUSY_GRACE,
        }
    }

    #[must_use]
    pub fn with_busy_grace(mut self, grace: Duration) -> Self {
        self.busy_grace = grace;
        self
    }

    fn mark_announced(&self) {
        *self.last_announcement() = Some(Announced {
            at: Instant::now(),
            busy_seen: false,
        });
    }

    fn last_announcement(&self) -> std::sync::MutexGuard<'_, Option<Announced>> {
        self.announced
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn free(&self) -> bool {
        let satellite = self.profile.state(&self.satellite).await;
        let idle = satellite.as_deref() == Some("idle") && {
            let media = self.profile.state(&self.media_player).await;
            media_free(media.as_deref())
        };
        let mut announced = self.last_announcement();
        let Some(last) = announced.as_mut() else {
            return idle;
        };
        if !idle {
            last.busy_seen = true;
            return false;
        }
        let settled = last.busy_seen || last.at.elapsed() >= self.busy_grace;
        if settled {
            *announced = None;
        }
        settled
    }
}

#[derive(Clone)]
pub struct AnnouncementQueue {
    queue: SchedulerQueue,
    station: Arc<Station>,
}

impl AnnouncementQueue {
    #[must_use]
    pub fn new(queue: SchedulerQueue, station: Arc<Station>) -> Self {
        Self { queue, station }
    }
}

impl Queue for AnnouncementQueue {
    async fn lease(&self, mut request: LeaseRequest) -> Result<Vec<Event>, QueueError> {
        if !self.station.free().await {
            return Ok(Vec::new());
        }
        let Some(profile) = self.station.profile.fetch().await else {
            return Ok(Vec::new());
        };
        request.queue = queue_payload::queue_name(profile.as_str());
        self.queue.lease(request).await
    }

    async fn ack(&self, ack: Ack) -> Result<(), QueueError> {
        self.queue.ack(ack).await
    }

    async fn release(&self, release: Release) -> Result<(), QueueError> {
        self.queue.release(release).await
    }
}

pub struct AnnouncementHandler {
    announcer: Arc<HaAnnouncer>,
    station: Arc<Station>,
    ttl_seconds: i64,
    clock: Arc<dyn Clock>,
}

impl AnnouncementHandler {
    #[must_use]
    pub fn new(
        announcer: Arc<HaAnnouncer>,
        station: Arc<Station>,
        ttl_seconds: i64,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            announcer,
            station,
            ttl_seconds,
            clock,
        }
    }
}

impl Handler for AnnouncementHandler {
    async fn handle(&self, event: &Event) -> Outcome {
        {
            let payload = AnnouncePayload::decode(&event.payload)
                .unwrap_or_else(|| AnnouncePayload::new("", "", "", "", 0));
            let speech = payload.text;
            if trim_space(&speech).is_empty() {
                return Outcome::Skipped("empty_text".to_owned());
            }
            let now = self.clock.now().unix_timestamp();
            let created = if payload.created_unix > 0 {
                Some(payload.created_unix)
            } else {
                None
            };
            let age = created.map_or(0, |created| (now - created).max(0));
            if created.is_some() && age > self.ttl_seconds {
                return Outcome::Skipped("stale".to_owned());
            }
            let speech = with_stale_prefix(&speech, age, STALE_AFTER.as_secs() as i64);
            let (announced, _listening) = self.announcer.announce(&speech).await;
            if !announced {
                return Outcome::Retry;
            }
            self.station.mark_announced();
            Outcome::Delivered(String::new())
        }
    }
}

fn media_free(media: Option<&str>) -> bool {
    media.is_some_and(|media| !matches!(media, "" | "unknown" | "unavailable" | "announcing"))
}

#[must_use]
pub fn lease_request(consumer_id: &str) -> LeaseRequest {
    LeaseRequest {
        consumer_id: consumer_id.to_owned(),
        queue: String::new(),
        lease_seconds: LEASE_SECONDS,
        limit: 1,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use axum::extract::{Path, State};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use home_worker::{Action, Event, Handler as _, Outcome, Queue as _, Release, Source};
    use serde_json::{Value, json};

    use super::{
        AnnouncementHandler, AnnouncementQueue, STALE_AFTER, SchedulerAccess, SchedulerQueue,
        Station, lease_request, media_free,
    };
    use crate::domain::announce::with_stale_prefix;
    use crate::domain::clock::SystemClock;
    use crate::domain::queue_payload::{AnnouncePayload, TASK_TYPE};
    use crate::services::{HaAccess, HaAnnouncer, ProfileReader};

    type Satellite = Arc<Mutex<&'static str>>;

    async fn entity(State(satellite): State<Satellite>, Path(entity): Path<String>) -> Json<Value> {
        let state = match entity.split('.').next() {
            Some("input_select") => "Рабочий",
            Some("assist_satellite") => *satellite.lock().expect("lock"),
            _ => "idle",
        };
        Json(json!({"entity_id": entity, "state": state}))
    }

    #[derive(Clone)]
    struct Leases(AnnouncementQueue, Arc<Mutex<Vec<String>>>);

    impl Leases {
        async fn ready(&self) -> bool {
            let before = self.1.lock().expect("lock").len();
            let events = self
                .0
                .lease(lease_request("consumer"))
                .await
                .expect("lease");
            assert!(events.is_empty());
            self.1.lock().expect("lock").len() > before
        }
    }

    async fn station(satellite: Satellite, grace: Duration) -> (AnnouncementHandler, Leases) {
        let queues = Arc::new(Mutex::new(Vec::new()));
        let leased = Arc::clone(&queues);
        let app = Router::new()
            .route("/api/states/{entity}", get(entity))
            .route(
                "/api/services/script/turn_on",
                post(|| async { Json(json!([])) }),
            )
            .route(
                "/home.v1.SchedulerService/ListDueEvents",
                post(move |Json(body): Json<Value>| {
                    let queue = body["queue"].as_str().expect("queue").to_owned();
                    leased.lock().expect("lock").push(queue);
                    async { Json(json!({})) }
                }),
            )
            .with_state(satellite);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        let access = Arc::new(HaAccess::new(
            &base,
            Duration::from_secs(2),
            Arc::new(|| "token".to_owned()),
        ));
        let profile = Arc::new(ProfileReader::new(
            Arc::clone(&access),
            "input_select.voice",
            Duration::ZERO,
            Arc::new(SystemClock),
        ));
        let station = Arc::new(
            Station::new(profile, "assist_satellite.station", "media_player.station")
                .with_busy_grace(grace),
        );
        let scheduler = SchedulerAccess::new(
            &base,
            Duration::from_secs(2),
            Arc::new(|| "token".to_owned()),
        );
        let announcer = HaAnnouncer::new(access, "script.announce", "assist_satellite.station");
        (
            AnnouncementHandler::new(
                Arc::new(announcer),
                Arc::clone(&station),
                10_800,
                Arc::new(SystemClock),
            ),
            Leases(
                AnnouncementQueue::new(SchedulerQueue::new(Arc::new(scheduler)), station),
                queues,
            ),
        )
    }

    fn event() -> Event {
        let payload = AnnouncePayload::new("Готово.", "work", "thr_example", "done:1", 0);
        Event {
            id: "event".to_owned(),
            source_id: String::new(),
            task_type: TASK_TYPE.to_owned(),
            queue: "voice-work".to_owned(),
            label: String::new(),
            payload: payload.encode().expect("payload"),
            action: Action::Fire,
            source: Source::Task,
            attempts: 1,
            max_attempts: 10,
            due_unix: 0,
            occurrence_unix: 0,
            lease_until_unix: 0,
        }
    }

    #[tokio::test]
    async fn a_busy_station_delays_the_next_lease_and_not_the_acknowledgement() {
        let satellite: Satellite = Arc::new(Mutex::new("idle"));
        let (handler, leases) = station(Arc::clone(&satellite), Duration::from_secs(60)).await;
        assert!(leases.ready().await);
        assert_eq!(leases.1.lock().expect("lock").as_slice(), ["voice-work"]);

        *satellite.lock().expect("lock") = "unavailable";
        let outcome = tokio::time::timeout(Duration::from_secs(5), handler.handle(&event()))
            .await
            .expect("the handler does not wait for the station");
        assert_eq!(outcome, Outcome::Delivered(String::new()));
        assert!(!leases.ready().await);

        *satellite.lock().expect("lock") = "idle";
        assert!(leases.ready().await);
    }

    #[tokio::test]
    async fn a_released_event_goes_back_to_the_scheduler() {
        let released = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&released);
        let app = Router::new().route(
            "/home.v1.SchedulerService/ReleaseEvent",
            post(move |Json(body): Json<Value>| {
                seen.lock().expect("lock").push(body);
                async { Json(json!({})) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        let access = SchedulerAccess::new(
            &base,
            Duration::from_secs(2),
            Arc::new(|| "token".to_owned()),
        );
        SchedulerQueue::new(Arc::new(access))
            .release(Release {
                event_id: "event".to_owned(),
                consumer_id: "consumer".to_owned(),
                retry_after_seconds: 4,
                not_started: false,
            })
            .await
            .expect("release");
        let released = released.lock().expect("lock").clone();
        assert_eq!(released.len(), 1);
        assert_eq!(released[0]["eventId"], "event");
        assert_eq!(released[0]["consumerId"], "consumer");
        assert_eq!(released[0]["retryAfterSeconds"], 4);
    }

    #[tokio::test]
    async fn the_next_lease_waits_for_the_announcement_to_start() {
        let satellite: Satellite = Arc::new(Mutex::new("idle"));
        let grace = Duration::from_millis(300);
        let (handler, leases) = station(satellite, grace).await;
        handler.handle(&event()).await;
        assert!(!leases.ready().await);
        tokio::time::sleep(grace).await;
        assert!(leases.ready().await);
    }

    #[tokio::test]
    async fn only_an_idle_satellite_leases_an_event() {
        let satellite: Satellite = Arc::new(Mutex::new("idle"));
        let (_, leases) = station(Arc::clone(&satellite), Duration::ZERO).await;
        assert!(leases.ready().await);
        for state in ["listening", "unknown", "unavailable", ""] {
            *satellite.lock().expect("lock") = state;
            assert!(!leases.ready().await, "{state}");
        }
    }

    #[test]
    fn a_media_player_is_free_when_known_and_not_announcing() {
        assert!(media_free(Some("idle")));
        assert!(media_free(Some("playing")));
        for state in [
            None,
            Some(""),
            Some("unknown"),
            Some("unavailable"),
            Some("announcing"),
        ] {
            assert!(!media_free(state), "{state:?}");
        }
    }

    #[test]
    fn stale_prefix_uses_the_documented_threshold() {
        assert_eq!(
            with_stale_prefix("Готово.", 121, STALE_AFTER.as_secs() as i64),
            "Пока вас не было: Готово."
        );
    }
}
