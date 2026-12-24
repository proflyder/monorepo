use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::api::{Options, Proxy, SHOULD_RETRY};
use crate::domain::clock::SystemClock;
use crate::domain::instances::RouteTable;
use crate::domain::routing::{SPEECH_AGENTS_DOWN, SPEECH_GATEWAY_UNKNOWN};
use crate::relay::{Targets, Upstream};
use crate::services::{Gateway, HaAccess, ProfileReader, VoiceRouter};

const GATEWAY_TIMEOUT: Duration = Duration::from_millis(600);
const PROFILES: [&str; 2] = ["personal", "work"];

#[derive(Debug, Clone, Copy)]
enum Fault {
    Slow,
    Dropped,
    TruncatedBody,
    BadJson,
    WrongShape,
    Refused,
    ConnectStalled,
    Unavailable,
}

type Hits = Arc<AtomicUsize>;

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{address}")
}

async fn raw_server(hits: Hits, answer: Option<&'static str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut data = Vec::new();
            while !data.ends_with(b"}") {
                if stream.read_buf(&mut data).await.expect("read") == 0 {
                    break;
                }
            }
            hits.fetch_add(1, Ordering::SeqCst);
            match answer {
                Some(answer) => stream.write_all(answer.as_bytes()).await.expect("write"),
                None => tokio::time::sleep(GATEWAY_TIMEOUT * 3).await,
            }
        }
    });
    format!("http://{address}")
}

async fn closed_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    drop(listener);
    format!("http://{address}")
}

async fn stalled_tls() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            open.push(stream);
        }
    });
    format!("https://{address}")
}

async fn faulty_gateway(fault: Fault, hits: Hits) -> String {
    match fault {
        Fault::Slow => raw_server(hits, None).await,
        Fault::Dropped => raw_server(hits, Some("")).await,
        Fault::TruncatedBody => {
            raw_server(
                hits,
                Some("HTTP/1.1 200 OK\r\nContent-Length: 90\r\n\r\n{\"route\":"),
            )
            .await
        }
        Fault::BadJson => {
            raw_server(
                hits,
                Some("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops"),
            )
            .await
        }
        Fault::WrongShape => {
            raw_server(
                hits,
                Some("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"),
            )
            .await
        }
        Fault::Refused => closed_port().await,
        Fault::ConnectStalled => stalled_tls().await,
        Fault::Unavailable => {
            serve(Router::new().fallback(|| async { StatusCode::SERVICE_UNAVAILABLE })).await
        }
    }
}

fn proxy(upstream: &str, router: Option<Arc<VoiceRouter>>) -> Router {
    Arc::new(Proxy::new(Options {
        upstream: Upstream::new(upstream, Duration::from_secs(1)).expect("upstream"),
        targets: Targets::new(),
        reasoning_effort: "low".to_owned(),
        max_body: 1 << 20,
        cancel_phrases: Vec::new(),
        repair: None,
        router,
        clock: Arc::new(SystemClock),
    }))
    .router()
}

async fn say(proxy: &str, stream: bool) -> reqwest::Response {
    say_text(proxy, "turn on the light", stream).await
}

async fn say_text(proxy: &str, text: &str, stream: bool) -> reqwest::Response {
    let body = serde_json::json!({
        "stream": stream,
        "messages": [{"role": "user", "content": text}],
    });
    reqwest::Client::new()
        .post(format!("{proxy}/v1/chat/completions"))
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .expect("send")
}

struct Heard {
    speech: String,
    assistant_calls: usize,
    gateway_calls: usize,
    router: Arc<VoiceRouter>,
}

async fn say_with_fault(profile: &'static str, fault: Fault) -> Heard {
    hear(profile, "turn on the light", fault).await
}

