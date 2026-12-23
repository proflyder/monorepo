use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tower::ServiceExt as _;

use super::media::{self, MediaStore, Pcm};
use super::model::{ErrorKey, SendRequest, Status};
use super::store::{Store, Update};
use super::stt::{self, SpeechToText};
use super::turn::{BoxFuture, ChatPush, Turn, TurnApi, TurnEvent};
use super::{Chat, Event, Options};

const NOW: i64 = 1_795_129_665_000;
const DEFAULT_SESSION: &str = "home-app";

#[derive(Default)]
struct ScriptedTurns {
    scripts: Mutex<Vec<Vec<TurnEvent>>>,
    seen: Mutex<Vec<Value>>,
    sessions: Mutex<Vec<String>>,
    calls: Mutex<Vec<String>>,
    title: Mutex<Option<String>>,
}

impl ScriptedTurns {
    fn with(scripts: Vec<Vec<TurnEvent>>) -> Arc<Self> {
        Arc::new(Self {
            scripts: Mutex::new(scripts.into_iter().rev().collect()),
            ..Self::default()
        })
    }
}

impl TurnApi for ScriptedTurns {
    fn run<'a>(&'a self, turn: Turn<'a>, sink: mpsc::Sender<TurnEvent>) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.sessions
                .lock()
                .expect("sessions")
                .push(turn.session.to_owned());
            self.seen.lock().expect("seen").push(turn.message);
            let script = self
                .scripts
                .lock()
                .expect("scripts")
                .pop()
                .unwrap_or_default();
            for event in script {
                if event == TurnEvent::Delta(HANG.to_owned()) {
                    std::future::pending::<()>().await;
                }
                let _sent = sink.send(event).await;
            }
        })
    }

    fn title<'a>(&'a self, _session: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move { self.title.lock().expect("title").clone() })
    }

    fn patch<'a>(&'a self, session: &'a str, fields: Value) -> BoxFuture<'a, Result<(), ErrorKey>> {
        Box::pin(async move {
            self.calls
                .lock()
                .expect("calls")
                .push(format!("patch {session} {fields}"));
            Ok(())
        })
    }

    fn delete<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<(), ErrorKey>> {
        Box::pin(async move {
            self.calls
                .lock()
                .expect("calls")
                .push(format!("delete {session}"));
            Ok(())
        })
    }
}

const HANG: &str = "\u{0}hang";

fn sequential_ids() -> super::NewId {
    let counter = Arc::new(AtomicUsize::new(0));
    Arc::new(move || format!("m_{:04}", counter.fetch_add(1, Ordering::SeqCst) + 1))
}

struct FixedStt(&'static str);

impl SpeechToText for FixedStt {
    fn transcribe<'a>(&'a self, pcm: &'a Pcm) -> BoxFuture<'a, Result<String, String>> {
        let text = if pcm.samples.is_empty() {
            String::new()
        } else {
            self.0.to_owned()
        };
        Box::pin(async move { Ok(text) })
    }
}

fn media_dir() -> (tempfile::TempDir, Arc<MediaStore>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let media = Arc::new(MediaStore::open(dir.path()).expect("media"));
    (dir, media)
}

fn chat_with(store: Arc<Store>, turns: Arc<ScriptedTurns>) -> Arc<Chat> {
    chat_with_media(store, turns, None)
}

fn chat_with_media(
    store: Arc<Store>,
    turns: Arc<ScriptedTurns>,
    media: Option<Arc<MediaStore>>,
) -> Arc<Chat> {
    Chat::start(Options {
        default_session: DEFAULT_SESSION.to_owned(),
        store,
        turns,
        media,
        stt: Some(Arc::new(FixedStt("включи свет в гостиной"))),
        push: None,
        notify: super::Notify::default(),
        speaker: None,
        alerts: None,
        now: Arc::new(|| NOW),
        new_id: sequential_ids(),
    })
    .expect("chat")
}

fn request(client_id: &str, text: &str, reply_to: Option<&str>) -> SendRequest {
    SendRequest {
        client_id: client_id.to_owned(),
        session_id: None,
        text: text.to_owned(),
        reply_to: reply_to.map(str::to_owned),
        attachments: Vec::new(),
    }
}

async fn settled(chat: &Chat, id: &str) -> super::model::Message {
    for _ in 0..200 {
        if let Some(message) = chat.store.get(id).expect("get")
            && matches!(message.status, Status::Done | Status::Failed)
        {
            return message;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("message {id} never settled");
}

fn golden(name: &str, body: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/testdata/contract")
        .join(format!("{name}.json"));
    let rendered = format!("{}\n", serde_json::to_string_pretty(body).expect("json"));
    if std::env::var_os("UPDATE_CHAT_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
        std::fs::write(&path, &rendered).expect("write golden");
    }
    let expected = match name {
        "send" => include_str!("testdata/contract/send.json"),
        "page" => include_str!("testdata/contract/page.json"),
        "events" => include_str!("testdata/contract/events.json"),
        "voice" => include_str!("testdata/contract/voice.json"),
        "attachment" => include_str!("testdata/contract/attachment.json"),
        "alert" => include_str!("testdata/contract/alert.json"),
        _ => include_str!("testdata/contract/error.json"),
    };
    assert_eq!(rendered, expected, "{name}");
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_turn_streams_and_matches_the_app_contract() {
    let turns = ScriptedTurns::with(vec![
        vec![
            TurnEvent::Delta("Свет ".to_owned()),
            TurnEvent::Delta("включён.".to_owned()),
            TurnEvent::Completed("Свет **включён**.".to_owned()),
        ],
        vec![TurnEvent::Completed("Да, в гостиной.".to_owned())],
    ]);
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        Arc::clone(&turns),
    );
    let mut events = chat.subscribe();
    let app: Router = super::router(Arc::clone(&chat));

    let (status, sent) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-1", "text": " Включи свет "})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    golden("send", &sent);
    let first = settled(&chat, "m_0002").await;
    assert_eq!(first.text, "Свет **включён**.");

    let (_, again) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-1", "text": "Включи свет"})),
    )
    .await;
    assert_eq!(again["message"]["id"], "m_0001");

    let (status, second) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-2", "text": "Где?", "replyTo": "m_0002"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    settled(&chat, second["reply"]["id"].as_str().expect("reply id")).await;
    assert_eq!(
        turns.seen.lock().expect("seen").clone(),
        vec![
            json!("Включи свет"),
            json!("[Ответ на сообщение (assistant): «Свет **включён**.»]\nГде?")
        ]
    );

    let (_, page) = call(&app, "GET", "/v1/chat/messages?limit=3", None).await;
    golden("page", &page);
    let (_, older) = call(&app, "GET", "/v1/chat/messages?before=2&limit=3", None).await;
    assert_eq!(older["messages"].as_array().expect("messages").len(), 1);
    assert_eq!(older["hasMore"], false);

    let mut recorded = Vec::new();
    while let Ok(event) = events.try_recv() {
        recorded.push(match event {
            Event::Message(message) => json!({"event": "message", "data": message}),
            Event::Delta(delta) => json!({"event": "delta", "data": delta}),
            other => json!({"event": "other", "data": other.session_id()}),
        });
    }
    golden(
        "events",
        &Value::Array(recorded.into_iter().take(6).collect()),
    );
}

#[tokio::test]
async fn invalid_requests_answer_with_resource_keys() {
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![]),
    );
    let app: Router = super::router(chat);
    let (status, body) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-1", "text": "   "})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    golden("error", &body);
    let (status, body) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c 1", "text": "hi"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "chat_client_id_invalid");
    let (status, body) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-2", "text": "hi", "replyTo": "m_9999"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "chat_reply_not_found");
    let long = "я".repeat(super::model::MAX_TEXT_CHARS + 1);
    let (status, body) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-3", "text": long})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "chat_text_too_long");
}

#[tokio::test]
async fn a_failed_reply_keeps_partial_text_and_can_be_retried() {
    let turns = ScriptedTurns::with(vec![
        vec![
            TurnEvent::Delta("Начал".to_owned()),
            TurnEvent::Failed(ErrorKey::ChatUpstreamFailed),
        ],
        vec![TurnEvent::Completed("Готово.".to_owned())],
    ]);
    let chat = chat_with(Arc::new(Store::in_memory().expect("store")), turns);
    let app: Router = super::router(Arc::clone(&chat));
    chat.send(&request("c-1", "Проверь", None)).expect("send");
    let failed = settled(&chat, "m_0002").await;
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.text, "Начал");
    assert_eq!(failed.error, Some(ErrorKey::ChatUpstreamFailed));

    let (status, body) = call(&app, "POST", "/v1/chat/messages/m_0001/retry", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "chat_not_retryable");
    let (status, body) = call(&app, "POST", "/v1/chat/messages/m_0002/retry", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "pending");
    let done = settled(&chat, "m_0002").await;
    assert_eq!(done.text, "Готово.");
    assert_eq!(done.error, None);
}

