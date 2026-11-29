use std::sync::{Arc, Mutex};

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::hermes::{self, SseParser, Turn, TurnApi as _, TurnEvent};

#[test]
fn the_sse_parser_handles_split_frames() {
    let mut parser = SseParser::default();
    assert!(
        parser
            .push("event: assistant.delta\ndata: {\"del")
            .is_empty()
    );
    let events = parser.push("ta\":\"x\"}\n\n: keepalive\n\nevent: done\r\ndata: {}\r\n\r\n");
    assert_eq!(
        events,
        vec![
            ("assistant.delta".to_owned(), "{\"delta\":\"x\"}".to_owned()),
            ("done".to_owned(), "{}".to_owned())
        ]
    );
}

#[tokio::test]
async fn the_http_client_creates_the_session_and_reads_the_stream() {
    use axum::routing::post;
    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let create_calls = Arc::clone(&calls);
    let stream_calls = Arc::clone(&calls);
    let app = Router::new()
        .route(
            "/api/sessions",
            post(move |body: String| {
                let calls = Arc::clone(&create_calls);
                async move {
                    calls.lock().expect("calls").push(body);
                    (StatusCode::CONFLICT, "{}")
                }
            }),
        )
        .route(
            "/api/sessions/{id}/chat/stream",
            post(move |body: String| {
                let calls = Arc::clone(&stream_calls);
                async move {
                    calls.lock().expect("calls").push(body);
                    (
                        [("content-type", "text/event-stream")],
                        "event: run.started\ndata: {}\n\nevent: assistant.delta\ndata: {\"delta\":\"Пр\"}\n\nevent: assistant.delta\ndata: {\"delta\":\"ивет\"}\n\nevent: assistant.completed\ndata: {\"content\":\"Привет\"}\n\nevent: done\ndata: {}\n\n",
                    )
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let client = hermes::Client::new(
        &format!("http://{address}"),
        "relay".to_owned(),
        "prompt".to_owned(),
    )
    .expect("client");
    let (sink, mut events) = mpsc::channel(16);
    let turn = Turn {
        session: "home-app",
        title: Some("Главный чат"),
        message: json!("hi"),
    };
    client.run(turn, sink).await;
    let mut received = Vec::new();
    while let Some(event) = events.recv().await {
        received.push(event);
    }
    assert_eq!(
        received,
        vec![
            TurnEvent::Delta("Пр".to_owned()),
            TurnEvent::Delta("ивет".to_owned()),
            TurnEvent::Completed("Привет".to_owned())
        ]
    );
    let calls = calls.lock().expect("calls").clone();
    let create: Value = serde_json::from_str(&calls[0]).expect("create");
    assert_eq!(create["id"], "home-app");
    let turn: Value = serde_json::from_str(&calls[1]).expect("turn");
    assert_eq!(turn, json!({"message": "hi", "system_message": "prompt"}));
}

