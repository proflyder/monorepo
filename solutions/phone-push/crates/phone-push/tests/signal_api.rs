mod support;

use std::time::Duration;

use axum::http::StatusCode;
use phone_push::signal_api::{MAX_BODY_BYTES, PATH};
use phone_push::signal_gate::PER_NODE_AND_WINDOW;
use serde_json::{Value, json};
use support::{Outside, RELAY_TOKEN, SERVICE_TOKEN, service};

fn signal(id: u32) -> Value {
    json!({
        "signal_id": format!("{id:032x}"),
        "kind": "finished",
        "node_id": "a".repeat(32),
        "ref": "0".repeat(32),
        "occurred_at_unix_ms": 1_767_225_600_000_i64,
    })
}

async fn post(url: &str, path: &str, token: &str, body: String) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{url}{path}"))
        .bearer_auth(token)
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .expect("response")
}

async fn submit(url: &str, id: u32) -> (StatusCode, String) {
    let response = post(url, PATH, RELAY_TOKEN, signal(id).to_string()).await;
    (response.status(), response.text().await.expect("text"))
}

fn sent(outside: &Outside) -> usize {
    outside.messages.lock().expect("lock").len()
}

async fn until_sent(outside: &Outside, count: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while sent(outside) < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the message reaches FCM");
}

#[tokio::test]
async fn a_signal_goes_once_to_the_phones_of_the_owner_and_leaves_no_history() {
    let (url, outside) = service(Some(RELAY_TOKEN)).await;
    assert_eq!(
        submit(&url, 1).await,
        (StatusCode::OK, r#"{"result":"delivered"}"#.to_owned())
    );
    assert_eq!(
        submit(&url, 1).await,
        (StatusCode::OK, r#"{"result":"duplicate"}"#.to_owned())
    );
    assert_eq!(sent(&outside), 1);
    assert_eq!(*outside.modules.lock().expect("lock"), ["system"]);
    assert!(outside.history.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn the_two_tokens_do_not_open_each_others_routes() {
    let (url, outside) = service(Some(RELAY_TOKEN)).await;
    for token in [SERVICE_TOKEN, "", "relay-toke"] {
        let refused = post(&url, PATH, token, signal(1).to_string()).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED, "{token}");
    }
    let find = "/v1/push/find";
    let refused = post(&url, find, RELAY_TOKEN, "{}".to_owned()).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(sent(&outside), 0);
    let found = post(&url, find, SERVICE_TOKEN, "{}".to_owned()).await;
    assert_eq!(found.status(), StatusCode::OK);
}

#[tokio::test]
async fn without_a_token_the_route_is_absent_and_the_rest_works() {
    let (url, _outside) = service(None).await;
    for token in [RELAY_TOKEN, SERVICE_TOKEN, ""] {
        let refused = post(&url, PATH, token, signal(1).to_string()).await;
        assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    }
    let health = reqwest::get(format!("{url}/readyz")).await.expect("health");
    assert_eq!(health.status(), StatusCode::OK);
    let found = post(&url, "/v1/push/find", SERVICE_TOKEN, "{}".to_owned()).await;
    assert_eq!(found.status(), StatusCode::OK);
}

#[tokio::test]
async fn an_invalid_or_oversized_body_is_refused() {
    let (url, outside) = service(Some(RELAY_TOKEN)).await;
    let mut titled = signal(1);
    titled["title"] = json!("private");
    for body in [titled.to_string(), String::new(), "[]".to_owned()] {
        let refused = post(&url, PATH, RELAY_TOKEN, body).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    }
    let padded = signal(1).to_string() + &" ".repeat(MAX_BODY_BYTES);
    let refused = post(&url, PATH, RELAY_TOKEN, padded).await;
    assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(sent(&outside), 0);
}

#[tokio::test]
async fn a_signal_that_reached_no_phone_is_not_accepted_and_can_be_repeated() {
    let (url, outside) = service(Some(RELAY_TOKEN)).await;
    *outside.phones.lock().expect("lock") = None;
    assert_eq!(submit(&url, 1).await.0, StatusCode::BAD_GATEWAY);
    *outside.phones.lock().expect("lock") = Some(Vec::new());
    assert_eq!(submit(&url, 1).await.0, StatusCode::BAD_GATEWAY);
    *outside.phones.lock().expect("lock") = Some(vec!["owner"]);
    *outside.fcm_status.lock().expect("lock") = StatusCode::FORBIDDEN;
    assert_eq!(submit(&url, 1).await.0, StatusCode::BAD_GATEWAY);
    *outside.fcm_status.lock().expect("lock") = StatusCode::OK;
    assert!(submit(&url, 1).await.1.contains("delivered"));
}

#[tokio::test]
async fn a_repeat_during_or_after_an_abandoned_delivery_sends_nothing_twice() {
    let (url, outside) = service(Some(RELAY_TOKEN)).await;
    let permits = outside.fcm_open.available_permits();
    outside.fcm_open.forget_permits(permits);
    let first = {
        let url = url.clone();
        tokio::spawn(async move { submit(&url, 1).await })
    };
    until_sent(&outside, 1).await;
    first.abort();
    assert_eq!(submit(&url, 1).await.0, StatusCode::CONFLICT);
    outside.fcm_open.add_permits(1);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !submit(&url, 1).await.1.contains("duplicate") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the abandoned delivery is remembered");
    assert_eq!(sent(&outside), 1);
}

#[tokio::test]
async fn a_flood_of_one_node_is_cut_off_with_a_time_to_wait() {
    let (url, outside) = service(Some(RELAY_TOKEN)).await;
    for id in 0..PER_NODE_AND_WINDOW {
        assert_eq!(submit(&url, id).await.0, StatusCode::OK);
    }
    let refused = post(&url, PATH, RELAY_TOKEN, signal(1000).to_string()).await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait = refused.headers()["retry-after"].to_str().expect("text");
    assert!((1..=60).contains(&wait.parse::<u32>().expect("seconds")));
    assert_eq!(sent(&outside), PER_NODE_AND_WINDOW as usize);
}