#[tokio::test]
async fn a_restart_fails_interrupted_turns_and_resumes_pending_ones() {
    let store = Arc::new(Store::in_memory().expect("store"));
    store.adopt_legacy(DEFAULT_SESSION, NOW).expect("legacy");
    let ids = sequential_ids();
    for client in ["c-1", "c-2"] {
        store
            .insert_turn(&super::store::NewTurn {
                session_id: DEFAULT_SESSION,
                client_id: client,
                text: "hi",
                kind: super::model::Kind::Text,
                attachments: &[],
                reply_to: None,
                user_id: ids(),
                reply_id: ids(),
                now: NOW,
            })
            .expect("insert");
    }
    store
        .update(
            "m_0002",
            &Update {
                text: Some("пол"),
                status: Status::Streaming,
                error: None,
                now: NOW,
            },
        )
        .expect("update");
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Completed("ok".to_owned())]]);
    let chat = Chat::start(Options {
        default_session: DEFAULT_SESSION.to_owned(),
        store: Arc::clone(&store),
        turns,
        media: None,
        stt: None,
        push: None,
        notify: super::Notify::default(),
        speaker: None,
        alerts: None,
        now: Arc::new(|| NOW),
        new_id: Arc::new(|| "m_x".to_owned()),
    })
    .expect("chat");
    let interrupted = store.get("m_0002").expect("get").expect("message");
    assert_eq!(interrupted.status, Status::Failed);
    assert_eq!(interrupted.error, Some(ErrorKey::ChatInterrupted));
    assert_eq!(interrupted.text, "пол");
    assert_eq!(settled(&chat, "m_0004").await.text, "ok");
}

#[tokio::test]
async fn the_event_stream_replays_changes_after_the_cursor() {
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Completed("ok".to_owned())]]);
    let chat = chat_with(Arc::new(Store::in_memory().expect("store")), turns);
    chat.send(&request("c-1", "hi", None)).expect("send");
    settled(&chat, "m_0002").await;
    let all = chat.snapshot(0).expect("snapshot");
    let cursor = all.first().expect("first").version;
    let later = chat.snapshot(cursor).expect("later");
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].id, "m_0002");
    assert_eq!(later[0].status, Status::Done);

    let app: Router = super::router(Arc::clone(&chat));
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/v1/chat/events?after={cursor}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"].to_str().expect("type"),
        "text/event-stream"
    );
    let mut body = response.into_body();
    let frame = body.frame().await.expect("frame").expect("data");
    let text = String::from_utf8(frame.into_data().expect("bytes").to_vec()).expect("utf8");
    assert!(text.starts_with("event: message\n"), "{text}");
    assert!(text.contains("\"id\":\"m_0002\""), "{text}");
}

async fn upload(app: &Router, mime: &str, name: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(format!("/v1/chat/attachments?name={name}"))
        .header("content-type", mime)
        .body(Body::from(bytes))
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn second_of_speech() -> Vec<u8> {
    media::wav(
        &vec![1_u8; usize::try_from(media::VOICE_RATE).expect("rate") * 2],
        media::VOICE_RATE,
    )
}

#[tokio::test]
async fn a_voice_message_is_transcribed_by_stt_and_sent_as_text() {
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Completed("Включил.".to_owned())]]);
    let (_dir, media) = media_dir();
    let chat = chat_with_media(
        Arc::new(Store::in_memory().expect("store")),
        Arc::clone(&turns),
        Some(media),
    );
    let app: Router = super::router(Arc::clone(&chat));
    let (status, attachment) = upload(&app, "audio/wav", "voice.wav", second_of_speech()).await;
    assert_eq!(status, StatusCode::OK);
    golden("attachment", &attachment);
    let (status, sent) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "v-1", "attachments": [attachment["id"]]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    settled(&chat, sent["reply"]["id"].as_str().expect("reply")).await;
    assert_eq!(
        turns.seen.lock().expect("seen").clone(),
        vec![json!("[Голосовое сообщение]: включи свет в гостиной\n")]
    );
    let voice = chat
        .store
        .get(sent["message"]["id"].as_str().expect("id"))
        .expect("get")
        .expect("message");
    golden("voice", &serde_json::to_value(&voice).expect("json"));

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/v1/chat/attachments/{}",
                    attachment["id"].as_str().expect("id")
                ))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.headers()["content-type"], "audio/wav");
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    assert_eq!(bytes.to_vec(), second_of_speech());
}

#[tokio::test]
async fn an_image_goes_to_the_assistant_as_a_vision_part_with_its_caption() {
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Completed("Это плата.".to_owned())]]);
    let (_dir, media) = media_dir();
    let chat = chat_with_media(
        Arc::new(Store::in_memory().expect("store")),
        Arc::clone(&turns),
        Some(media),
    );
    let app: Router = super::router(Arc::clone(&chat));
    let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];
    let (_, attachment) = upload(&app, "image/jpeg", "photo.jpg", jpeg).await;
    let (_, sent) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "i-1", "text": "Что это?", "attachments": [attachment["id"]]})),
    )
    .await;
    assert_eq!(sent["message"]["kind"], "image");
    settled(&chat, sent["reply"]["id"].as_str().expect("reply")).await;
    let seen = turns.seen.lock().expect("seen").clone();
    assert_eq!(seen[0][0], json!({"type": "text", "text": "Что это?"}));
    assert_eq!(
        seen[0][1]["image_url"]["url"],
        "data:image/jpeg;base64,/9j/4AECAw=="
    );
}

#[tokio::test]
async fn uploads_are_validated() {
    let (_dir, media) = media_dir();
    let chat = chat_with_media(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![]),
        Some(media),
    );
    let app: Router = super::router(chat);
    let (status, body) = upload(&app, "application/zip", "a.zip", vec![1, 2, 3]).await;
    assert_eq!(
        (status, body["code"].clone()),
        (
            StatusCode::BAD_REQUEST,
            json!("chat_attachment_unsupported")
        )
    );
    let stereo = {
        let mut wav = media::wav(&[0, 0, 0, 0], media::VOICE_RATE);
        wav[22] = 2;
        wav
    };
    let (_, body) = upload(&app, "audio/wav", "v.wav", stereo).await;
    assert_eq!(body["code"], "chat_voice_format");
    let (_, body) = upload(&app, "text/plain", "notes.txt", "лог".as_bytes().to_vec()).await;
    assert_eq!(body["kind"], "file");
    let (status, body) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "x-1", "attachments": ["f_missing"]})),
    )
    .await;
    assert_eq!(
        (status, body["code"].clone()),
        (StatusCode::NOT_FOUND, json!("chat_attachment_not_found"))
    );
}

#[tokio::test]
async fn the_wyoming_client_streams_audio_and_reads_the_transcript() {
    use tokio::io::BufReader;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address").to_string();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let (read, mut write) = socket.into_split();
        let mut reader = BufReader::new(read);
        let mut kinds = Vec::new();
        loop {
            let (kind, _) = stt::read_event(&mut reader).await.expect("event");
            kinds.push(kind.clone());
            if kind == "audio-stop" {
                break;
            }
        }
        stt::write_event(&mut write, "transcript", &json!({"text": " привет "}), &[])
            .await
            .expect("reply");
        kinds
    });
    let client = stt::Wyoming::new(
        vec!["127.0.0.1:1".to_owned(), address],
        Duration::from_secs(5),
    );
    let pcm = Pcm {
        samples: vec![0; stt::CHUNK_BYTES * 2 + 10],
        rate: media::VOICE_RATE,
    };
    assert_eq!(client.transcribe(&pcm).await.expect("transcript"), "привет");
    assert_eq!(
        server.await.expect("server"),
        vec![
            "transcribe",
            "audio-start",
            "audio-chunk",
            "audio-chunk",
            "audio-chunk",
            "audio-stop"
        ]
    );
}

type SentPush = (String, String, String, Option<String>);

#[derive(Default)]
struct RecordingPush {
    sent: Mutex<Vec<SentPush>>,
}

impl ChatPush for RecordingPush {
    fn notify_module<'a>(
        &'a self,
        module: home_app_auth::Module,
        title: &'a str,
        body: &'a str,
        deep_link: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), String>> {
        self.sent.lock().expect("sent").push((
            module.id().to_owned(),
            title.to_owned(),
            body.to_owned(),
            deep_link.map(str::to_owned),
        ));
        Box::pin(async { Ok(()) })
    }
}

fn alerting_chat(turns: Arc<ScriptedTurns>, push: Arc<RecordingPush>) -> Arc<Chat> {
    Chat::start(Options {
        default_session: DEFAULT_SESSION.to_owned(),
        store: Arc::new(Store::in_memory().expect("store")),
        turns,
        media: None,
        stt: None,
        push: Some(push),
        notify: super::Notify {
            zone: jiff::tz::TimeZone::get("Asia/Almaty").expect("zone"),
            ..super::Notify::default()
        },
        speaker: None,
        alerts: None,
        now: Arc::new(|| NOW),
        new_id: sequential_ids(),
    })
    .expect("chat")
}

fn webhook(status: &str) -> Value {
    json!({
        "status": status,
        "alerts": [{
            "status": status,
            "labels": {"alertname": "KubePodCrashLooping", "severity": "critical", "namespace": "home-assistant", "pod": "scheduler-7d9"},
            "annotations": {"summary": "scheduler перезапускается", "runbook_url": "https://runbooks.example.com/crash"},
            "startsAt": "2026-11-20T08:00:00Z",
            "endsAt": if status == "resolved" { "2026-11-20T08:30:00Z" } else { "0001-01-01T00:00:00Z" },
            "fingerprint": "a1b2c3d4e5f60718"
        }]
    })
}

