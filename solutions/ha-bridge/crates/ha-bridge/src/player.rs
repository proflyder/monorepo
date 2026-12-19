use std::future::Future;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::pin::Pin;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use home_app_auth::{AccessClient, Module};
use home_ha::{Entity, Error, Media};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

type Pending<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;

const FEATURE_PAUSE: u64 = 1;
const FEATURE_SEEK: u64 = 2;
const FEATURE_VOLUME_SET: u64 = 4;
const FEATURE_VOLUME_MUTE: u64 = 8;
const FEATURE_PREVIOUS: u64 = 16;
const FEATURE_NEXT: u64 = 32;
const FEATURE_PLAY: u64 = 16384;
const MAX_COMMAND_BYTES: usize = 1024;

pub trait PlayerBackend: Send + Sync {
    fn entity<'a>(&'a self, entity: &'a str) -> Pending<'a, Entity>;
    fn call<'a>(&'a self, service: &'a str, entity: &'a str, data: Value) -> Pending<'a, ()>;
    fn media<'a>(&'a self, path: &'a str) -> Pending<'a, Media>;
}

impl PlayerBackend for home_ha::Client {
    fn entity<'a>(&'a self, entity: &'a str) -> Pending<'a, Entity> {
        Box::pin(self.entity(entity))
    }

    fn call<'a>(&'a self, service: &'a str, entity: &'a str, data: Value) -> Pending<'a, ()> {
        Box::pin(self.call_service_on("media_player", service, entity, data))
    }

    fn media<'a>(&'a self, path: &'a str) -> Pending<'a, Media> {
        Box::pin(self.media(path))
    }
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct PlayerView {
    pub configured: bool,
    pub available: bool,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub artist: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub artwork: String,
    #[serde(rename = "durationMs")]
    pub duration_ms: i64,
    #[serde(rename = "positionMs")]
    pub position_ms: i64,
    #[serde(rename = "positionAt")]
    pub position_at: i64,
    #[serde(rename = "serverTime")]
    pub server_time: i64,
    pub volume: i32,
    pub muted: bool,
    pub actions: Vec<&'static str>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlayerCommand {
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
    Seek {
        #[serde(rename = "positionMs")]
        position_ms: i64,
    },
    Volume {
        level: i32,
    },
    Mute {
        muted: bool,
    },
}

impl PlayerCommand {
    #[must_use]
    pub fn service(&self) -> (&'static str, Value) {
        match self {
            Self::Play => ("media_play", json!({})),
            Self::Pause => ("media_pause", json!({})),
            Self::PlayPause => ("media_play_pause", json!({})),
            Self::Next => ("media_next_track", json!({})),
            Self::Previous => ("media_previous_track", json!({})),
            Self::Seek { position_ms } => (
                "media_seek",
                json!({ "seek_position": (*position_ms).max(0) as f64 / 1000.0 }),
            ),
            Self::Volume { level } => (
                "volume_set",
                json!({ "volume_level": f64::from((*level).clamp(0, 100)) / 100.0 }),
            ),
            Self::Mute { muted } => ("volume_mute", json!({ "is_volume_muted": muted })),
        }
    }
}

#[must_use]
pub fn view_of(entity: &Entity, now_ms: i64) -> PlayerView {
    let attributes = &entity.attributes.other;
    let available = !matches!(entity.state.as_str(), "unavailable" | "unknown" | "");
    let features = number(attributes, "supported_features").map_or(0, |value| value as u64);
    let title = text(attributes, "media_title");
    PlayerView {
        configured: true,
        available,
        state: playback_state(&entity.state, &title).to_owned(),
        title,
        artist: text(attributes, "media_artist"),
        album: text(attributes, "media_album_name"),
        source: text(attributes, "source"),
        artwork: artwork_token(&text(attributes, "entity_picture")),
        duration_ms: seconds_ms(number(attributes, "media_duration")),
        position_ms: seconds_ms(number(attributes, "media_position")),
        position_at: timestamp_ms(&text(attributes, "media_position_updated_at")),
        server_time: now_ms,
        volume: number(attributes, "volume_level")
            .map_or(0, |level| (level * 100.0).round() as i32),
        muted: attributes
            .get("is_volume_muted")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        actions: actions_of(features),
    }
}

