use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use home_proto::SchedulerClient;
use home_proto::v1::{AckOutcome as ProtoOutcome, EnqueueTaskRequest, ListDueEventsRequest};
use home_worker::{Ack, AckOutcome, Event, Handler, LeaseRequest, Outcome, Queue, QueueError};

use super::{HaAnnouncer, ProfileReader, TokenProvider};
use crate::domain::announce::with_stale_prefix;
use crate::domain::clock::Clock;
use crate::domain::profile::Profile;
use crate::domain::queue_payload::{self, AnnouncePayload, TASK_TYPE};
use crate::domain::sanitize::trim_space;

pub const LEASE_SECONDS: i32 = 120;
pub const STALE_AFTER: Duration = Duration::from_secs(120);
pub const BUSY_GRACE: Duration = Duration::from_secs(10);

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

    fn client(&self) -> Result<SchedulerClient, home_proto::SchedulerError> {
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
        created_unix: Option<i64>,
    ) -> bool {
        if !self.enabled || speech.is_empty() {
            return false;
        }
        let now = self.clock.now().unix_timestamp();
        let created = created_unix.unwrap_or(now);
        let payload = AnnouncePayload::new(speech, profile.as_str(), thread_id, seq, created);
        let Ok(payload_json) = payload.encode() else {
            return false;
        };
        let Ok(client) = self.access.client() else {
            return false;
        };
        let request = EnqueueTaskRequest {
            task_type: TASK_TYPE.to_owned(),
            payload_json,
            run_at_unix: now,
            queue: queue_payload::queue_name(profile.as_str()),
            idempotency_key: queue_payload::idempotency_key(thread_id, seq),
            ..Default::default()
        };
        client.enqueue_task(request).await.is_ok()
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
}

impl Queue for SchedulerQueue {
    fn lease(
        &self,
        request: LeaseRequest,
    ) -> impl Future<Output = Result<Vec<Event>, QueueError>> + Send {
        let access = Arc::clone(&self.access);
        async move {
            let client = access.client()?;
            let events = client
                .list_due_events(ListDueEventsRequest {
                    consumer_id: request.consumer_id,
                    lease_seconds: request.lease_seconds,
                    limit: request.limit,
                    queue: request.queue,
                    ..Default::default()
                })
                .await?;
            Ok(events.into_iter().map(Event::from).collect())
        }
    }

    fn ack(&self, ack: Ack) -> impl Future<Output = Result<(), QueueError>> + Send {
        let access = Arc::clone(&self.access);
        async move {
            let client = access.client()?;
            let outcome = match ack.outcome {
                AckOutcome::Delivered => ProtoOutcome::ACK_OUTCOME_DELIVERED,
                AckOutcome::Failed => ProtoOutcome::ACK_OUTCOME_FAILED,
                AckOutcome::Skipped => ProtoOutcome::ACK_OUTCOME_SKIPPED,
            };
            client
                .ack_event(&ack.event_id, &ack.consumer_id, outcome, &ack.detail)
                .await?;
            Ok(())
        }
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
        let media = self.profile.state(&self.media_player).await;
        let idle = station_idle(satellite.as_deref(), media.as_deref());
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

pub struct StationGate {
    station: Arc<Station>,
    expected: Profile,
}

impl StationGate {
    #[must_use]
    pub fn new(station: Arc<Station>, expected: Profile) -> Self {
        Self { station, expected }
    }
}

impl home_worker::Gate for StationGate {
    fn ready(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async move {
            self.station.profile.fetch().await == Some(self.expected) && self.station.free().await
        })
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

#[must_use]
pub fn station_idle(satellite: Option<&str>, media: Option<&str>) -> bool {
    let Some(satellite) = satellite else {
        return false;
    };
    if satellite.is_empty() || satellite == "unknown" || satellite == "unavailable" {
        return false;
    }
    if satellite != "idle" {
        return false;
    }
    let Some(media) = media else {
        return false;
    };
    if media.is_empty() || media == "unknown" || media == "unavailable" {
        return false;
    }
    media != "announcing"
}

#[must_use]
pub fn lease_request(consumer_id: &str, profile: Profile) -> LeaseRequest {
    LeaseRequest {
        consumer_id: consumer_id.to_owned(),
        queue: queue_payload::queue_name(profile.as_str()),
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
    use home_worker::{Action, Event, Gate as _, Handler as _, Outcome, Source};
    use serde_json::{Value, json};

    use super::{AnnouncementHandler, STALE_AFTER, Station, StationGate, station_idle};
    use crate::domain::announce::with_stale_prefix;
    use crate::domain::clock::SystemClock;
    use crate::domain::profile::Profile;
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

    async fn station(satellite: Satellite, grace: Duration) -> (AnnouncementHandler, StationGate) {
        let app = Router::new()
            .route("/api/states/{entity}", get(entity))
            .route(
                "/api/services/script/turn_on",
                post(|| async { Json(json!([])) }),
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
        let announcer = HaAnnouncer::new(access, "script.announce", "assist_satellite.station");
        (
            AnnouncementHandler::new(
                Arc::new(announcer),
                Arc::clone(&station),
                10_800,
                Arc::new(SystemClock),
            ),
            StationGate::new(station, Profile::Work),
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
            due_unix: 0,
            occurrence_unix: 0,
            lease_until_unix: 0,
        }
    }

    #[tokio::test]
    async fn a_busy_station_delays_the_next_lease_and_not_the_acknowledgement() {
        let satellite: Satellite = Arc::new(Mutex::new("idle"));
        let (handler, gate) = station(Arc::clone(&satellite), Duration::from_secs(60)).await;
        assert!(gate.ready().await);

        *satellite.lock().expect("lock") = "unavailable";
        let outcome = tokio::time::timeout(Duration::from_secs(5), handler.handle(&event()))
            .await
            .expect("the handler does not wait for the station");
        assert_eq!(outcome, Outcome::Delivered(String::new()));
        assert!(!gate.ready().await);

        *satellite.lock().expect("lock") = "idle";
        assert!(gate.ready().await);
    }

    #[tokio::test]
    async fn the_next_lease_waits_for_the_announcement_to_start() {
        let satellite: Satellite = Arc::new(Mutex::new("idle"));
        let grace = Duration::from_millis(300);
        let (handler, gate) = station(satellite, grace).await;
        handler.handle(&event()).await;
        assert!(!gate.ready().await);
        tokio::time::sleep(grace).await;
        assert!(gate.ready().await);
    }

    #[test]
    fn station_is_idle_only_when_both_entities_are_known_and_free() {
        assert!(station_idle(Some("idle"), Some("idle")));
        assert!(station_idle(Some("idle"), Some("playing")));
        assert!(!station_idle(Some("idle"), Some("announcing")));
        assert!(!station_idle(Some("listening"), Some("idle")));
        assert!(!station_idle(Some("unknown"), Some("idle")));
        assert!(!station_idle(Some("unavailable"), Some("idle")));
        assert!(!station_idle(None, Some("idle")));
        assert!(!station_idle(Some("idle"), None));
        assert!(!station_idle(Some(""), Some("idle")));
    }

    #[test]
    fn stale_prefix_uses_the_documented_threshold() {
        assert_eq!(
            with_stale_prefix("Готово.", 121, STALE_AFTER.as_secs() as i64),
            "Пока вас не было: Готово."
        );
    }
}