async fn settle_tasks() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn alerts_become_cards_that_resolve_in_place_and_push_once() {
    let push = Arc::new(RecordingPush::default());
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Completed(
        "Разбираюсь: OOMKilled.".to_owned(),
    )]]);
    let chat = alerting_chat(Arc::clone(&turns), Arc::clone(&push));
    let alerts: Router = super::alerts_router(Arc::clone(&chat));
    let (status, body) = call(&alerts, "POST", "/v1/chat/alerts", Some(webhook("firing"))).await;
    assert_eq!(
        (status, body["accepted"].clone()),
        (StatusCode::OK, json!(1))
    );
    let (_, again) = call(&alerts, "POST", "/v1/chat/alerts", Some(webhook("firing"))).await;
    assert_eq!(again["accepted"], 1);
    let (_, _) = call(
        &alerts,
        "POST",
        "/v1/chat/alerts",
        Some(webhook("resolved")),
    )
    .await;
    let card = chat.store.get("m_0001").expect("get").expect("alert");
    golden("alert", &serde_json::to_value(&card).expect("json"));
    assert_eq!(chat.page(None, None).expect("page").messages.len(), 1);
    assert_eq!(
        chat.page_for(None, None, Some(1), false)
            .expect("page without alerts")
            .messages
            .len(),
        0
    );
    assert_eq!(
        chat.page_for(None, None, Some(1), true)
            .expect("page with alerts")
            .messages
            .len(),
        1
    );

    let app: Router = super::router(Arc::clone(&chat));
    let (_, sent) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "r-1", "text": "Что случилось?", "replyTo": "m_0001"})),
    )
    .await;
    settled(&chat, sent["reply"]["id"].as_str().expect("reply")).await;
    let prompt = turns.seen.lock().expect("seen")[0]
        .as_str()
        .expect("text")
        .to_owned();
    assert!(prompt.contains("🔎 a1b2c3d4e5f6"), "{prompt}");
    assert!(prompt.ends_with("Что случилось?"), "{prompt}");

    settle_tasks().await;
    let pushes = push.sent.lock().expect("sent").clone();
    assert_eq!(
        pushes,
        vec![
            (
                "alerts".to_owned(),
                "🔴 KubePodCrashLooping".to_owned(),
                "scheduler перезапускается".to_owned(),
                Some("home://chat/session/home-app/message/m_0001".to_owned())
            ),
            (
                "chat".to_owned(),
                "Рикардо".to_owned(),
                "Разбираюсь: OOMKilled.".to_owned(),
                Some(format!(
                    "home://chat/session/home-app/message/{}",
                    sent["reply"]["id"].as_str().expect("id")
                ))
            ),
        ]
    );
}

#[tokio::test]
async fn an_invalid_webhook_is_rejected() {
    let chat = alerting_chat(
        ScriptedTurns::with(vec![]),
        Arc::new(RecordingPush::default()),
    );
    let alerts: Router = super::alerts_router(chat);
    let (status, body) = call(
        &alerts,
        "POST",
        "/v1/chat/alerts",
        Some(json!({"alerts": "nope"})),
    )
    .await;
    assert_eq!(
        (status, body["code"].clone()),
        (StatusCode::BAD_REQUEST, json!("chat_alert_invalid"))
    );
}

