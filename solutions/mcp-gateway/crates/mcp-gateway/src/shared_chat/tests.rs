use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse as _;
use axum::routing::any;
use home_app_auth::Module;
use home_chat::model::{Kind, Message, Role, Status};
use tower::ServiceExt as _;

use super::proxy::{ChatProxy, alerts_router, router};
use super::relay::{PushRelay, notice};
use crate::assistants::Upstream;
use crate::push::{Delivery, Device, PushApi};
use crate::tools::BoxFuture;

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
    let pushed = notice("work", "Рабочий", &reply(Status::Done, " **Готово** ")).expect("notice");
    assert_eq!(pushed.module, Module::Chat);
    assert_eq!(pushed.title, "Рабочий");
    assert_eq!(pushed.body, "Готово");
    assert_eq!(
        pushed.link,
        "home://chat/session/app_1/message/m2?instance=work"
    );
    assert!(notice("work", "Рабочий", &reply(Status::Streaming, "Гот")).is_none());
    assert!(notice("work", "Рабочий", &reply(Status::Done, "  ")).is_none());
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

#[tokio::test]
async fn paths_outside_the_chat_routes_are_not_forwarded() {
    let seen: Seen = Arc::default();
    let proxy = ChatProxy::new(&Upstream {
        url: fake_upstream(Arc::clone(&seen)).await,
        token: "work-key".to_owned(),
    })
    .expect("proxy");
    let app = router(Arc::new(proxy));
    for path in [
        "/v1/chat/../../api/watches",
        "/v1/chat/%2e%2e/%2e%2e/api/watches",
        "/v1/chat/sessions/%2E%2e",
        "/v1/chat/sessions/../header",
        "/v1/chat/attachments/a%2Fb",
        "/v1/chat/attachments/a%5cb",
        "/v1/chat/completions",
    ] {
        let (status, _, _) = send(&app, Method::GET, path).await;
        assert_ne!(status, StatusCode::OK, "{path}");
        let (status, _, _) = send(&app, Method::DELETE, path).await;
        assert_ne!(status, StatusCode::OK, "{path}");
    }
    assert!(seen.lock().expect("seen").is_empty());
}

struct NoTurns;

impl home_chat::turn::TurnApi for NoTurns {
    fn run<'a>(
        &'a self,
        _turn: home_chat::turn::Turn<'a>,
        _sink: tokio::sync::mpsc::Sender<home_chat::turn::TurnEvent>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn title<'a>(&'a self, _session: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    fn patch<'a>(
        &'a self,
        _session: &'a str,
        _fields: serde_json::Value,
    ) -> BoxFuture<'a, Result<(), home_chat::model::ErrorKey>> {
        Box::pin(async { Ok(()) })
    }

    fn delete<'a>(
        &'a self,
        _session: &'a str,
    ) -> BoxFuture<'a, Result<(), home_chat::model::ErrorKey>> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Default)]
struct RecordingPush(Mutex<Vec<(Module, String, String, String)>>);

impl PushApi for RecordingPush {
    fn devices<'a>(&'a self) -> BoxFuture<'a, Result<Vec<Device>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn find<'a>(
        &'a self,
        _reason: &'a str,
        _device_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Delivery, String>> {
        Box::pin(async { Ok(Delivery::default()) })
    }

    fn notify<'a>(
        &'a self,
        _title: &'a str,
        _body: &'a str,
        _deep_link: Option<&'a str>,
        _device_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Delivery, String>> {
        Box::pin(async { Ok(Delivery::default()) })
    }

    fn notify_module<'a>(
        &'a self,
        module: Module,
        title: &'a str,
        body: &'a str,
        deep_link: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Delivery, String>> {
        self.0.lock().expect("pushes").push((
            module,
            title.to_owned(),
            body.to_owned(),
            deep_link.unwrap_or_default().to_owned(),
        ));
        Box::pin(async { Ok(Delivery::default()) })
    }
}

fn alert(name: &str, status: &str) -> home_chat::alerts::Webhook {
    serde_json::from_value(serde_json::json!({"alerts": [{
        "status": status,
        "labels": {"alertname": name, "severity": "critical"},
        "annotations": {"summary": "**Диск** заполнен"},
        "startsAt": "2026-11-20T08:00:00Z",
        "endsAt": "2026-11-20T08:30:00Z",
        "fingerprint": name,
    }]}))
    .expect("webhook")
}

