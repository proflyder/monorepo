use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse as _;
use axum::routing::any;
use home_chat::model::{Kind, Message, Role, Status};
use tower::ServiceExt as _;

use super::proxy::{ChatProxy, alerts_router, router};
use super::relay::notice;
use crate::assistants::Upstream;

type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

async fn fake_upstream(seen: Seen) -> String {
    let app = Router::new().fallback(any(move |request: Request| {
        let seen = Arc::clone(&seen);
        async move {
            let auth = request
                .headers()
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let line = (
                request.method().to_string(),
                request.uri().to_string(),
                auth,
            );
            seen.lock().expect("seen").push(line);
            if request.uri().path() == "/v1/chat/events" {
                return (
                    [("content-type", "text/event-stream")],
                    "event: message\ndata: {}\n\n",
                )
                    .into_response();
            }
            (
                [("content-type", "application/json")],
                "{\"deleted\":\"s1\"}",
            )
                .into_response()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{address}")
}

async fn send(app: &Router, method: Method, uri: &str) -> (StatusCode, String, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", "Bearer phone-token")
        .body(Body::empty())
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = axum::body::to_bytes(response.into_body(), 1 << 16)
        .await
        .expect("body");
    (status, kind, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn the_proxy_forwards_deletes_and_streams_with_the_instance_key() {
    let seen: Seen = Arc::default();
    let url = fake_upstream(Arc::clone(&seen)).await;
    let proxy = ChatProxy::new(&Upstream {
        url,
        token: "work-key".to_owned(),
    })
    .expect("proxy");
    let app = router(Arc::new(proxy));
    let (status, _, body) = send(&app, Method::DELETE, "/v1/chat/sessions/s1").await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, "{\"deleted\":\"s1\"}")
    );
    let (_, kind, events) = send(&app, Method::GET, "/v1/chat/events?after=3").await;
    assert_eq!(kind, "text/event-stream");
    assert_eq!(events, "event: message\ndata: {}\n\n");
    assert_eq!(
        seen.lock().expect("seen").clone(),
        vec![
            (
                "DELETE".to_owned(),
                "/v1/chat/sessions/s1".to_owned(),
                "Bearer work-key".to_owned()
            ),
            (
                "GET".to_owned(),
                "/v1/chat/events?after=3".to_owned(),
                "Bearer work-key".to_owned()
            ),
        ]
    );
}

#[tokio::test]
async fn an_unreachable_instance_answers_with_a_chat_error() {
    let proxy = ChatProxy::new(&Upstream {
        url: "http://127.0.0.1:1".to_owned(),
        token: "work-key".to_owned(),
    })
    .expect("proxy");
    let (status, _, body) = send(&router(Arc::new(proxy)), Method::GET, "/v1/chat/sessions").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body, "{\"code\":\"chat_upstream_unavailable\"}");
}

fn reply(status: Status, text: &str) -> Message {
    Message {
        id: "m2".to_owned(),
        session_id: "app_1".to_owned(),
        seq: 2,
        version: 2,
        client_id: None,
        role: Role::Assistant,
        kind: Kind::Text,
        text: text.to_owned(),
        reply_to: None,
        status,
        error: None,
        attachments: Vec::new(),
        transcript: None,
        alert: None,
        card: None,
        suggestions: Vec::new(),
        created_at: 0,
        updated_at: 0,
    }
}

#[test]
fn only_finished_replies_become_pushes() {
    let pushed = notice("Рабочий", &reply(Status::Done, " Готово ")).expect("notice");
    assert_eq!(pushed.title, "Рабочий");
    assert_eq!(pushed.body, "Готово");
    assert_eq!(pushed.link, "home://chat/session/app_1/message/m2");
    assert!(notice("Рабочий", &reply(Status::Streaming, "Гот")).is_none());
    assert!(notice("Рабочий", &reply(Status::Done, "  ")).is_none());
}

#[tokio::test]
async fn alerts_reach_the_default_instance_with_its_key_and_nothing_else_passes() {
    let seen: Seen = Arc::default();
    let url = fake_upstream(Arc::clone(&seen)).await;
    let proxy = ChatProxy::new(&Upstream {
        url,
        token: "personal-key".to_owned(),
    })
    .expect("proxy");
    let app: Router = alerts_router(Arc::new(proxy));
    let (status, _, _) = send(&app, Method::POST, "/v1/chat/alerts").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&app, Method::GET, "/v1/chat/sessions").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        *seen.lock().expect("seen"),
        vec![(
            "POST".to_owned(),
            "/v1/chat/alerts".to_owned(),
            "Bearer personal-key".to_owned()
        )]
    );
}

fn principal_with(modules: &[&str]) -> home_app_auth::Principal {
    home_app_auth::AccessSnapshot {
        revision: 1,
        tokens: vec![home_app_auth::TokenRecord {
            id: "phone".to_owned(),
            name: "phone".to_owned(),
            sha256: home_app_auth::sha256_hex("phone-token"),
            owner: false,
            modules: modules.iter().map(|module| (*module).to_owned()).collect(),
        }],
    }
    .authenticate_token("phone-token")
    .expect("principal")
}

async fn hiding_upstream() -> String {
    let app = Router::new().fallback(any(|request: Request| async move {
        request
            .headers()
            .contains_key(home_chat::ALERTS_HIDDEN_HEADER)
            .to_string()
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{address}")
}

#[tokio::test]
async fn the_proxy_hides_alerts_unless_the_caller_holds_the_alerts_grant() {
    let proxy = Arc::new(
        ChatProxy::new(&Upstream {
            url: hiding_upstream().await,
            token: "work-key".to_owned(),
        })
        .expect("proxy"),
    );
    let anonymous = router(Arc::clone(&proxy));
    let chat_only = router(Arc::clone(&proxy)).layer(axum::Extension(principal_with(&["chat"])));
    let alerting = router(proxy).layer(axum::Extension(principal_with(&["chat", "alerts"])));
    let hidden = |app| async move { send(&app, Method::GET, "/v1/chat/messages").await.2 };
    assert_eq!(hidden(anonymous).await, "true");
    assert_eq!(hidden(chat_only).await, "true");
    assert_eq!(hidden(alerting).await, "false");
}

const APP_CHAT_ENDPOINTS: [(&str, &str); 15] = [
    ("GET", "/v1/chat/sessions?archived=false"),
    ("POST", "/v1/chat/sessions"),
    ("PATCH", "/v1/chat/sessions/s1"),
    ("DELETE", "/v1/chat/sessions/s1"),
    ("GET", "/v1/chat/sessions/s1/commands"),
    ("GET", "/v1/chat/sessions/s1/header"),
    ("POST", "/v1/chat/sessions/s1/run"),
    ("GET", "/v1/chat/messages?session=s1&limit=50"),
    ("POST", "/v1/chat/messages"),
    ("POST", "/v1/chat/messages/m1/retry"),
    ("POST", "/v1/chat/messages/m1/stop"),
    ("POST", "/v1/chat/messages/m1/actions/reply-skip"),
    ("POST", "/v1/chat/attachments?name=a.png"),
    ("GET", "/v1/chat/attachments/f1"),
    ("GET", "/v1/chat/events?after=0&session=s1"),
];

#[tokio::test]
async fn every_app_chat_endpoint_reaches_the_instance_through_the_gateway() {
    let seen: Seen = Arc::default();
    let proxy = ChatProxy::new(&Upstream {
        url: fake_upstream(Arc::clone(&seen)).await,
        token: "work-key".to_owned(),
    })
    .expect("proxy");
    let assistants = Arc::new(crate::assistants::Assistants::new(
        "personal".to_owned(),
        vec![crate::assistants::Assistant {
            id: "personal".to_owned(),
            title: "Personal".to_owned(),
            chat: Some(router(Arc::new(proxy))),
            panel: None,
        }],
    ));
    let app: Router =
        crate::assistants::router(assistants).layer(axum::Extension(principal_with(&["chat"])));
    for (method, path) in APP_CHAT_ENDPOINTS {
        let method = Method::from_bytes(method.as_bytes()).expect("method");
        let (status, _, _) = send(&app, method.clone(), path).await;
        assert_eq!(status, StatusCode::OK, "{method} {path}");
        let last = seen
            .lock()
            .expect("seen")
            .last()
            .cloned()
            .expect("forwarded");
        assert_eq!(
            last,
            (
                method.to_string(),
                path.to_owned(),
                "Bearer work-key".to_owned()
            )
        );
    }
    for path in [
        "/api/chat/sessions/s1/commands",
        "/api/chat/sessions/s1/header",
        "/api/watches/inbox/run",
    ] {
        let (status, _, _) = send(&app, Method::GET, path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}