#[tokio::test]
async fn sessions_are_listed_newest_first_with_previews_and_route_turns() {
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Completed("Готово.".to_owned())]]);
    let clock = Arc::new(std::sync::atomic::AtomicI64::new(NOW));
    let tick = Arc::clone(&clock);
    let chat = Chat::start(Options {
        default_session: DEFAULT_SESSION.to_owned(),
        store: Arc::new(Store::in_memory().expect("store")),
        turns: Arc::clone(&turns) as Arc<dyn TurnApi>,
        media: None,
        stt: None,
        push: None,
        notify: super::Notify::default(),
        speaker: None,
        alerts: None,
        now: Arc::new(move || tick.fetch_add(1000, Ordering::SeqCst)),
        new_id: sequential_ids(),
    })
    .expect("chat");
    let app: Router = super::router(Arc::clone(&chat));

    let (status, created) = call(
        &app,
        "POST",
        "/v1/chat/sessions",
        Some(json!({"title": " Шопинг "})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["title"], "Шопинг");
    let id = created["id"].as_str().expect("id").to_owned();
    assert!(id.starts_with(super::APP_SESSION_PREFIX), "{id}");

    let (status, sent) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-1", "sessionId": id, "text": "Купи молоко"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sent["message"]["sessionId"], id.as_str());
    settled(&chat, sent["reply"]["id"].as_str().expect("reply")).await;
    assert_eq!(
        turns.sessions.lock().expect("sessions").clone(),
        vec![id.clone()]
    );

    let (_, list) = call(&app, "GET", "/v1/chat/sessions", None).await;
    let sessions = list["sessions"].as_array().expect("sessions");
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0]["id"], id.as_str());
    assert_eq!(sessions[0]["preview"]["text"], "Готово.");
    assert_eq!(sessions[0]["preview"]["role"], "assistant");
    assert_eq!(sessions[1]["id"], DEFAULT_SESSION);
    assert!(sessions[1].get("title").is_none());

    let (_, own) = call(
        &app,
        "GET",
        &format!("/v1/chat/messages?session={id}"),
        None,
    )
    .await;
    assert_eq!(own["messages"].as_array().expect("messages").len(), 2);
    let (_, legacy) = call(&app, "GET", "/v1/chat/messages", None).await;
    assert_eq!(legacy["messages"].as_array().expect("messages").len(), 0);
    let (status, missing) = call(&app, "GET", "/v1/chat/messages?session=s_missing", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["code"], "chat_session_not_found");
    let (status, _) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-2", "sessionId": "s_missing", "text": "?"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn sessions_can_be_renamed_pinned_archived_and_deleted() {
    let turns = ScriptedTurns::with(Vec::new());
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        Arc::clone(&turns),
    );
    let app: Router = super::router(Arc::clone(&chat));
    let (_, created) = call(&app, "POST", "/v1/chat/sessions", None).await;
    let id = created["id"].as_str().expect("id").to_owned();
    assert!(created.get("title").is_none());
    let path = format!("/v1/chat/sessions/{id}");

    let (status, renamed) = call(&app, "PATCH", &path, Some(json!({"title": "Отпуск"}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["title"], "Отпуск");
    let (status, invalid) = call(&app, "PATCH", &path, Some(json!({"title": "  "}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid["code"], "chat_title_invalid");

    let (_, pinned) = call(&app, "PATCH", &path, Some(json!({"pinned": true}))).await;
    assert_eq!(pinned["pinned"], true);
    let (_, list) = call(&app, "GET", "/v1/chat/sessions", None).await;
    assert_eq!(list["sessions"][0]["id"], id.as_str());

    call(&app, "PATCH", &path, Some(json!({"archived": true}))).await;
    let (_, active) = call(&app, "GET", "/v1/chat/sessions", None).await;
    assert!(
        active["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|s| s["id"] != id.as_str())
    );
    let (_, archived) = call(&app, "GET", "/v1/chat/sessions?archived=true", None).await;
    assert_eq!(archived["sessions"][0]["id"], id.as_str());

    let (status, _) = call(&app, "DELETE", &path, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, "DELETE", &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    settle_tasks().await;
    assert_eq!(
        turns.calls.lock().expect("calls").clone(),
        vec![
            format!("patch {id} {{\"title\":\"Отпуск\"}}"),
            format!("delete {id}")
        ]
    );
}

#[tokio::test]
async fn a_streaming_reply_can_be_stopped_and_retried() {
    let turns = ScriptedTurns::with(vec![
        vec![
            TurnEvent::Delta("Начинаю".to_owned()),
            TurnEvent::Delta(HANG.to_owned()),
        ],
        vec![TurnEvent::Completed("Заново.".to_owned())],
    ]);
    let chat = chat_with(Arc::new(Store::in_memory().expect("store")), turns);
    let app: Router = super::router(Arc::clone(&chat));
    let (_, sent) = call(
        &app,
        "POST",
        "/v1/chat/messages",
        Some(json!({"clientId": "c-1", "text": "Расскажи длинно"})),
    )
    .await;
    let reply = sent["reply"]["id"].as_str().expect("reply").to_owned();
    for _ in 0..200 {
        if chat.live_text(&reply).as_deref() == Some("Начинаю") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (status, _) = call(
        &app,
        "POST",
        &format!("/v1/chat/messages/{reply}/stop"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stopped = settled(&chat, &reply).await;
    assert_eq!(stopped.status, Status::Failed);
    assert_eq!(stopped.error, Some(ErrorKey::ChatStopped));
    assert_eq!(stopped.text, "Начинаю");
    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/chat/messages/{reply}/stop"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "chat_not_stoppable");

    call(
        &app,
        "POST",
        &format!("/v1/chat/messages/{reply}/retry"),
        None,
    )
    .await;
    assert_eq!(settled(&chat, &reply).await.text, "Заново.");
}

#[tokio::test]
async fn tool_activity_and_titles_reach_the_session_stream() {
    let turns = ScriptedTurns::with(vec![
        vec![
            TurnEvent::Tool {
                name: "ha_call".to_owned(),
                done: false,
            },
            TurnEvent::Tool {
                name: "ha_call".to_owned(),
                done: true,
            },
            TurnEvent::Completed("Включил.".to_owned()),
        ],
        vec![TurnEvent::Completed("Куплю.".to_owned())],
    ]);
    *turns.title.lock().expect("title") = Some("Свет в гостиной".to_owned());
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        Arc::clone(&turns),
    );
    let created = chat
        .create_session(&super::model::CreateSession::default())
        .expect("session");
    let mut events = chat.subscribe();
    let sent = chat
        .send(&SendRequest {
            session_id: Some(created.id.clone()),
            ..request("c-1", "Включи свет\nв гостиной", None)
        })
        .expect("send");
    settled(&chat, &sent.reply.id).await;
    settle_tasks().await;
    let mut tools = Vec::new();
    let mut titles = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            Event::Tool(tool) => tools.push((tool.session_id, tool.name, tool.done)),
            Event::Session(session) => titles.push(session.title),
            _ => {}
        }
    }
    assert_eq!(
        tools,
        vec![
            (created.id.clone(), "ha_call".to_owned(), false),
            (created.id.clone(), "ha_call".to_owned(), true)
        ]
    );
    assert_eq!(titles, vec![Some("Свет в гостиной".to_owned())]);

    *turns.title.lock().expect("title") = None;
    let second = chat
        .create_session(&super::model::CreateSession::default())
        .expect("session");
    let reply = chat
        .send(&SendRequest {
            session_id: Some(second.id.clone()),
            ..request(
                "c-2",
                "  \nКупи хлеба и молока, пожалуйста, до вечера сегодня",
                None,
            )
        })
        .expect("send")
        .reply;
    settled(&chat, &reply.id).await;
    settle_tasks().await;
    let titled = chat
        .store
        .session(&second.id)
        .expect("store")
        .expect("session");
    assert_eq!(
        titled.title.as_deref(),
        Some("Купи хлеба и молока, пожалуйста, до вече…")
    );
}

#[tokio::test]
async fn the_event_stream_can_follow_one_session() {
    let filter = super::Filter {
        alerts: true,
        session: Some("s_1".to_owned()),
    };
    let delta = |session: &str| {
        Event::Delta(super::model::Delta {
            id: "m_1".to_owned(),
            session_id: session.to_owned(),
            offset: 0,
            text: "x".to_owned(),
        })
    };
    assert!(filter.admits(&delta("s_1")));
    assert!(!filter.admits(&delta("s_2")));
    assert!(
        super::Filter {
            alerts: true,
            session: None
        }
        .admits(&delta("s_2"))
    );
}

#[tokio::test]
async fn a_legacy_transcript_becomes_the_default_session() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("chat.db");
    {
        let legacy = rusqlite::Connection::open(&path).expect("open");
        legacy
            .execute_batch(
                "CREATE TABLE chat_messages (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, \
                 version INTEGER NOT NULL, client_id TEXT UNIQUE, role TEXT NOT NULL, kind TEXT NOT NULL, \
                 text TEXT NOT NULL, reply_to TEXT, request_id TEXT, status TEXT NOT NULL, error TEXT, \
                 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL); \
                 INSERT INTO chat_messages (id, version, role, kind, text, status, created_at, updated_at) \
                 VALUES ('m_old', 1, 'user', 'text', 'Старый вопрос', 'done', 1, 1);",
            )
            .expect("legacy schema");
    }
    let chat = chat_with(
        Arc::new(Store::open(&path).expect("store")),
        ScriptedTurns::with(Vec::new()),
    );
    let page = chat.page(None, None).expect("page");
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].session_id, DEFAULT_SESSION);
    let sessions = chat.sessions(false).expect("sessions").sessions;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, DEFAULT_SESSION);
    assert_eq!(
        sessions[0].preview.as_ref().map(|p| p.text.as_str()),
        Some("Старый вопрос")
    );
}

fn chat_with_speaker(store: Arc<Store>, turns: Arc<dyn TurnApi>) -> Arc<Chat> {
    chat_with_system(store, turns, None)
}

fn chat_with_system(
    store: Arc<Store>,
    turns: Arc<dyn TurnApi>,
    alerts: Option<super::SystemSession>,
) -> Arc<Chat> {
    Chat::start(Options {
        default_session: DEFAULT_SESSION.to_owned(),
        store,
        turns,
        media: None,
        stt: None,
        push: None,
        notify: super::Notify::default(),
        speaker: Some(super::SystemSession {
            id: "speaker".to_owned(),
            title: "Колонка".to_owned(),
        }),
        alerts,
        now: Arc::new(|| NOW),
        new_id: sequential_ids(),
    })
    .expect("chat")
}

fn in_session(client_id: &str, session: &str, text: &str) -> SendRequest {
    SendRequest {
        session_id: Some(session.to_owned()),
        ..request(client_id, text, None)
    }
}

#[tokio::test]
async fn the_speaker_session_is_pinned_first_and_cannot_be_removed() {
    let store = Arc::new(Store::in_memory().expect("store"));
    store
        .create_session("app_late", Some("Свежий"), NOW + 10_000)
        .expect("session");
    let chat = chat_with_speaker(Arc::clone(&store), ScriptedTurns::with(Vec::new()));
    let sessions = chat.sessions(false).expect("sessions").sessions;
    assert_eq!(sessions[0].id, "speaker");
    assert_eq!(sessions[0].title.as_deref(), Some("Колонка"));
    assert_eq!(sessions[0].kind, Some(super::model::SessionKind::Speaker));
    assert!(sessions[0].pinned);
    assert_eq!(
        chat.delete_session("speaker"),
        Err(ErrorKey::ChatSessionProtected)
    );
    let archive = super::model::SessionPatch {
        archived: Some(true),
        ..super::model::SessionPatch::default()
    };
    assert_eq!(
        chat.patch_session("speaker", &archive).map(|_| ()),
        Err(ErrorKey::ChatSessionProtected)
    );
    let restarted = chat_with_speaker(store, ScriptedTurns::with(Vec::new()));
    assert_eq!(
        restarted
            .sessions(false)
            .expect("sessions")
            .sessions
            .iter()
            .filter(|session| session.id == "speaker")
            .count(),
        1
    );
}

#[tokio::test]
async fn conversations_move_between_stores_without_losses() {
    let source = Arc::new(Store::in_memory().expect("source"));
    let old = chat_with(
        Arc::clone(&source),
        ScriptedTurns::with(vec![vec![TurnEvent::Completed("Готово.".to_owned())]]),
    );
    let sent = old.send(&request("c1", "Привет", None)).expect("send");
    settled(&old, &sent.reply.id).await;
    let conversations: Vec<super::store::ArchivedConversation> = source
        .export_sessions()
        .expect("sessions")
        .into_iter()
        .map(|session| super::store::ArchivedConversation {
            messages: source.export_messages(&session.id).expect("messages"),
            session,
        })
        .collect();
    let target = Arc::new(Store::in_memory().expect("target"));
    let new = chat_with_speaker(Arc::clone(&target), ScriptedTurns::with(Vec::new()));
    let imported: usize = conversations
        .iter()
        .map(|conversation| new.import(conversation).expect("import"))
        .sum();
    assert_eq!(imported, 2);
    let again: usize = conversations
        .iter()
        .map(|conversation| new.import(conversation).expect("import"))
        .sum();
    assert_eq!(again, 0);
    let page = new
        .page_for(Some(DEFAULT_SESSION), None, None, true)
        .expect("page");
    let texts: Vec<_> = page.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, vec!["Привет", "Готово."]);
    assert_eq!(page.messages[0].client_id.as_deref(), Some("c1"));
    let replay = new.send(&request("c1", "Привет", None)).expect("replay");
    assert_eq!(replay.reply.id, sent.reply.id);
}

#[tokio::test]
async fn an_unfinished_reply_is_imported_as_interrupted() {
    let source = Arc::new(Store::in_memory().expect("source"));
    let old = chat_with(
        Arc::clone(&source),
        ScriptedTurns::with(vec![vec![TurnEvent::Delta(HANG.to_owned())]]),
    );
    let sent = old.send(&request("c1", "Привет", None)).expect("send");
    tokio::time::sleep(Duration::from_millis(20)).await;
    let session = source.export_sessions().expect("sessions").remove(0);
    let conversation = super::store::ArchivedConversation {
        messages: source.export_messages(&session.id).expect("messages"),
        session,
    };
    let target = Arc::new(Store::in_memory().expect("target"));
    let new = chat_with_speaker(Arc::clone(&target), ScriptedTurns::with(Vec::new()));
    new.import(&conversation).expect("import");
    let reply = target.get(&sent.reply.id).expect("get").expect("reply");
    assert_eq!(
        (reply.status, reply.error),
        (Status::Failed, Some(ErrorKey::ChatInterrupted))
    );
}

#[derive(Default)]
struct GatedTurns {
    gate: tokio::sync::Notify,
    order: Mutex<Vec<String>>,
}

