use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use home_secret::Token;
use phone_push::api::{self, PushState};
use phone_push::devices::Registry;
use phone_push::fcm::Sender;
use phone_push::history::{HISTORY_PATH, HistoryClient};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

const PRIVATE_KEY_PEM: &str = include_str!("../testdata/service-account.pem");
const TIMEOUT: Duration = Duration::from_secs(5);
const DEAD_TOKEN: &str = "dead";

struct Fake {
    devices: Option<Vec<&'static str>>,
    arrived: mpsc::UnboundedSender<String>,
    release: Notify,
    recorded: mpsc::UnboundedSender<String>,
}

type Shared = State<Arc<Fake>>;

async fn token() -> Json<Value> {
    Json(json!({"access_token": "access", "expires_in": 3600}))
}

async fn send(State(fake): Shared, Json(body): Json<Value>) -> Response {
    let token = body["message"]["token"].as_str().expect("token").to_owned();
    fake.arrived.send(token.clone()).expect("receiver");
    fake.release.notified().await;
    if token == DEAD_TOKEN {
        return (
            StatusCode::NOT_FOUND,
            r#"{"error":{"details":[{"errorCode":"UNREGISTERED"}]}}"#,
        )
            .into_response();
    }
    StatusCode::OK.into_response()
}

async fn devices(State(fake): Shared) -> Response {
    let Some(tokens) = &fake.devices else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let devices: Vec<Value> = tokens
        .iter()
        .map(|token| json!({"deviceId": format!("phone-{token}"), "token": token}))
        .collect();
    Json(json!({"devices": devices})).into_response()
}

async fn record(State(fake): Shared, Json(body): Json<Value>) -> StatusCode {
    let device = body["deviceId"].as_str().expect("device").to_owned();
    fake.recorded.send(device).expect("receiver");
    StatusCode::OK
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

struct Fixture {
    url: String,
    fake: Arc<Fake>,
    arrived: mpsc::UnboundedReceiver<String>,
    recorded: mpsc::UnboundedReceiver<String>,
}

async fn fixture(devices_answer: Option<Vec<&'static str>>) -> Fixture {
    let (arrived_sender, arrived) = mpsc::unbounded_channel();
    let (recorded_sender, recorded) = mpsc::unbounded_channel();
    let fake = Arc::new(Fake {
        devices: devices_answer,
        arrived: arrived_sender,
        release: Notify::new(),
        recorded: recorded_sender,
    });
    let base = serve(
        Router::new()
            .route("/token", post(token))
            .route("/v1/projects/{project}/messages:send", post(send))
            .route("/v1/push/devices", get(devices))
            .route("/v1/push/devices/remove", post(|| async { StatusCode::OK }))
            .route(HISTORY_PATH, post(record))
            .with_state(Arc::clone(&fake)),
    )
    .await;
    let account = json!({
        "project_id": "home-test-project",
        "client_email": "push@example.test",
        "private_key": PRIVATE_KEY_PEM,
    })
    .to_string();
    let service = Token::new("scheduler-token");
    let url = serve(api::router(PushState {
        sender: Arc::new(
            Sender::new(&account, &format!("{base}/token"), &base, TIMEOUT).expect("sender"),
        ),
        registry: Arc::new(Registry::new(&base, service.clone(), TIMEOUT).expect("registry")),
        history: Arc::new(HistoryClient::new(&base, service, TIMEOUT).expect("history")),
        token: Token::new("push-token"),
    }))
    .await;
    Fixture {
        url,
        fake,
        arrived,
        recorded,
    }
}

fn find(url: &str, timeout: Duration) -> reqwest::RequestBuilder {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .expect("client")
        .post(format!("{url}/v1/push/find"))
        .bearer_auth("push-token")
        .header("content-type", "application/json")
        .body("{}")
}

#[tokio::test]
async fn a_registry_outage_is_not_reported_as_a_delivery() {
    let Fixture { url, .. } = fixture(None).await;
    let response = find(&url, TIMEOUT).send().await.expect("response");
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn phones_are_served_at_once_and_a_dead_token_is_counted() {
    let Fixture {
        url,
        fake,
        mut arrived,
        ..
    } = fixture(Some(vec!["live", DEAD_TOKEN])).await;
    let request = tokio::spawn(find(&url, TIMEOUT).send());
    let mut tokens = [
        arrived.recv().await.expect("first phone"),
        arrived.recv().await.expect("second phone"),
    ];
    tokens.sort();
    assert_eq!(tokens, [DEAD_TOKEN, "live"]);
    fake.release.notify_waiters();
    fake.release.notify_one();
    let response = request.await.expect("task").expect("response");
    let body: Value = serde_json::from_str(&response.text().await.expect("body")).expect("json");
    assert_eq!(
        body,
        json!({"sent": 1, "failed": 0, "unregistered": 1, "devices": 2})
    );
}

#[tokio::test]
async fn a_caller_that_leaves_does_not_cancel_the_delivery() {
    let Fixture {
        url,
        fake,
        mut arrived,
        mut recorded,
    } = fixture(Some(vec!["live"])).await;
    let request = tokio::spawn(find(&url, TIMEOUT).send());
    arrived.recv().await.expect("phone");
    request.abort();
    assert!(request.await.expect_err("aborted").is_cancelled());
    tokio::time::sleep(Duration::from_millis(50)).await;
    fake.release.notify_one();
    assert_eq!(recorded.recv().await.as_deref(), Some("phone-live"));
}