fn instance_chat() -> Arc<home_chat::Chat> {
    let ids = std::sync::atomic::AtomicUsize::new(0);
    home_chat::Chat::start(home_chat::Options {
        default_session: "main".to_owned(),
        store: Arc::new(home_chat::store::Store::in_memory().expect("store")),
        turns: Arc::new(NoTurns),
        media: None,
        stt: None,
        push: None,
        notify: home_chat::Notify::default(),
        speaker: None,
        alerts: None,
        now: Arc::new(|| 1),
        new_id: Arc::new(move || {
            format!("m{}", ids.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
        }),
    })
    .expect("chat")
}

#[tokio::test]
async fn the_relay_pushes_firing_alerts_and_announced_messages_once() {
    let chat = instance_chat();
    let card = home_chat::cards::Card {
        title: "**Сборка** готова".to_owned(),
        ..home_chat::cards::Card::default()
    };
    let old = chat.post_card("main", "old", &card, true).expect("old");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let app: Router = home_chat::router(Arc::clone(&chat));
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let push = Arc::new(RecordingPush::default());
    let relay = PushRelay::new(
        &Upstream {
            url,
            token: "work-key".to_owned(),
        },
        "work".to_owned(),
        "Рабочий".to_owned(),
        Arc::clone(&push) as Arc<dyn PushApi>,
    )
    .expect("relay");
    let cancel = tokio_util::sync::CancellationToken::new();
    let running = tokio::spawn(relay.run(cancel.clone()));
    while chat.listeners() == 0 {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }

    chat.update_card(&old.id, None, &card).expect("old pressed");
    chat.post_card("main", "quiet", &card, false)
        .expect("quiet");
    let loud = chat.post_card("main", "loud", &card, true).expect("loud");
    chat.update_card(&loud.id, None, &card).expect("pressed");
    chat.ingest(&alert("DiskFull", "firing"));
    chat.ingest(&alert("DiskFull", "firing"));
    chat.ingest(&alert("DiskFull", "resolved"));
    chat.ingest(&alert("Late", "resolved"));
    let last = chat.post_notified("main", "конец").expect("last");

    let pushes = || push.0.lock().expect("pushes").clone();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !pushes().iter().any(|sent| sent.2 == "конец") {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the last message is pushed");
    cancel.cancel();
    running.await.expect("relay stops");
    let sent = pushes();
    assert_eq!(sent.len(), 3, "{sent:?}");
    let of = |body: &str| {
        sent.iter()
            .find(|push| push.2 == body)
            .cloned()
            .expect("push")
    };
    assert_eq!(
        of("Сборка готова"),
        (
            Module::Chat,
            "Рабочий".to_owned(),
            "Сборка готова".to_owned(),
            format!("home://chat/session/main/message/{}?instance=work", loud.id)
        )
    );
    let alerted = of("Диск заполнен");
    assert_eq!(
        (alerted.0, alerted.1.as_str()),
        (Module::Alerts, "🔴 DiskFull")
    );
    assert_eq!(
        of("конец").3,
        format!("home://chat/session/main/message/{}?instance=work", last.id)
    );
}

async fn relay_to(events: axum::routing::MethodRouter, push: Arc<RecordingPush>) -> PushRelay {
    let app = Router::new()
        .route(
            "/v1/chat/messages",
            axum::routing::get(|| async { "{\"cursor\":0}" }),
        )
        .route("/v1/chat/events", events);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    PushRelay::new(
        &Upstream {
            url,
            token: "work-key".to_owned(),
        },
        "work".to_owned(),
        "Рабочий".to_owned(),
        push,
    )
    .expect("relay")
}

#[tokio::test]
async fn the_relay_keeps_a_letter_split_between_two_chunks() {
    let message = instance_chat()
        .post_notified("main", "Привет, мир")
        .expect("message");
    let event = home_chat::model::MessageEvent {
        notify_version: Some(message.version),
        message,
    };
    let frame = format!(
        "event: message\r\ndata: {}\r\n\r\n",
        serde_json::to_string(&event).expect("json")
    );
    let middle_of_a_letter = frame.find("Привет").expect("text") + 1;
    let between_line_ends = frame.len() - 1;
    let events = axum::routing::get(move || async move {
        let bytes = frame.into_bytes();
        let chunks = [
            bytes[..middle_of_a_letter].to_vec(),
            bytes[middle_of_a_letter..between_line_ends].to_vec(),
            bytes[between_line_ends..].to_vec(),
        ];
        Body::from_stream(futures::StreamExt::then(
            futures::stream::iter(chunks),
            |chunk| async move {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                Ok::<_, std::io::Error>(chunk)
            },
        ))
    });
    let push = Arc::new(RecordingPush::default());
    let relay = relay_to(events, Arc::clone(&push)).await;
    relay.follow(&mut None).await.expect("stream ends");
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while push.0.lock().expect("pushes").is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("pushed");
    assert_eq!(push.0.lock().expect("pushes")[0].2, "Привет, мир");
}

#[tokio::test]
async fn the_relay_reports_a_refused_event_stream() {
    let refused = axum::routing::get(|| async { StatusCode::UNAUTHORIZED });
    let relay = relay_to(refused, Arc::new(RecordingPush::default())).await;
    let reason = relay.follow(&mut None).await.expect_err("refused");
    assert!(reason.starts_with("events: "), "{reason}");
    assert!(reason.contains("401"), "{reason}");
    assert!(!reason.contains("127.0.0.1"), "{reason}");
}