impl TurnApi for GatedTurns {
    fn run<'a>(&'a self, turn: Turn<'a>, sink: mpsc::Sender<TurnEvent>) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let text = turn.message.as_str().unwrap_or_default().to_owned();
            if text == "долгий" {
                self.gate.notified().await;
            }
            self.order.lock().expect("order").push(text.clone());
            let _sent = sink
                .send(TurnEvent::Completed(format!("ответ: {text}")))
                .await;
        })
    }

    fn title<'a>(&'a self, _session: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    fn patch<'a>(
        &'a self,
        _session: &'a str,
        _fields: Value,
    ) -> BoxFuture<'a, Result<(), ErrorKey>> {
        Box::pin(async { Ok(()) })
    }

    fn delete<'a>(&'a self, _session: &'a str) -> BoxFuture<'a, Result<(), ErrorKey>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn turns_queue_within_a_session_and_run_in_parallel_across_sessions() {
    let turns = Arc::new(GatedTurns::default());
    let chat = chat_with_speaker(
        Arc::new(Store::in_memory().expect("store")),
        Arc::clone(&turns) as Arc<dyn TurnApi>,
    );
    let slow = chat
        .send(&in_session("c1", "speaker", "долгий"))
        .expect("slow");
    let queued = chat
        .send(&in_session("c2", "speaker", "второй"))
        .expect("queued");
    let other = chat
        .send(&in_session("c3", DEFAULT_SESSION, "другой"))
        .expect("other");
    assert_eq!(settled(&chat, &other.reply.id).await.text, "ответ: другой");
    let waiting = chat
        .store
        .get(&queued.reply.id)
        .expect("get")
        .expect("reply");
    assert_eq!(waiting.status, Status::Pending);
    turns.gate.notify_one();
    assert_eq!(settled(&chat, &queued.reply.id).await.text, "ответ: второй");
    assert_eq!(settled(&chat, &slow.reply.id).await.status, Status::Done);
    assert_eq!(
        turns.order.lock().expect("order").clone(),
        vec!["другой", "долгий", "второй"]
    );
}

#[tokio::test]
async fn following_a_reply_collects_deltas_until_it_settles() {
    let chat = chat_with_speaker(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![vec![
            TurnEvent::Delta("При".to_owned()),
            TurnEvent::Delta("вет".to_owned()),
            TurnEvent::Completed("Привет".to_owned()),
        ]]),
    );
    let events = chat.subscribe();
    let sent = chat.send(&in_session("c1", "speaker", "hi")).expect("send");
    let mut streamed = String::new();
    let reply = chat
        .follow(events, &sent.reply.id, |delta| streamed.push_str(delta))
        .await
        .expect("reply");
    assert_eq!(reply.text, "Привет");
    assert_eq!(streamed, "Привет");
}

const ALERTS_SESSION: &str = "alerts-chat";

fn alerts_session() -> Option<super::SystemSession> {
    Some(super::SystemSession {
        id: ALERTS_SESSION.to_owned(),
        title: "Алерты".to_owned(),
    })
}

#[tokio::test]
async fn an_old_main_chat_becomes_the_pinned_alerts_session_once() {
    let store = Arc::new(Store::in_memory().expect("store"));
    store
        .create_session(ALERTS_SESSION, Some("Главный чат"), NOW)
        .expect("old main chat");
    store
        .create_session("app_late", Some("Свежий"), NOW + 10_000)
        .expect("fresh");
    let pinned = super::model::SessionPatch {
        pinned: Some(true),
        ..super::model::SessionPatch::default()
    };
    store
        .patch_session("app_late", &pinned, NOW + 20_000)
        .expect("pin fresh");
    for _ in 0..2 {
        let chat = chat_with_system(
            Arc::clone(&store),
            ScriptedTurns::with(Vec::new()),
            alerts_session(),
        );
        let sessions = chat.sessions(false).expect("sessions").sessions;
        let order: Vec<&str> = sessions.iter().map(|session| session.id.as_str()).collect();
        assert_eq!(order, vec!["speaker", ALERTS_SESSION, "app_late"]);
        assert_eq!(sessions[1].title.as_deref(), Some("Алерты"));
        assert_eq!(sessions[1].kind, Some(super::model::SessionKind::Alerts));
        assert!(sessions[1].pinned);
    }
}

#[tokio::test]
async fn the_alerts_session_receives_cards_and_cannot_be_removed() {
    let store = Arc::new(Store::in_memory().expect("store"));
    let chat = chat_with_system(
        Arc::clone(&store),
        ScriptedTurns::with(Vec::new()),
        alerts_session(),
    );
    let alerts: Router = super::alerts_router(Arc::clone(&chat));
    let (status, _) = call(&alerts, "POST", "/v1/chat/alerts", Some(webhook("firing"))).await;
    assert_eq!(status, StatusCode::OK);
    let page = chat
        .page_for(Some(ALERTS_SESSION), None, None, true)
        .expect("alerts page");
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].kind, super::model::Kind::Alert);
    assert_eq!(
        chat.delete_session(ALERTS_SESSION),
        Err(ErrorKey::ChatSessionProtected)
    );
    let archive = super::model::SessionPatch {
        archived: Some(true),
        ..super::model::SessionPatch::default()
    };
    assert_eq!(
        chat.patch_session(ALERTS_SESSION, &archive).map(|_| ()),
        Err(ErrorKey::ChatSessionProtected)
    );
}

#[tokio::test]
async fn without_an_alerts_session_none_is_created() {
    let chat = chat_with_speaker(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(Vec::new()),
    );
    assert!(chat.alerts().is_none());
    assert!(
        chat.sessions(false)
            .expect("sessions")
            .sessions
            .iter()
            .all(|session| session.kind != Some(super::model::SessionKind::Alerts))
    );
}

#[tokio::test]
async fn a_watch_session_is_pinned_protected_and_takes_posted_notes() {
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![]),
    );
    let watch = super::SystemSession {
        id: "watch-inbox".to_owned(),
        title: "Inbox".to_owned(),
    };
    let created = chat
        .ensure_system_session(&watch, super::model::SessionKind::Watch)
        .expect("watch session");
    assert!(created.pinned);
    assert_eq!(created.kind, Some(super::model::SessionKind::Watch));
    chat.create_session(&super::model::CreateSession::default())
        .expect("plain session");
    let listed = chat.sessions(false).expect("sessions").sessions;
    assert_eq!(listed[0].id, "watch-inbox");
    let posted = chat.post("watch-inbox", "card text").expect("post");
    assert_eq!(posted.role, super::model::Role::Assistant);
    assert_eq!(posted.status, Status::Done);
    assert_eq!(
        chat.recent("watch-inbox", 5).expect("recent")[0].text,
        "card text"
    );
    assert_eq!(
        chat.delete_session("watch-inbox"),
        Err(ErrorKey::ChatSessionProtected)
    );
    assert_eq!(
        chat.post("missing", "x").map(|_| ()),
        Err(ErrorKey::ChatSessionNotFound)
    );
}

fn watch_session(chat: &Chat) {
    chat.ensure_system_session(
        &super::SystemSession {
            id: "watch-digest".to_owned(),
            title: "Digest".to_owned(),
        },
        super::model::SessionKind::Watch,
    )
    .expect("session");
}

#[tokio::test]
async fn posted_watch_cards_reach_live_subscribers_and_push() {
    let push = Arc::new(RecordingPush::default());
    let chat = alerting_chat(ScriptedTurns::with(vec![]), Arc::clone(&push));
    watch_session(&chat);
    let mut events = chat.subscribe();
    let card = chat
        .post_notified("watch-digest", "Item one\nsummary")
        .expect("posted");
    settle_tasks().await;
    let Ok(Event::Message(live)) = events.recv().await else {
        panic!("no live message");
    };
    assert_eq!(live.id, card.id);
    let sent = push.sent.lock().expect("sent").clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, "Digest");
    assert_eq!(
        sent[0].3.as_deref(),
        Some(format!("home://chat/session/watch-digest/message/{}", card.id).as_str())
    );
}

#[tokio::test]
async fn pushes_carry_plain_text_and_cards_push_their_title() {
    let push = Arc::new(RecordingPush::default());
    let chat = alerting_chat(ScriptedTurns::with(vec![]), Arc::clone(&push));
    watch_session(&chat);
    chat.post_notified(
        "watch-digest",
        "**Дайджест 1 декабря 2026**\n\n- [Сборка](https://example.test/b) _готова_\n```\n…\n```",
    )
    .expect("posted");
    let card = crate::cards::Card {
        title: "**Дайджест 1 декабря 2026**".to_owned(),
        body: "## Детали".to_owned(),
        ..crate::cards::Card::default()
    };
    chat.post_card("watch-digest", "**сырой** текст", &card, true)
        .expect("card");
    settle_tasks().await;
    let bodies: Vec<String> = push
        .sent
        .lock()
        .expect("sent")
        .iter()
        .map(|sent| sent.2.clone())
        .collect();
    assert_eq!(
        bodies,
        [
            "Дайджест 1 декабря 2026\nСборка готова\n…",
            "Дайджест 1 декабря 2026"
        ]
    );
}

