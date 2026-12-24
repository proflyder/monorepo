use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Uri};
use axum::routing::post;

use crate::api::{Options, Proxy};
use crate::domain::clock::SystemClock;
use crate::relay::Upstream;

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<(String, HeaderMap, String)>>>);

async fn upstream_recording(seen: Seen) -> String {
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
    let app = Router::new().fallback(axum::routing::any(handler));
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
        repair: None,
        router: None,
        clock: Arc::new(SystemClock),
    }))
    .router()
}

#[tokio::test]
async fn the_speaker_keeps_talking_to_the_single_completions_session() {
    let seen = Seen::default();
    let upstream = upstream_recording(seen.clone()).await;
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

    let personal = Seen::default();
    let work = Seen::default();
    let personal_url = upstream_recording(personal.clone()).await;
    let work_url = upstream_recording(work.clone()).await;
    let ha = serve(Router::new().route(
        "/api/states/input_select.voice",
        get(|| async { Json(serde_json::json!({"state": "Рабочий"})) }),
    ))
    .await;
    let gw = serve(Router::new().route(
        "/v1/voice/utterance",
        post(|| async { Json(serde_json::json!({"route": "assistant"})) }),
    ))
    .await;
    let dir = std::env::temp_dir().join(format!("voice-proxy-routes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let key = dir.join("work");
    std::fs::write(&key, "work-key").expect("key");
    let routes = Arc::new(
        RouteTable::parse(&format!(
            "profiles:\n  personal: {{instance: personal, on_gateway_down: forward}}\n  work: {{instance: work, on_gateway_down: refuse}}\ninstances:\n  personal: {{upstream: \"{personal_url}\"}}\n  work: {{upstream: \"{work_url}\", key_file: {}}}\n",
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
        upstream: Upstream::new(&personal_url, Duration::from_secs(5)).expect("upstream"),
        targets: crate::relay::targets(&routes).expect("targets"),
        reasoning_effort: "low".to_owned(),
        max_body: 1 << 20,
        cancel_phrases: Vec::new(),
        repair: None,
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
    assert!(personal.0.lock().expect("lock").is_empty());
    let calls = work.0.lock().expect("lock").clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1["authorization"], "Bearer work-key");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn requests_without_a_profile_reach_the_personal_instance_with_its_key() {
    use crate::domain::instances::RouteTable;

    let personal = Seen::default();
    let personal_url = upstream_recording(personal.clone()).await;
    let dir = std::env::temp_dir().join(format!("voice-proxy-default-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let key = dir.join("personal");
    std::fs::write(&key, "personal-key").expect("key");
    let routes = RouteTable::parse(&format!(
        "profiles:\n  personal: {{instance: personal, on_gateway_down: forward}}\n  work: {{instance: personal, on_gateway_down: refuse}}\ninstances:\n  personal: {{upstream: \"{personal_url}\", key_file: {}}}\n",
        key.display()
    ))
    .expect("routes");
    let app = Arc::new(Proxy::new(Options {
        upstream: Upstream::new("http://127.0.0.1:9", std::time::Duration::from_secs(5))
            .expect("upstream"),
        targets: crate::relay::targets(&routes).expect("targets"),
        reasoning_effort: "low".to_owned(),
        max_body: 1 << 20,
        cancel_phrases: Vec::new(),
        repair: None,
        router: None,
        clock: Arc::new(SystemClock),
    }))
    .router();
    let proxy = serve(app).await;
    let client = reqwest::Client::new();
    let models = client
        .get(format!("{proxy}/v1/models"))
        .header("authorization", "Bearer from-ha")
        .send()
        .await
        .expect("models");
    assert!(models.status().is_success());
    let completion = client
        .post(format!("{proxy}/v1/chat/completions"))
        .header("content-type", "application/json")
        .header("authorization", "Bearer from-ha")
        .body("{\"messages\":[{\"role\":\"user\",\"content\":\"привет\"}]}")
        .send()
        .await
        .expect("completion");
    assert!(completion.status().is_success());
    let calls = personal.0.lock().expect("lock").clone();
    let seen: Vec<(String, String)> = calls
        .iter()
        .map(|(uri, headers, _)| {
            (
                uri.clone(),
                headers["authorization"]
                    .to_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ("/v1/models".to_owned(), "Bearer personal-key".to_owned()),
            (
                "/v1/chat/completions".to_owned(),
                "Bearer personal-key".to_owned()
            ),
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn only_the_deploy_smoke_phrase_is_marked_as_a_probe_upstream() {
    let seen = Seen::default();
    let upstream = upstream_recording(seen.clone()).await;
    let proxy = serve(proxy(&upstream)).await;
    let client = reqwest::Client::new();
    for text in [crate::domain::probe::SMOKE_PHRASE, "привет"] {
        let body = serde_json::json!({
            "messages": [
                { "role": "system", "content": "persona" },
                { "role": "user", "content": text },
            ],
        });
        let response = client
            .post(format!("{proxy}/v1/chat/completions"))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .expect("completion");
        assert!(response.status().is_success());
    }
    let marks: Vec<Option<String>> = seen
        .0
        .lock()
        .expect("lock")
        .iter()
        .map(|(_, headers, _)| {
            headers
                .get(crate::relay::PROBE_HEADER)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(marks, vec![Some("ha-smoke".to_owned()), None]);
}
