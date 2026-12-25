use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use home_secret::Token;
use phone_push::api::PushState;
use phone_push::app::service_router;
use phone_push::devices::Registry;
use phone_push::fcm::Sender;
use phone_push::history::{HISTORY_PATH, HistoryClient};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

const PRIVATE_KEY_PEM: &str = include_str!("../../testdata/service-account.pem");
const TIMEOUT: Duration = Duration::from_secs(5);

pub const SERVICE_TOKEN: &str = "push-token";
pub const RELAY_TOKEN: &str = "relay-token";

pub struct Outside {
    pub phones: Mutex<Option<Vec<&'static str>>>,
    pub fcm_status: Mutex<StatusCode>,
    pub fcm_open: Semaphore,
    pub modules: Mutex<Vec<String>>,
    pub messages: Mutex<Vec<Value>>,
    pub history: Mutex<Vec<Value>>,
}

type Shared = State<Arc<Outside>>;

#[derive(serde::Deserialize)]
struct DeviceQuery {
    module: Option<String>,
}

async fn devices(
    State(outside): Shared,
    Query(query): Query<DeviceQuery>,
) -> Result<Json<Value>, StatusCode> {
    outside
        .modules
        .lock()
        .expect("lock")
        .push(query.module.unwrap_or_default());
    let phones = outside.phones.lock().expect("lock").clone();
    let phones = phones.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let devices: Vec<Value> = phones
        .iter()
        .map(|token| json!({"deviceId": format!("phone-{token}"), "token": token}))
        .collect();
    Ok(Json(json!({ "devices": devices })))
}

async fn send(State(outside): Shared, Json(body): Json<Value>) -> StatusCode {
    outside.messages.lock().expect("lock").push(body);
    outside.fcm_open.acquire().await.expect("open").forget();
    *outside.fcm_status.lock().expect("lock")
}

async fn record(State(outside): Shared, Json(body): Json<Value>) -> StatusCode {
    outside.history.lock().expect("lock").push(body);
    StatusCode::OK
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

pub async fn service(relay_token: Option<&str>) -> (String, Arc<Outside>) {
    let outside = Arc::new(Outside {
        phones: Mutex::new(Some(vec!["owner"])),
        fcm_status: Mutex::new(StatusCode::OK),
        fcm_open: Semaphore::new(Semaphore::MAX_PERMITS),
        modules: Mutex::default(),
        messages: Mutex::default(),
        history: Mutex::default(),
    });
    let base = serve(
        Router::new()
            .route(
                "/token",
                post(|| async { Json(json!({"access_token": "access", "expires_in": 3600})) }),
            )
            .route("/v1/projects/{project}/messages:send", post(send))
            .route("/v1/push/devices", get(devices))
            .route(HISTORY_PATH, post(record))
            .with_state(Arc::clone(&outside)),
    )
    .await;
    let account = json!({
        "project_id": "home-test-project",
        "client_email": "push@example.test",
        "private_key": PRIVATE_KEY_PEM,
    })
    .to_string();
    let scheduler = Token::new("scheduler-token");
    let state = PushState {
        sender: Arc::new(
            Sender::new(&account, &format!("{base}/token"), &base, TIMEOUT).expect("sender"),
        ),
        registry: Arc::new(Registry::new(&base, scheduler.clone(), TIMEOUT).expect("registry")),
        history: Arc::new(HistoryClient::new(&base, scheduler, TIMEOUT).expect("history")),
        token: Token::new(SERVICE_TOKEN),
    };
    let url = serve(service_router(state, relay_token.map(Token::new))).await;
    (url, outside)
}