#[tokio::test]
async fn an_external_turn_is_recorded_once_with_live_events_and_push() {
    let push = Arc::new(RecordingPush::default());
    let chat = alerting_chat(ScriptedTurns::with(vec![]), Arc::clone(&push));
    watch_session(&chat);
    let mut events = chat.subscribe();
    let (question, answer) = chat
        .record("watch-digest", "api-1", "what is new?", "Two items.")
        .expect("recorded");
    assert_eq!(answer.status, Status::Done);
    assert_eq!(answer.text, "Two items.");
    let again = chat
        .record("watch-digest", "api-1", "what is new?", "Two items.")
        .expect("deduplicated");
    assert_eq!(again.0.id, question.id);
    let recent = chat.recent("watch-digest", 10).expect("recent");
    assert_eq!(recent.len(), 2);
    let mut seen = Vec::new();
    while let Ok(Event::Message(message)) = events.try_recv() {
        seen.push((message.id.clone(), message.status));
    }
    assert_eq!(seen.first().map(|(id, _)| id.clone()), Some(question.id));
    assert_eq!(seen.last(), Some(&(answer.id.clone(), Status::Done)));
    settle_tasks().await;
    assert_eq!(push.sent.lock().expect("sent").len(), 1);
    assert_eq!(
        chat.record("missing", "api-2", "q", "a").unwrap_err(),
        ErrorKey::ChatSessionNotFound
    );
}

#[tokio::test]
async fn unconfigured_system_sessions_are_retired_with_their_history() {
    let chat = chat_with_speaker(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(Vec::new()),
    );
    watch_session(&chat);
    chat.post("watch-digest", "old card").expect("post");
    chat.post("speaker", "old voice").expect("post");
    let mut events = chat.subscribe();
    let retired = chat
        .retire_system_sessions(&["watch-digest"])
        .expect("retired");
    assert_eq!(
        retired
            .iter()
            .map(|session| session.id.as_str())
            .collect::<Vec<_>>(),
        ["speaker"]
    );
    let Ok(Event::Session(live)) = events.recv().await else {
        panic!("no live session event");
    };
    assert!(live.archived && !live.pinned && live.kind.is_none());
    let active = chat.sessions(false).expect("sessions").sessions;
    assert!(active.iter().all(|session| session.id != "speaker"));
    assert!(active.iter().any(|session| session.id == "watch-digest"));
    assert_eq!(
        chat.recent("speaker", 5).expect("history kept")[0].text,
        "old voice"
    );
    let restore = super::model::SessionPatch {
        archived: Some(false),
        ..super::model::SessionPatch::default()
    };
    chat.patch_session("speaker", &restore).expect("unarchived");
    let archive = super::model::SessionPatch {
        archived: Some(true),
        ..super::model::SessionPatch::default()
    };
    chat.patch_session("speaker", &archive).expect("archivable");
    chat.delete_session("speaker").expect("deletable");
    assert_eq!(
        chat.delete_session("watch-digest"),
        Err(ErrorKey::ChatSessionProtected)
    );
    assert!(
        chat.retire_system_sessions(&["watch-digest"])
            .expect("again")
            .is_empty()
    );
    let again = chat
        .ensure_system_session(
            &super::SystemSession {
                id: "watch-digest".to_owned(),
                title: "Digest".to_owned(),
            },
            super::model::SessionKind::Watch,
        )
        .expect("ensured");
    assert!(again.pinned && !again.archived);
}

fn sample_card() -> super::cards::Card {
    serde_json::from_value(json!({
        "title": "Release train",
        "meta": "Needs review",
        "body": "**Build** failed: `test_a`",
        "links": [{ "label": "PR 7", "url": "https://git.example.org/pr/7" }],
        "actions": [
            { "id": "reply-send", "label": "Send", "style": "primary", "confirm": "Send the reply?" },
            { "id": "reply-skip", "label": "Skip" },
        ],
        "reply": { "label": "#releases", "draft": "On it." },
    }))
    .expect("card")
}

#[test]
fn cards_read_unknown_fields_and_values_forward_compatibly() {
    let card: super::cards::Card = serde_json::from_value(json!({
        "title": "T",
        "future": { "nested": true },
        "state": "archived-later",
        "actions": [{ "id": "a", "label": "A", "style": "glowing", "extra": 1 }],
        "links": [{ "label": "L", "url": "https://example.org", "icon": "x" }],
    }))
    .expect("card");
    assert_eq!(card.state, super::cards::CardState::Expired);
    assert_eq!(card.actions[0].style, super::cards::ActionStyle::Secondary);
    assert_eq!(card.links[0].url, "https://example.org");
    let minimal: super::cards::Card = serde_json::from_value(json!({})).expect("minimal");
    assert_eq!(minimal.state, super::cards::CardState::Open);
    assert!(minimal.actions.is_empty());
    let encoded = serde_json::to_value(sample_card()).expect("json");
    assert_eq!(encoded["state"], "open");
    assert_eq!(encoded["actions"][0]["style"], "primary");
    assert_eq!(encoded["actions"][1]["style"], "secondary");
    assert!(encoded.get("stateNote").is_none());
    assert!(encoded["actions"][1].get("confirm").is_none());
}

#[tokio::test]
async fn messages_without_a_card_keep_their_old_shape() {
    let store = Arc::new(Store::in_memory().expect("store"));
    let chat = chat_with(Arc::clone(&store), ScriptedTurns::with(vec![]));
    let note = chat.post(DEFAULT_SESSION, "plain").expect("post");
    let encoded = serde_json::to_value(&note).expect("json");
    assert!(encoded.get("card").is_none());
    let old: super::model::Message = serde_json::from_value(json!({
        "id": "x", "sessionId": "s", "seq": 1, "version": 1, "role": "assistant", "kind": "text",
        "text": "t", "status": "done", "createdAt": 0, "updatedAt": 0, "unknown": [1, 2]
    }))
    .expect("old message");
    assert!(old.card.is_none());
}

#[tokio::test]
async fn card_updates_bump_the_version_and_reach_subscribers() {
    let store = Arc::new(Store::in_memory().expect("store"));
    let chat = chat_with(Arc::clone(&store), ScriptedTurns::with(vec![]));
    let card = sample_card();
    let posted = chat
        .post_card(DEFAULT_SESSION, "Release train (plain)", &card, false)
        .expect("post");
    assert_eq!(posted.card.as_ref(), Some(&card));
    assert_eq!(posted.text, "Release train (plain)");
    let mut events = chat.subscribe();
    let done = card
        .clone()
        .without(&["reply-send", "reply-skip"])
        .settled(super::cards::CardState::Done, Some("Sent".to_owned()));
    let updated = chat.update_card(&posted.id, None, &done).expect("update");
    assert!(updated.version > posted.version);
    assert_eq!(updated.text, posted.text);
    assert_eq!(
        updated.card.as_ref().map(|card| card.state),
        Some(super::cards::CardState::Done)
    );
    let Ok(Event::Message(seen)) = events.recv().await else {
        panic!("no message event");
    };
    assert_eq!(seen.id, posted.id);
    assert_eq!(
        seen.card.and_then(|card| card.state_note).as_deref(),
        Some("Sent")
    );
    let after = chat.snapshot(posted.version).expect("snapshot");
    assert_eq!(after.len(), 1);
    assert_eq!(chat.message(&posted.id).expect("read").card, updated.card);
    assert_eq!(
        chat.update_card("missing", None, &done).err(),
        Some(ErrorKey::ChatNotFound)
    );
    let page = chat.page(None, None).expect("page");
    let encoded = serde_json::to_value(&page.messages[0]).expect("json");
    assert_eq!(encoded["card"]["stateNote"], "Sent");
    assert_eq!(encoded["card"]["state"], "done");
}

#[test]
fn the_card_column_is_added_to_an_existing_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("chat.db");
    {
        let connection = rusqlite::Connection::open(&path).expect("open");
        connection
            .execute_batch(
                "CREATE TABLE chat_messages (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, \
                 version INTEGER NOT NULL, client_id TEXT UNIQUE, role TEXT NOT NULL, kind TEXT NOT NULL, \
                 text TEXT NOT NULL, reply_to TEXT, request_id TEXT, status TEXT NOT NULL, error TEXT, \
                 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 INSERT INTO chat_messages (id, version, role, kind, text, status, created_at, updated_at) \
                 VALUES ('old', 1, 'assistant', 'text', 'hello', 'done', 1, 1);",
            )
            .expect("legacy schema");
    }
    let store = Store::open(&path).expect("migrated");
    let old = store.get("old").expect("get").expect("old");
    assert!(old.card.is_none());
    let updated = store
        .update_card("old", Some("hello again"), &sample_card(), 2)
        .expect("update");
    assert_eq!(updated.card, Some(sample_card()));
    assert_eq!(updated.text, "hello again");
}

#[test]
fn suggestions_are_parsed_and_stripped_from_the_reply() {
    use super::suggestions::{Suggestion, SuggestionKind, strip, visible_prefix};
    let found = strip(
        "Готово, два элемента.\n\n[[suggest: Показать ещё | Запустить снова => /run inbox | /run raw |  | Нет]]\n",
    );
    assert_eq!(found.text, "Готово, два элемента.");
    assert_eq!(
        found.suggestions,
        vec![
            Suggestion::new("Показать ещё", "Показать ещё"),
            Suggestion::new("Запустить снова", "/run inbox"),
            Suggestion::new("Нет", "Нет"),
        ]
    );
    assert_eq!(found.suggestions[1].kind, SuggestionKind::Command);
    let capped = strip("x [[suggest: a | b | c | d]]");
    assert_eq!(capped.suggestions.len(), 3);
    assert_eq!(capped.text, "x");
    let long = "й".repeat(41);
    assert!(
        strip(&format!("x [[suggest: {long} | ok]]")).suggestions
            == vec![Suggestion::new("ok", "ok")]
    );
    for untouched in [
        "plain [[suggest: a]] then more",
        "no marker",
        "[[suggest: a | b",
        "a ]]",
    ] {
        let kept = strip(untouched);
        assert_eq!(kept.text, untouched);
        assert!(kept.suggestions.is_empty());
    }
    assert_eq!(visible_prefix("Ответ\n[[sugg"), "Ответ\n");
    assert_eq!(visible_prefix("Ответ\n[[suggest: a |"), "Ответ\n");
    assert_eq!(visible_prefix("Ответ ["), "Ответ ");
    for shown in ["Ответ [ссылка]", "if [[ -f x ]]; then", "a [[b", "[[su mm"] {
        assert_eq!(visible_prefix(shown), shown);
    }
    let decoded: Suggestion =
        serde_json::from_value(json!({"label": "x", "text": "y", "kind": "future", "extra": 1}))
            .expect("forward compatible");
    assert_eq!(decoded.kind, SuggestionKind::Text);
}