async fn hear(profile: &'static str, text: &str, fault: Fault) -> Heard {
    let assistant_hits = Hits::default();
    let counted = Arc::clone(&assistant_hits);
    let assistant = serve(Router::new().route(
        "/v1/chat/completions",
        post(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            async {
                Json(serde_json::json!({
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}}],
                }))
            }
        }),
    ))
    .await;
    let ha = serve(Router::new().route(
        "/api/states/input_select.voice",
        get(move || async move { Json(serde_json::json!({"state": profile})) }),
    ))
    .await;
    let gateway_hits = Hits::default();
    let gateway = faulty_gateway(fault, Arc::clone(&gateway_hits)).await;
    let token = || Arc::new(|| "token".to_owned());
    let reader = ProfileReader::new(
        Arc::new(HaAccess::new(&ha, Duration::from_secs(2), token())),
        "input_select.voice",
        Duration::from_secs(1),
        Arc::new(SystemClock),
    );
    let router = Arc::new(VoiceRouter::new(
        Arc::new(reader),
        Arc::new(RouteTable::single(&assistant)),
        Arc::new(Gateway::new(&gateway, token(), GATEWAY_TIMEOUT).expect("gateway")),
        None,
    ));
    let proxy = serve(proxy(&assistant, Some(Arc::clone(&router)))).await;
    let response = say_text(&proxy, text, false).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[SHOULD_RETRY], "false");
    let body: serde_json::Value =
        serde_json::from_slice(&response.bytes().await.expect("body")).expect("json");
    Heard {
        speech: body["choices"][0]["message"]["content"]
            .as_str()
            .expect("speech")
            .to_owned(),
        assistant_calls: assistant_hits.load(Ordering::SeqCst),
        gateway_calls: gateway_hits.load(Ordering::SeqCst),
        router,
    }
}

#[tokio::test]
async fn a_phrase_the_gateway_may_have_delivered_never_reaches_the_assistant() {
    for profile in PROFILES {
        for fault in [
            Fault::Slow,
            Fault::Dropped,
            Fault::TruncatedBody,
            Fault::BadJson,
            Fault::WrongShape,
        ] {
            let heard = say_with_fault(profile, fault).await;
            assert_eq!(heard.assistant_calls, 0, "{profile} {fault:?}");
            assert_eq!(heard.gateway_calls, 1, "{profile} {fault:?}");
            assert_eq!(heard.speech, SPEECH_GATEWAY_UNKNOWN, "{profile} {fault:?}");
            assert_eq!(
                heard.router.count_of("gateway_unknown"),
                1,
                "{profile} {fault:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_gateway_that_did_not_act_keeps_the_profile_fallback() {
    for fault in [Fault::Refused, Fault::ConnectStalled, Fault::Unavailable] {
        let personal = say_with_fault("personal", fault).await;
        assert_eq!(personal.assistant_calls, 1, "{fault:?}");
        assert_eq!(personal.speech, "ok", "{fault:?}");
        assert_eq!(personal.router.count_of("gateway_down_forward"), 1);

        let work = say_with_fault("work", fault).await;
        assert_eq!(work.assistant_calls, 0, "{fault:?}");
        assert_eq!(work.speech, SPEECH_AGENTS_DOWN, "{fault:?}");
        assert_eq!(work.router.count_of("gateway_down"), 1);
    }
}

#[tokio::test]
async fn the_client_may_repeat_a_phrase_only_when_the_assistant_was_never_reached() {
    let dropped = raw_server(Hits::default(), Some("")).await;
    let failed = serve(Router::new().fallback(|| async { StatusCode::BAD_GATEWAY })).await;
    let refused = closed_port().await;
    for (upstream, status, retry) in [
        (dropped, StatusCode::SERVICE_UNAVAILABLE, "false"),
        (failed, StatusCode::BAD_GATEWAY, "false"),
        (refused, StatusCode::SERVICE_UNAVAILABLE, "true"),
    ] {
        let proxy = serve(proxy(&upstream, None)).await;
        for stream in [false, true] {
            let response = say(&proxy, stream).await;
            assert_eq!(response.status(), status, "stream={stream}");
            assert_eq!(response.headers()[SHOULD_RETRY], retry, "stream={stream}");
        }
    }
}

#[tokio::test]
async fn the_deploy_smoke_phrase_never_reaches_the_gateway() {
    let heard = hear(
        "personal",
        crate::domain::probe::SMOKE_PHRASE,
        Fault::WrongShape,
    )
    .await;
    assert_eq!(heard.speech, "ok");
    assert_eq!(heard.assistant_calls, 1);
    assert_eq!(heard.gateway_calls, 0);
}