fn playback_state<'a>(state: &'a str, title: &str) -> &'a str {
    match state {
        "idle" | "on" if !title.is_empty() => "paused",
        _ => state,
    }
}

fn actions_of(features: u64) -> Vec<&'static str> {
    [
        (FEATURE_PLAY | FEATURE_PAUSE, "play_pause"),
        (FEATURE_NEXT, "next"),
        (FEATURE_PREVIOUS, "previous"),
        (FEATURE_SEEK, "seek"),
        (FEATURE_VOLUME_SET, "volume"),
        (FEATURE_VOLUME_MUTE, "mute"),
    ]
    .into_iter()
    .filter(|(mask, _)| features & mask != 0)
    .map(|(_, name)| name)
    .collect()
}

fn text(attributes: &Map<String, Value>, key: &str) -> String {
    attributes
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn number(attributes: &Map<String, Value>, key: &str) -> Option<f64> {
    attributes.get(key).and_then(Value::as_f64)
}

fn seconds_ms(seconds: Option<f64>) -> i64 {
    seconds.map_or(0, |value| (value * 1000.0).round() as i64)
}

fn timestamp_ms(raw: &str) -> i64 {
    raw.parse::<jiff::Timestamp>()
        .map_or(0, jiff::Timestamp::as_millisecond)
}

fn artwork_token(picture: &str) -> String {
    if picture.is_empty() {
        return String::new();
    }
    let mut hasher = DefaultHasher::new();
    picture.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[derive(Clone)]
struct PlayerState {
    backend: Arc<dyn PlayerBackend>,
    access: Arc<AccessClient>,
    entity: Option<String>,
}

pub fn router(
    backend: Arc<dyn PlayerBackend>,
    access: Arc<AccessClient>,
    entity: Option<String>,
) -> Router {
    Router::new()
        .route("/v1/player", get(player))
        .route("/v1/player/command", post(command))
        .route("/v1/player/artwork", get(artwork))
        .with_state(PlayerState {
            backend,
            access,
            entity,
        })
}

#[derive(Clone)]
struct MotionState {
    access: Arc<AccessClient>,
    address: Option<String>,
}

pub fn motion_router(access: Arc<AccessClient>, address: Option<String>) -> Router {
    Router::new()
        .route("/v1/player/motion", get(motion))
        .with_state(MotionState { access, address })
}

async fn motion(
    State(state): State<MotionState>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = authorize(&state.access, &headers).await {
        return response;
    }
    let Some(address) = state.address.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match crate::motion::open(address, query.as_deref()).await {
        Ok(body) => {
            let mut response = no_store(body.into_response());
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(crate::motion::CONTENT_TYPE),
            );
            response
        }
        Err(error) => {
            tracing::warn!(%error, "motion stream from the station failed");
            StatusCode::BAD_GATEWAY.into_response()
        }
    }
}

async fn rejection(state: &PlayerState, headers: &HeaderMap) -> Option<Response> {
    authorize(&state.access, headers).await
}

async fn authorize(access: &AccessClient, headers: &HeaderMap) -> Option<Response> {
    let Some(principal) = access
        .authenticate(headers.get(header::AUTHORIZATION))
        .await
    else {
        return Some(crate::catalog_api::unauthorized());
    };
    principal
        .require(Module::Home)
        .err()
        .map(crate::catalog_api::module_forbidden)
}

async fn player(State(state): State<PlayerState>, headers: HeaderMap) -> Response {
    if let Some(response) = rejection(&state, &headers).await {
        return response;
    }
    let Some(entity) = state.entity.as_deref() else {
        return no_store(Json(PlayerView::default()).into_response());
    };
    match state.backend.entity(entity).await {
        Ok(entity) => no_store(
            Json(view_of(&entity, jiff::Timestamp::now().as_millisecond())).into_response(),
        ),
        Err(error) => upstream(&error),
    }
}

async fn command(State(state): State<PlayerState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Some(response) = rejection(&state, &headers).await {
        return response;
    }
    let Some(entity) = state.entity.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if body.len() > MAX_COMMAND_BYTES {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(command) = serde_json::from_slice::<PlayerCommand>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (service, data) = command.service();
    match state.backend.call(service, entity, data).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(error) => upstream(&error),
    }
}

async fn artwork(State(state): State<PlayerState>, headers: HeaderMap) -> Response {
    if let Some(response) = rejection(&state, &headers).await {
        return response;
    }
    let Some(entity) = state.entity.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let picture = match state.backend.entity(entity).await {
        Ok(entity) => text(&entity.attributes.other, "entity_picture"),
        Err(error) => return upstream(&error),
    };
    if picture.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    match state.backend.media(&picture).await {
        Ok(media) => image(media),
        Err(Error::Invalid { .. }) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => upstream(&error),
    }
}

fn image(media: Media) -> Response {
    let mut response = media.bytes.into_response();
    if let Ok(value) = HeaderValue::from_str(&media.content_type) {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    response
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn upstream(error: &Error) -> Response {
    tracing::warn!(%error, "player request to home assistant failed");
    StatusCode::BAD_GATEWAY.into_response()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use home_app_auth::{AccessSnapshot, Modules, TokenRecord, sha256_hex};
    use tower::ServiceExt as _;

    use super::*;

    const ENTITY: &str = "media_player.station";

    struct Fake {
        entity: Entity,
        calls: Mutex<Vec<(String, String, Value)>>,
    }

    impl PlayerBackend for Fake {
        fn entity<'a>(&'a self, _entity: &'a str) -> Pending<'a, Entity> {
            Box::pin(async move { Ok(self.entity.clone()) })
        }

        fn call<'a>(&'a self, service: &'a str, entity: &'a str, data: Value) -> Pending<'a, ()> {
            self.calls
                .lock()
                .expect("lock")
                .push((service.to_owned(), entity.to_owned(), data));
            Box::pin(async { Ok(()) })
        }

        fn media<'a>(&'a self, path: &'a str) -> Pending<'a, Media> {
            Box::pin(async move {
                Ok(Media {
                    content_type: "image/png".to_owned(),
                    bytes: path.as_bytes().to_vec(),
                })
            })
        }
    }

    fn playing() -> Entity {
        serde_json::from_value(json!({
            "entity_id": ENTITY,
            "state": "playing",
            "attributes": {
                "media_title": "Song",
                "media_artist": "Artist",
                "media_album_name": "Album",
                "source": "Music Assistant",
                "entity_picture": "/api/media_player_proxy/media_player.station?token=t",
                "media_duration": 215.5,
                "media_position": 12.25,
                "media_position_updated_at": "2026-12-18T10:00:00+00:00",
                "volume_level": 0.33,
                "is_volume_muted": false,
                "supported_features": 16447
            }
        }))
        .expect("entity")
    }

    fn with_state(state: &str, title: &str) -> Entity {
        let mut entity = playing();
        entity.state = state.to_owned();
        entity
            .attributes
            .other
            .insert("media_title".to_owned(), json!(title));
        entity
    }

    fn paused_by_music_assistant() -> Entity {
        serde_json::from_value(json!({
            "entity_id": ENTITY,
            "state": "idle",
            "attributes": {
                "volume_level": 0.33,
                "is_volume_muted": false,
                "media_content_id": "spotify://track/4uLU6hMCjMI75M1A2tKUQC",
                "media_content_type": "music",
                "media_duration": 215,
                "media_position": 87,
                "media_position_updated_at": "2026-12-18T10:01:27+00:00",
                "media_title": "Song",
                "media_artist": "Artist",
                "media_album_name": "Album",
                "app_id": "music_assistant",
                "entity_picture": "/api/media_player_proxy/media_player.station?token=t",
                "mass_player_type": "player",
                "supported_features": 16447
            }
        }))
        .expect("entity")
    }

    #[test]
    fn a_stopped_stream_with_a_loaded_track_is_paused() {
        let view = view_of(&paused_by_music_assistant(), 1_000);
        assert_eq!(view.state, "paused");
        assert_eq!(view.title, "Song");
        assert_eq!(view.position_ms, 87_000);
    }

    #[test]
    fn states_keep_their_meaning_around_the_loaded_track() {
        let cases = [
            ("playing", "Song", "playing"),
            ("paused", "Song", "paused"),
            ("idle", "Song", "paused"),
            ("on", "Song", "paused"),
            ("idle", "", "idle"),
            ("on", "", "on"),
            ("off", "Song", "off"),
            ("standby", "Song", "standby"),
            ("unavailable", "Song", "unavailable"),
        ];
        for (state, title, expected) in cases {
            assert_eq!(
                view_of(&with_state(state, title), 0).state,
                expected,
                "{state} {title:?}"
            );
        }
    }

    fn access() -> Arc<AccessClient> {
        AccessClient::fixed(AccessSnapshot {
            revision: 1,
            tokens: vec![
                TokenRecord {
                    id: "owner".to_owned(),
                    name: "owner".to_owned(),
                    sha256: sha256_hex("owner"),
                    owner: true,
                    modules: Modules::owner()
                        .ids()
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                },
                TokenRecord {
                    id: "chat".to_owned(),
                    name: "chat".to_owned(),
                    sha256: sha256_hex("chat"),
                    owner: false,
                    modules: vec!["chat".to_owned()],
                },
            ],
        })
    }

    fn fake() -> Arc<Fake> {
        Arc::new(Fake {
            entity: playing(),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn request(method: &str, uri: &str, token: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::from(body.to_owned()))
            .expect("request")
    }

    async fn body_of(response: Response) -> Vec<u8> {
        to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("body")
            .to_vec()
    }

    #[test]
    fn the_view_maps_media_player_attributes() {
        let view = view_of(&playing(), 1_000);
        assert!(view.configured && view.available);
        assert_eq!(view.state, "playing");
        assert_eq!(view.title, "Song");
        assert_eq!(view.artist, "Artist");
        assert_eq!(view.album, "Album");
        assert_eq!(view.duration_ms, 215_500);
        assert_eq!(view.position_ms, 12_250);
        assert_eq!(view.position_at, 1_797_588_000_000);
        assert_eq!(view.server_time, 1_000);
        assert_eq!(view.volume, 33);
        assert_eq!(view.artwork.len(), 16);
        assert_eq!(
            view.actions,
            vec!["play_pause", "next", "previous", "seek", "volume", "mute"]
        );
    }

    #[test]
    fn an_unavailable_player_is_reported_without_media() {
        let entity: Entity = serde_json::from_value(json!({
            "entity_id": ENTITY,
            "state": "unavailable",
            "attributes": {}
        }))
        .expect("entity");
        let view = view_of(&entity, 0);
        assert!(view.configured);
        assert!(!view.available);
        assert!(view.artwork.is_empty());
        assert!(view.actions.is_empty());
    }

    #[test]
    fn commands_map_to_media_player_services() {
        let cases = [
            (r#"{"action":"play_pause"}"#, "media_play_pause", json!({})),
            (r#"{"action":"next"}"#, "media_next_track", json!({})),
            (
                r#"{"action":"previous"}"#,
                "media_previous_track",
                json!({}),
            ),
            (
                r#"{"action":"seek","positionMs":61500}"#,
                "media_seek",
                json!({"seek_position": 61.5}),
            ),
            (
                r#"{"action":"volume","level":140}"#,
                "volume_set",
                json!({"volume_level": 1.0}),
            ),
            (
                r#"{"action":"mute","muted":true}"#,
                "volume_mute",
                json!({"is_volume_muted": true}),
            ),
        ];
        for (raw, service, data) in cases {
            let command: PlayerCommand = serde_json::from_str(raw).expect(raw);
            assert_eq!(command.service(), (service, data), "{raw}");
        }
        assert!(serde_json::from_str::<PlayerCommand>(r#"{"action":"shutdown"}"#).is_err());
    }

    #[tokio::test]
    async fn the_state_route_requires_the_home_module() {
        let router = router(fake(), access(), Some(ENTITY.to_owned()));
        let denied = router
            .clone()
            .oneshot(request("GET", "/v1/player", "chat", ""))
            .await
            .expect("response");
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        let anonymous = router
            .clone()
            .oneshot(request("GET", "/v1/player", "wrong", ""))
            .await
            .expect("response");
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
        let allowed = router
            .oneshot(request("GET", "/v1/player", "owner", ""))
            .await
            .expect("response");
        assert_eq!(allowed.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&body_of(allowed).await).expect("json");
        assert_eq!(body["title"], "Song");
        assert_eq!(body["volume"], 33);
    }

    async fn motion_status(address: Option<String>, token: &str) -> StatusCode {
        motion_router(access(), address)
            .oneshot(request("GET", "/v1/player/motion", token, ""))
            .await
            .expect("response")
            .status()
    }

    #[tokio::test]
    async fn the_motion_route_checks_access_before_the_station() {
        assert_eq!(motion_status(None, "wrong").await, StatusCode::UNAUTHORIZED);
        assert_eq!(motion_status(None, "chat").await, StatusCode::FORBIDDEN);
        assert_eq!(motion_status(None, "owner").await, StatusCode::NOT_FOUND);
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = closed.local_addr().expect("address").to_string();
        drop(closed);
        assert_eq!(
            motion_status(Some(address.clone()), "wrong").await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            motion_status(Some(address), "owner").await,
            StatusCode::BAD_GATEWAY
        );
    }

    #[tokio::test]
    async fn without_an_entity_the_player_is_not_configured() {
        let router = router(fake(), access(), None);
        let response = router
            .clone()
            .oneshot(request("GET", "/v1/player", "owner", ""))
            .await
            .expect("response");
        let body: Value = serde_json::from_slice(&body_of(response).await).expect("json");
        assert_eq!(body["configured"], false);
        let command = router
            .oneshot(request(
                "POST",
                "/v1/player/command",
                "owner",
                r#"{"action":"next"}"#,
            ))
            .await
            .expect("response");
        assert_eq!(command.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_command_calls_the_configured_entity() {
        let backend = fake();
        let router = router(backend.clone(), access(), Some(ENTITY.to_owned()));
        let response = router
            .clone()
            .oneshot(request(
                "POST",
                "/v1/player/command",
                "owner",
                r#"{"action":"volume","level":40}"#,
            ))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let bad = router
            .oneshot(request("POST", "/v1/player/command", "owner", "{}"))
            .await
            .expect("response");
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        let calls = backend.calls.lock().expect("lock");
        assert_eq!(
            *calls,
            vec![(
                "volume_set".to_owned(),
                ENTITY.to_owned(),
                json!({"volume_level": 0.4})
            )]
        );
    }

    #[tokio::test]
    async fn artwork_is_proxied_from_the_entity_picture() {
        let router = router(fake(), access(), Some(ENTITY.to_owned()));
        let response = router
            .oneshot(request("GET", "/v1/player/artwork?v=abc", "owner", ""))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            body_of(response).await,
            b"/api/media_player_proxy/media_player.station?token=t".to_vec()
        );
    }
}