#[tokio::test]
async fn a_reply_with_suggestions_stores_them_and_strips_the_marker() {
    let store = Arc::new(Store::in_memory().expect("store"));
    let turns = ScriptedTurns::with(vec![vec![
        TurnEvent::Delta("Нашёл два.\n[".to_owned()),
        TurnEvent::Delta("[suggest: Показать ещё | Запустить ".to_owned()),
        TurnEvent::Delta("снова => /run inbox]]".to_owned()),
        TurnEvent::Completed(
            "Нашёл два.\n[[suggest: Показать ещё | Запустить снова => /run inbox]]".to_owned(),
        ),
    ]]);
    let chat = chat_with(Arc::clone(&store), turns);
    let app = super::router::<()>(Arc::clone(&chat));
    let mut events = chat.subscribe();
    let sent = chat
        .send(&request("c-1", "что нового?", None))
        .expect("send");
    let reply = settled(&chat, &sent.reply.id).await;
    let mut streamed = String::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Delta(delta) = event {
            assert_eq!(delta.offset, super::utf16_len(&streamed));
            streamed.push_str(&delta.text);
        }
    }
    assert_eq!(streamed, "Нашёл два.\n");
    assert_eq!(reply.text, "Нашёл два.");
    assert_eq!(reply.suggestions[1].label, "Запустить снова");
    assert_eq!(reply.suggestions.len(), 2);
    assert_eq!(reply.suggestions[1].text, "/run inbox");
    let (status, page) = call(&app, "GET", "/v1/chat/messages", None).await;
    assert_eq!(status, StatusCode::OK);
    let last = page["messages"]
        .as_array()
        .and_then(|all| all.last())
        .cloned()
        .expect("last");
    assert_eq!(last["suggestions"][0]["label"], "Показать ещё");
    assert_eq!(last["suggestions"][1]["kind"], "command");
    let plain = serde_json::to_value(&sent.message).expect("json");
    assert!(plain.get("suggestions").is_none());
}

#[tokio::test]
async fn external_turns_and_posted_notes_carry_suggestions() {
    let store = Arc::new(Store::in_memory().expect("store"));
    let chat = chat_with(Arc::clone(&store), ScriptedTurns::with(vec![]));
    let posted = chat
        .post_suggested(
            DEFAULT_SESSION,
            "Наблюдение inbox: новых 2.",
            &[super::suggestions::Suggestion::new(
                "/run inbox",
                "/run inbox",
            )],
            false,
        )
        .expect("posted");
    assert_eq!(posted.suggestions.len(), 1);
    assert_eq!(
        chat.message(&posted.id).expect("read").suggestions,
        posted.suggestions
    );
    let (_, pending, _) = chat
        .begin_external(DEFAULT_SESSION, "api-9", "вопрос")
        .expect("begin");
    let done = chat
        .finish_external(
            DEFAULT_SESSION,
            &pending.id,
            Ok("Ответ [[suggest: Да | Нет]]"),
        )
        .expect("finish");
    assert_eq!(done.text, "Ответ");
    assert_eq!(done.suggestions.len(), 2);
}

#[tokio::test]
async fn session_headers_reach_only_their_session_stream() {
    use super::palette::{HeaderKind, SessionHeader};
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![]),
    );
    let mut events = chat.subscribe();
    chat.publish_header(SessionHeader {
        session_id: "watch-digest".to_owned(),
        kind: HeaderKind::Watch,
        title: "Digest".to_owned(),
        running: true,
        ..SessionHeader::default()
    });
    let Ok(Event::Header(header)) = events.recv().await else {
        panic!("no header event");
    };
    assert!(header.running);
    let mine = super::Filter {
        alerts: false,
        session: Some("watch-digest".to_owned()),
    };
    let other = super::Filter {
        alerts: false,
        session: Some("main".to_owned()),
    };
    let event = Event::Header(header);
    assert!(mine.admits(&event));
    assert!(!other.admits(&event));
    assert!(chat.sse_event(event.clone(), false).is_some());
    let encoded = serde_json::to_value(match &event {
        Event::Header(header) => header.as_ref(),
        _ => unreachable!(),
    })
    .expect("json");
    assert_eq!(encoded["sessionId"], "watch-digest");
    assert_eq!(encoded["kind"], "watch");
    assert!(encoded.get("counts").is_none());
    let future: SessionHeader =
        serde_json::from_value(json!({"sessionId": "x", "kind": "calendar", "title": "t", "actions": [{"kind": "open", "label": "l"}]}))
            .expect("forward compatible");
    assert_eq!(future.kind, HeaderKind::Other);
}

#[test]
fn the_suggestions_column_is_added_to_an_existing_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("chat.db");
    {
        let connection = rusqlite::Connection::open(&path).expect("open");
        connection
            .execute_batch(
                "CREATE TABLE chat_messages (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, \
                 version INTEGER NOT NULL, client_id TEXT UNIQUE, role TEXT NOT NULL, kind TEXT NOT NULL, \
                 text TEXT NOT NULL, reply_to TEXT, request_id TEXT, status TEXT NOT NULL, error TEXT, \
                 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 INSERT INTO chat_messages (id, version, role, kind, text, status, created_at, updated_at) \
                 VALUES ('old', 1, 'assistant', 'text', 'hello', 'done', 1, 1);",
            )
            .expect("legacy schema");
    }
    let store = Store::open(&path).expect("migrated");
    assert!(
        store
            .get("old")
            .expect("get")
            .expect("old")
            .suggestions
            .is_empty()
    );
    let updated = store
        .set_suggestions("old", &[super::suggestions::Suggestion::new("Да", "Да")], 2)
        .expect("set");
    assert_eq!(updated.suggestions.len(), 1);
    assert!(updated.version > 1);
}

#[test]
fn session_previews_are_plain_text() {
    let dir = tempfile::tempdir().expect("dir");
    let store = Store::open(&dir.path().join("chat.db")).expect("store");
    store
        .create_session("s_text", None, 1)
        .expect("text session");
    store
        .insert_card(
            "s_text",
            "m_text",
            "**Рабочий дайджест 2026-12-01**\n- пункт",
            None,
            2,
        )
        .expect("text");
    store
        .create_session("s_card", None, 1)
        .expect("card session");
    let card = crate::cards::Card {
        title: "**Сборка** готова".to_owned(),
        body: "детали".to_owned(),
        ..crate::cards::Card::default()
    };
    store
        .insert_card("s_card", "m_card", "## Сырой текст", Some(&card), 3)
        .expect("card");
    let preview = |id: &str| {
        store
            .session(id)
            .expect("session")
            .and_then(|session| session.preview)
            .map(|preview| preview.text)
    };
    assert_eq!(
        preview("s_text").as_deref(),
        Some("Рабочий дайджест 2026-12-01")
    );
    assert_eq!(preview("s_card").as_deref(), Some("Сборка готова"));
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

async fn alert_count(app: &Router, hidden: bool) -> usize {
    let mut request = Request::builder()
        .method("GET")
        .uri(format!("/v1/chat/messages?session={DEFAULT_SESSION}"));
    if hidden {
        request = request.header(super::ALERTS_HIDDEN_HEADER, "1");
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).expect("request"))
        .await
        .expect("response");
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let page: Value = serde_json::from_slice(&bytes).expect("json");
    page["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["kind"] == "alert")
        .count()
}

#[tokio::test]
async fn alerts_follow_the_caller_grant() {
    let chat = alerting_chat(
        ScriptedTurns::with(vec![]),
        Arc::new(RecordingPush::default()),
    );
    let alerts: Router = super::alerts_router(Arc::clone(&chat));
    call(&alerts, "POST", "/v1/chat/alerts", Some(webhook("firing"))).await;
    let app: Router = super::router(Arc::clone(&chat));
    assert_eq!(alert_count(&app, false).await, 1);
    assert_eq!(alert_count(&app, true).await, 0);
    let chat_only = app
        .clone()
        .layer(axum::Extension(principal_with(&["chat"])));
    assert_eq!(alert_count(&chat_only, false).await, 0);
    let alerting = app.layer(axum::Extension(principal_with(&["chat", "alerts"])));
    assert_eq!(alert_count(&alerting, true).await, 1);
}

#[tokio::test]
async fn a_client_that_reconnects_after_a_deleted_chat_gets_the_new_messages() {
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![]),
    );
    let doomed = chat
        .create_session(&super::model::CreateSession::default())
        .expect("session");
    for index in 0..3 {
        chat.post(&doomed.id, &format!("note {index}"))
            .expect("note");
    }
    let cursor = chat.page(None, None).expect("page").cursor;
    chat.delete_session(&doomed.id).expect("deleted");
    assert_eq!(chat.page(None, None).expect("page").cursor, cursor);
    let fresh = chat.post(DEFAULT_SESSION, "after").expect("note");
    let missed = chat.snapshot(cursor).expect("snapshot");
    assert_eq!(missed, vec![fresh]);
}

