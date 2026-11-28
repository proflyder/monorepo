use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Uri};
use axum::routing::post;

use crate::api::{Options, Proxy};
use crate::chat_relay::SessionPolicy;
use crate::domain::clock::SystemClock;
use crate::relay::Upstream;

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<(String, HeaderMap, String)>>>);

async fn hermes(seen: Seen) -> String {
    let handler = move |uri: Uri, headers: HeaderMap, body: Bytes| {
        let seen = seen.clone();
        async move {
            seen.0.lock().expect("lock").push((
                uri.to_string(),
                headers,
                String::from_utf8_lossy(&body).into_owned(),
            ));
            (
                [("content-type", "application/json")],
                "{\"id\":\"c\",\"object\":\"chat.completion\",\"choices\":[{\"index\":0,\"message\":{\"role\":\"assistant\",\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}",
            )
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let app = Router::new().fallback(post(handler));
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{address}")
}

fn proxy(upstream: &str) -> Router {
    let upstream = Upstream::new(upstream, std::time::Duration::from_secs(5)).expect("upstream");
    Arc::new(Proxy::new(Options {
        upstream,
        targets: crate::relay::Targets::new(),
        reasoning_effort: "low".to_owned(),
        max_body: 1 << 20,
        cancel_phrases: Vec::new(),
        router: None,
        clock: Arc::new(SystemClock),
    }))
    .router()
}

#[tokio::test]
async fn the_speaker_keeps_talking_to_the_single_completions_session() {
    let seen = Seen::default();
    let upstream = hermes(seen.clone()).await;
    let app = proxy(&upstream);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let client = reqwest::Client::new();
    for text in ["включи свет", "а теперь выключи"] {
        let response = client
            .post(format!("http://{address}/v1/chat/completions"))
            .header("content-type", "application/json")
            .body(format!(
                "{{\"messages\":[{{\"role\":\"user\",\"content\":\"{text}\"}}]}}"
            ))
            .send()
            .await
            .expect("send");
        assert!(response.status().is_success());
    }
    let calls = seen.0.lock().expect("lock").clone();
    assert_eq!(calls.len(), 2);
    for (path, headers, body) in &calls {
        assert_eq!(path, "/v1/chat/completions");
        assert!(
            headers
                .keys()
                .all(|name| !name.as_str().contains("session")),
            "{headers:?}"
        );
        let value: serde_json::Value = serde_json::from_str(body).expect("json");
        let fields = value.as_object().expect("object");
        assert!(fields.keys().all(|key| !key.contains("session")), "{body}");
    }
}

#[test]
fn the_app_relay_refuses_every_session_but_the_app_ones() {
    let policy = SessionPolicy::new("home-app", "app_");
    for foreign in [
        "api_1795129665_0a1b2c3d",
        "voice",
        "station",
        "telegram",
        "",
        "app_",
    ] {
        assert!(!policy.allows(foreign), "{foreign}");
    }
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{address}")
}

#[tokio::test]
async fn each_profile_reaches_its_own_instance_with_its_own_key() {
    use std::time::Duration;

    use axum::Json;
    use axum::routing::get;

    use crate::domain::instances::RouteTable;
    use crate::services::{Gateway, HaAccess, ProfileReader, VoiceRouter};

    let legacy = Seen::default();
    let work = Seen::default();
    let legacy_url = hermes(legacy.clone()).await;
    let work_url = hermes(work.clone()).await;
    let ha = serve(Router::new().route(
        "/api/states/input_select.voice",
        get(|| async { Json(serde_json::json!({"state": "Рабочий"})) }),
    ))
    .await;
    let gw = serve(Router::new().route(
        "/v1/voice/utterance",
        post(|| async { Json(serde_json::json!({"route": "hermes"})) }),
    ))
    .await;
    let dir = std::env::temp_dir().join(format!("voice-proxy-routes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let key = dir.join("work");
    std::fs::write(&key, "work-key").expect("key");
    let routes = Arc::new(
        RouteTable::parse(&format!(
            "profiles:\n  personal: {{instance: legacy, on_gateway_down: forward}}\n  work: {{instance: work, on_gateway_down: refuse}}\ninstances:\n  legacy: {{upstream: \"{legacy_url}\"}}\n  work: {{upstream: \"{work_url}\", key_file: {}}}\n",
            key.display()
        ))
        .expect("routes"),
    );
    let access = Arc::new(HaAccess::new(
        &ha,
        Duration::from_secs(2),
        Arc::new(|| "token".to_owned()),
    ));
    let reader = Arc::new(ProfileReader::new(
        access,
        "input_select.voice",
        Duration::from_secs(1),
        Arc::new(SystemClock),
    ));
    let gateway = Arc::new(
        Gateway::new(&gw, Arc::new(|| "token".to_owned()), Duration::from_secs(2))
            .expect("gateway"),
    );
    let router = Arc::new(VoiceRouter::new(reader, Arc::clone(&routes), gateway, None));
    let app = Arc::new(Proxy::new(Options {
        upstream: Upstream::new(&legacy_url, Duration::from_secs(5)).expect("upstream"),
        targets: crate::relay::targets(&routes).expect("targets"),
        reasoning_effort: "low".to_owned(),
        max_body: 1 << 20,
        cancel_phrases: Vec::new(),
        router: Some(router),
        clock: Arc::new(SystemClock),
    }))
    .router();
    let proxy = serve(app).await;
    let response = reqwest::Client::new()
        .post(format!("{proxy}/v1/chat/completions"))
        .header("content-type", "application/json")
        .header("authorization", "Bearer from-ha")
        .body("{\"messages\":[{\"role\":\"user\",\"content\":\"статус задачи\"}]}")
        .send()
        .await
        .expect("send");
    assert!(response.status().is_success());
    assert!(legacy.0.lock().expect("lock").is_empty());
    let calls = work.0.lock().expect("lock").clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1["authorization"], "Bearer work-key");
    let _ = std::fs::remove_dir_all(dir);
}