#[test]
fn a_database_without_the_counter_continues_from_its_newest_message() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("chat.sqlite");
    let store = Store::open(&path).expect("store");
    store.adopt_legacy("s", NOW).expect("session");
    store.insert_note("s", "m1", "one", NOW).expect("note");
    store.insert_note("s", "m2", "two", NOW).expect("note");
    drop(store);
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch("DROP TABLE chat_version")
        .expect("old schema");
    let store = Store::open(&path).expect("reopened");
    assert_eq!(store.cursor().expect("cursor"), 2);
    let next = store.insert_note("s", "m3", "three", NOW).expect("note");
    assert_eq!(next.version, 3);
}

#[tokio::test]
async fn only_announced_messages_carry_a_notify_version() {
    let chat = chat_with(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![]),
    );
    let card = crate::cards::Card {
        title: "Build".to_owned(),
        ..crate::cards::Card::default()
    };
    let quiet = chat
        .post_card(DEFAULT_SESSION, "Build", &card, false)
        .expect("quiet");
    let loud = chat
        .post_card(DEFAULT_SESSION, "Build", &card, true)
        .expect("loud");
    let pressed = chat.update_card(&loud.id, None, &card).expect("pressed");
    let notified = |id: &str| chat.store.notify_version(id).expect("read");
    assert_eq!(notified(&quiet.id), None);
    assert_eq!(notified(&loud.id), Some(loud.version));
    assert!(pressed.version > loud.version);
}

#[tokio::test]
async fn an_imported_attachment_needs_a_plain_id() {
    let (dir, media) = media_dir();
    let chat = chat_with_media(
        Arc::new(Store::in_memory().expect("store")),
        ScriptedTurns::with(vec![]),
        Some(media),
    );
    for id in ["f_a/b", "../f_a", "note", "f_a.b"] {
        assert_eq!(
            chat.import_attachment(id, "text/plain", "a.txt", b"text"),
            Err(ErrorKey::ChatAttachmentNotFound),
            "{id}"
        );
    }
    assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
    assert!(
        chat.import_attachment("f_note", "text/plain", "a.txt", b"text")
            .is_ok()
    );
}

#[test]
fn alert_times_use_the_system_zone_by_default() {
    assert_eq!(super::Notify::default().zone, jiff::tz::TimeZone::system());
}

#[tokio::test]
async fn session_previews_follow_the_caller_grant() {
    let chat = alerting_chat(
        ScriptedTurns::with(vec![]),
        Arc::new(RecordingPush::default()),
    );
    let alerts: Router = super::alerts_router(Arc::clone(&chat));
    call(&alerts, "POST", "/v1/chat/alerts", Some(webhook("firing"))).await;
    let app: Router = super::router(Arc::clone(&chat));
    let (_, open) = call(&app, "GET", "/v1/chat/sessions", None).await;
    assert_eq!(open["sessions"][0]["preview"]["kind"], "alert");

    let limited = app.layer(axum::Extension(principal_with(&["chat"])));
    let (_, listed) = call(&limited, "GET", "/v1/chat/sessions", None).await;
    assert_eq!(listed["sessions"][0]["id"], DEFAULT_SESSION);
    assert_eq!(listed["sessions"][0]["preview"], Value::Null);

    let stream = Request::builder()
        .uri("/v1/chat/events?after=1000")
        .body(Body::empty())
        .expect("request");
    let mut events = limited
        .clone()
        .oneshot(stream)
        .await
        .expect("events")
        .into_body();
    let (_, patched) = call(
        &limited,
        "PATCH",
        &format!("/v1/chat/sessions/{DEFAULT_SESSION}"),
        Some(json!({"pinned": true})),
    )
    .await;
    assert_eq!(patched["pinned"], true);
    assert_eq!(patched["preview"], Value::Null);
    let frame = events.frame().await.expect("frame").expect("data");
    let text = String::from_utf8(frame.into_data().expect("bytes").to_vec()).expect("utf8");
    assert!(text.starts_with("event: session\n"), "{text}");
    assert!(!text.contains("preview"), "{text}");
}

#[tokio::test]
async fn an_interrupted_api_turn_is_not_run_again_after_a_restart() {
    let store = Arc::new(Store::in_memory().expect("store"));
    let before = chat_with(Arc::clone(&store), ScriptedTurns::with(vec![]));
    let (_, reply, _) = before
        .begin_external(DEFAULT_SESSION, "api-1", "включи свет")
        .expect("turn");
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Completed("ok".to_owned())]]);
    let after = chat_with(store, Arc::clone(&turns));
    let stored = settled(&after, &reply.id).await;
    assert_eq!(
        (stored.status, stored.error),
        (Status::Failed, Some(ErrorKey::ChatInterrupted))
    );
    assert!(turns.seen.lock().expect("seen").is_empty());
}

#[tokio::test]
async fn a_failed_turn_keeps_text_with_double_brackets() {
    let text = "if [[ -f x ]]; then echo ok";
    let turns = ScriptedTurns::with(vec![vec![
        TurnEvent::Delta(text.to_owned()),
        TurnEvent::Failed(ErrorKey::ChatUpstreamFailed),
    ]]);
    let chat = chat_with(Arc::new(Store::in_memory().expect("store")), turns);
    let sent = chat.send(&request("c-1", "hi", None)).expect("send");
    assert_eq!(settled(&chat, &sent.reply.id).await.text, text);
}

#[tokio::test]
async fn an_alert_that_was_not_stored_is_not_acknowledged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("chat.sqlite");
    let store = Arc::new(Store::open(&path).expect("store"));
    let chat = chat_with(store, ScriptedTurns::with(vec![]));
    let alerts: Router = super::alerts_router(Arc::clone(&chat));
    let raw = rusqlite::Connection::open(&path).expect("raw");
    raw.execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON chat_messages BEGIN SELECT RAISE(ABORT, 'full'); END",
    )
    .expect("trigger");
    let deliver = || call(&alerts, "POST", "/v1/chat/alerts", Some(webhook("firing")));
    let (refused, body) = deliver().await;
    assert_eq!(
        (refused, body["code"].clone()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            json!("chat_storage_failed")
        )
    );
    raw.execute_batch("DROP TRIGGER refuse").expect("drop");
    let (stored, body) = deliver().await;
    assert_eq!(
        (stored, body["accepted"].clone()),
        (StatusCode::OK, json!(1))
    );
}

#[tokio::test]
async fn following_a_reply_ends_when_its_chat_is_deleted() {
    let turns = ScriptedTurns::with(vec![vec![TurnEvent::Delta(HANG.to_owned())]]);
    let chat = chat_with(Arc::new(Store::in_memory().expect("store")), turns);
    let session = chat
        .create_session(&super::model::CreateSession::default())
        .expect("session");
    let events = chat.subscribe();
    let sent = chat
        .send(&in_session("c-1", &session.id, "hi"))
        .expect("send");
    let follow = tokio::time::timeout(
        Duration::from_secs(2),
        chat.follow(events, &sent.reply.id, |_| {}),
    );
    let delete = async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        chat.delete_session(&session.id).expect("deleted");
    };
    let (outcome, ()) = tokio::join!(follow, delete);
    assert_eq!(
        outcome.expect("the follower ends"),
        Err(ErrorKey::ChatInterrupted)
    );
}

#[tokio::test]
async fn old_uploads_without_a_message_are_removed_at_start() {
    let (dir, media) = media_dir();
    let store = Arc::new(Store::in_memory().expect("store"));
    let start = || {
        chat_with_media(
            Arc::clone(&store),
            ScriptedTurns::with(vec![vec![TurnEvent::Completed("ok".to_owned())]]),
            Some(Arc::clone(&media)),
        )
    };
    let chat = start();
    let upload = |name: &str| chat.upload("text/plain", name, b"text").expect("upload").id;
    let (sent, forgotten, fresh) = (upload("sent"), upload("forgotten"), upload("fresh"));
    let message = SendRequest {
        attachments: vec![sent.clone()],
        ..request("c-1", "", None)
    };
    let reply = chat.send(&message).expect("send").reply;
    settled(&chat, &reply.id).await;
    let hour = 3_600_000;
    for (id, age) in [(&sent, 48 * hour), (&forgotten, 48 * hour), (&fresh, hour)] {
        let written =
            std::time::UNIX_EPOCH + Duration::from_millis(u64::try_from(NOW - age).expect("time"));
        for extension in ["bin", "json"] {
            std::fs::File::options()
                .write(true)
                .open(dir.path().join(format!("{id}.{extension}")))
                .expect("file")
                .set_modified(written)
                .expect("time");
        }
    }
    let restarted = start();
    assert!(restarted.download(&sent).is_ok());
    assert!(restarted.download(&fresh).is_ok());
    assert_eq!(
        restarted.download(&forgotten),
        Err(ErrorKey::ChatAttachmentNotFound)
    );
    assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 4);
}
