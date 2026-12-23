use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::InstanceConfig;
use agent_host::alert_relay::{
    AlertRelay, REOPENED_TEXT, RESOLVED_TEXT, UNDELIVERED_TEXT, telegram_text,
};
use agent_host::fake::FakeRunner;
use agent_host::host::Host;
use agent_host::reload::{Decision, decide};
use agent_host::store::Store;
use agent_host::telegram::{TelegramClient, TelegramDelivery};
use agent_host::threads::{ThreadMode, Threads};
use agent_host::watch::{ChatRef, Delivery};
use axum::Json;
use axum::extract::{Path, State};
use axum::routing::post;
use home_chat::Chat;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const RETRY: Duration = Duration::from_millis(50);
const OWNER: i64 = 4242;
const CHANNEL: i64 = -1_009_000_000_001;
const GROUP: i64 = -1_009_000_000_777;
const OTHER_CHANNEL: i64 = -1_009_000_000_002;
const FINGERPRINT: &str = "f00dfeed00000001";

fn instance_dir() -> PathBuf {
    std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    )
}

fn config_text(target: &str) -> String {
    format!(
        "instance: alert-chat-test
state_dir: state
persona_file: persona.md
channels:
  app: {{}}
runner:
  kind: fake
api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  completions_channel: app
  sessions_channel: app
telegram:
  token_env: UNUSED_TOKEN
  owner_id_env: UNUSED_OWNER
  channel: app
chat:
  alerts:
    title: Alerts
    telegram_chat: {target}
"
    )
}

fn parse(target: &str) -> Result<InstanceConfig, String> {
    InstanceConfig::parse(
        &config_text(target),
        &std::fs::canonicalize(instance_dir()).unwrap(),
    )
    .map_err(|error| error.to_string())
}

#[derive(Default)]
struct FakeApi {
    calls: Mutex<Vec<(String, Value)>>,
    next_message: Mutex<i64>,
    chat_missing: AtomicBool,
    channel_refuses: AtomicBool,
    no_group: AtomicBool,
    group_missing: AtomicBool,
    down: AtomicBool,
}

impl FakeApi {
    fn calls(&self, method: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == method)
            .map(|(_, body)| body.clone())
            .collect()
    }

    fn sent_to(&self, chat: i64) -> Vec<Value> {
        self.calls("sendMessage")
            .into_iter()
            .filter(|body| body["chat_id"] == json!(chat))
            .collect()
    }

    fn reset(&self) {
        self.calls.lock().unwrap().clear();
    }
}

fn refused(description: &str) -> Json<Value> {
    Json(json!({ "ok": false, "error_code": 400, "description": description }))
}

async fn bot_api(
    State(api): State<Arc<FakeApi>>,
    Path((_bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    api.calls
        .lock()
        .unwrap()
        .push((method.clone(), body.clone()));
    let chat = body["chat_id"].as_i64();
    if api.down.load(Ordering::SeqCst) {
        return refused("Bad Request: try later");
    }
    match method.as_str() {
        "getChat" if chat == Some(GROUP) && api.group_missing.load(Ordering::SeqCst) => {
            refused("Bad Request: chat not found")
        }
        "getChat" if chat == Some(GROUP) => {
            Json(json!({ "ok": true, "result": { "id": GROUP, "type": "supergroup" } }))
        }
        "getChat" if api.chat_missing.load(Ordering::SeqCst) => {
            refused("Bad Request: chat not found")
        }
        "getChat" => {
            let id = chat.unwrap_or(CHANNEL);
            let mut result = json!({ "id": id, "type": "channel" });
            if !api.no_group.load(Ordering::SeqCst) {
                result["linked_chat_id"] = json!(GROUP);
            }
            Json(json!({ "ok": true, "result": result }))
        }
        "sendMessage" if chat != Some(OWNER) && api.channel_refuses.load(Ordering::SeqCst) => Json(
            json!({ "ok": false, "error_code": 403, "description": "Forbidden: bot is not a member of the channel chat" }),
        ),
        "sendMessage" => {
            let mut next = api.next_message.lock().unwrap();
            *next += 1;
            Json(json!({ "ok": true, "result": { "message_id": *next } }))
        }
        _ => Json(json!({ "ok": true, "result": true })),
    }
}

struct Harness {
    chat: Arc<Chat>,
    store: Arc<Store>,
    client: Arc<TelegramClient>,
    relay: Arc<AlertRelay>,
    threads: Arc<Threads>,
    api: Arc<FakeApi>,
    handled: tokio::sync::watch::Receiver<u64>,
    seen: u64,
    stop: CancellationToken,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn relay_for(
    client: &Arc<TelegramClient>,
    store: &Arc<Store>,
    target: Option<ChatRef>,
    copy_wait: Duration,
) -> (Arc<AlertRelay>, Arc<Threads>) {
    let threads = Threads::with_copy_wait(Arc::clone(client), Arc::clone(store), copy_wait);
    let relay = AlertRelay::with_retry(
        Arc::clone(store),
        Arc::new(TelegramDelivery::new(Arc::clone(client), OWNER)) as Arc<dyn Delivery>,
        OWNER,
        target,
        Some(Arc::clone(&threads)),
        RETRY,
    );
    (relay, threads)
}

impl Harness {
    async fn start(api: FakeApi, copy_wait: Duration) -> Self {
        let config = Arc::new(parse(&CHANNEL.to_string()).unwrap());
        let store = Arc::new(Store::in_memory().unwrap());
        let host = Arc::new(Host::new(
            Arc::clone(&config),
            FakeRunner::new() as Arc<dyn agent_host::Runner>,
            Arc::clone(&store),
        ));
        let chat = agent_host::conversations::start(
            &host,
            Arc::new(home_chat::store::Store::in_memory().unwrap()),
            None,
        )
        .unwrap();
        let api = Arc::new(api);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = axum::Router::new()
            .route("/{bot}/{method}", post(bot_api))
            .with_state(Arc::clone(&api));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client =
            Arc::new(TelegramClient::new(&base, "TEST-TOKEN", None, Duration::ZERO).unwrap());
        let target = config
            .chat
            .alerts
            .as_ref()
            .and_then(|alerts| alerts.telegram_chat.clone());
        let (relay, threads) = relay_for(&client, &store, target, copy_wait);
        relay.check().await;
        let stop = CancellationToken::new();
        let handled = relay.handled();
        relay.spawn(&chat, stop.clone());
        Self {
            chat,
            store,
            client,
            relay,
            threads,
            api,
            handled,
            seen: 0,
            stop,
        }
    }

    async fn ingest(&mut self, status: &str, starts_at: &str, severity: &str) {
        self.ingest_as(FINGERPRINT, status, starts_at, severity)
            .await;
    }

    async fn ingest_as(
        &mut self,
        fingerprint: &str,
        status: &str,
        starts_at: &str,
        severity: &str,
    ) {
        let ends_at = if status == "resolved" {
            "2026-11-20T09:00:00Z"
        } else {
            "0001-01-01T00:00:00Z"
        };
        let webhook: home_chat::alerts::Webhook = serde_json::from_value(json!({
            "status": status,
            "alerts": [{
                "status": status,
                "labels": {"alertname": "DiskFull", "severity": severity},
                "annotations": {"summary": "disk almost full", "runbook_url": "https://example.org/runbook"},
                "startsAt": starts_at,
                "endsAt": ends_at,
                "fingerprint": fingerprint
            }]
        }))
        .unwrap();
        assert_eq!(self.chat.ingest(&webhook), 1);
        self.seen += 1;
        let wanted = self.seen;
        tokio::time::timeout(
            Duration::from_secs(10),
            self.handled.wait_for(|count| *count >= wanted),
        )
        .await
        .expect("relay handled the alert event")
        .unwrap();
    }

    fn forward(&self, original: i64, copy: i64) -> bool {
        self.threads.observe(&json!({
            "update_id": 1,
            "message": {
                "message_id": copy,
                "chat": { "id": GROUP, "type": "supergroup" },
                "is_automatic_forward": true,
                "forward_origin": { "type": "channel", "chat": { "id": CHANNEL, "type": "channel" }, "message_id": original }
            }
        }))
    }

    fn app_alerts(&self) -> usize {
        self.chat
            .page_for(
                Some(agent_host::conversations::ALERTS_SESSION),
                None,
                Some(50),
                true,
            )
            .unwrap()
            .messages
            .iter()
            .filter(|message| message.kind == home_chat::model::Kind::Alert)
            .count()
    }
}

const FIRST: &str = "2026-11-20T08:00:00Z";
const SECOND: &str = "2026-11-20T10:00:00Z";

fn text_of(body: &Value) -> String {
    body["text"].as_str().unwrap_or_default().to_owned()
}

#[tokio::test]
async fn firing_posts_one_head_in_the_channel_and_later_changes_comment_in_the_discussion() {
    let mut harness = Harness::start(FakeApi::default(), Duration::from_secs(10)).await;
    let status = harness.relay.status();
    assert_eq!(status["telegram_chat"]["ok"], true);
    assert_eq!(status["threads"]["mode"], "discussion");
    assert_eq!(status["threads"]["group"], json!(GROUP));

    harness.ingest("firing", FIRST, "warning").await;
    let heads = harness.api.sent_to(CHANNEL);
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0]["parse_mode"], "HTML");
    assert_eq!(heads[0]["link_preview_options"]["is_disabled"], true);
    assert!(heads[0].get("reply_markup").is_none());
    assert!(text_of(&heads[0]).contains("<b>"));
    assert!(text_of(&heads[0]).contains("href=\"https://example.org/runbook\""));
    assert!(harness.api.sent_to(OWNER).is_empty());
    let head = heads[0]["message_id"].as_i64().unwrap_or(1);
    assert!(harness.forward(head, 900));
    harness.api.reset();

    harness.ingest("resolved", FIRST, "warning").await;
    let edits = harness.api.calls("editMessageText");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["chat_id"], json!(CHANNEL));
    assert_eq!(edits[0]["message_id"], json!(head));
    assert!(text_of(&edits[0]).contains("✅ решено"));
    assert!(text_of(&edits[0]).contains("🔄 обновлено"));
    let comments = harness.api.sent_to(GROUP);
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["reply_parameters"]["message_id"], json!(900));
    assert!(text_of(&comments[0]).contains(RESOLVED_TEXT));
    assert!(harness.api.sent_to(CHANNEL).is_empty());
    harness.api.reset();

    harness.ingest("firing", SECOND, "critical").await;
    assert!(
        harness.api.sent_to(CHANNEL).is_empty(),
        "same fingerprint keeps one head"
    );
    let comments = harness.api.sent_to(GROUP);
    assert_eq!(comments.len(), 1);
    assert!(text_of(&comments[0]).contains(REOPENED_TEXT));
    assert_eq!(
        harness.api.calls("editMessageText")[0]["message_id"],
        json!(head)
    );
    assert_eq!(harness.app_alerts(), 2, "the app session is unchanged");
}

#[tokio::test]
async fn a_channel_without_a_linked_group_gets_replies_to_the_head() {
    let api = FakeApi::default();
    api.no_group.store(true, Ordering::SeqCst);
    let mut harness = Harness::start(api, Duration::from_secs(10)).await;
    assert_eq!(harness.relay.status()["threads"]["mode"], "channel");
    assert_eq!(
        harness.relay.status()["threads"]["error"],
        agent_host::threads::NO_GROUP_TEXT
    );
    harness.ingest("firing", FIRST, "warning").await;
    let head = harness.api.sent_to(CHANNEL)[0]["message_id"]
        .as_i64()
        .unwrap_or(1);
    harness.api.reset();
    harness.ingest("resolved", FIRST, "warning").await;
    let replies = harness.api.sent_to(CHANNEL);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["reply_parameters"]["message_id"], json!(head));
    assert!(harness.api.sent_to(GROUP).is_empty());
}

#[tokio::test]
async fn a_group_the_bot_is_not_in_falls_back_to_the_channel() {
    let api = FakeApi::default();
    api.group_missing.store(true, Ordering::SeqCst);
    let mut harness = Harness::start(api, Duration::from_secs(10)).await;
    let status = harness.relay.status();
    assert_eq!(status["threads"]["mode"], "channel");
    assert_eq!(
        status["threads"]["error"],
        agent_host::threads::GROUP_UNREACHABLE_TEXT
    );
    harness.ingest("firing", FIRST, "warning").await;
    harness.api.reset();
    harness.ingest("resolved", FIRST, "warning").await;
    assert_eq!(harness.api.sent_to(CHANNEL).len(), 1);
    assert!(harness.api.sent_to(GROUP).is_empty());
}

#[tokio::test]
async fn a_missing_forwarded_copy_falls_back_to_a_channel_reply() {
    let mut harness = Harness::start(FakeApi::default(), Duration::from_millis(50)).await;
    harness.ingest("firing", FIRST, "warning").await;
    harness.api.reset();
    harness.ingest("resolved", FIRST, "warning").await;
    assert_eq!(harness.api.sent_to(CHANNEL).len(), 1);
    assert_eq!(
        harness.relay.status()["threads"]["error"],
        agent_host::threads::COPY_MISSING_TEXT
    );
}

#[tokio::test]
async fn a_comment_waits_for_the_forwarded_copy() {
    let mut harness = Harness::start(FakeApi::default(), Duration::from_secs(10)).await;
    harness.ingest("firing", FIRST, "warning").await;
    let head = harness.api.sent_to(CHANNEL)[0]["message_id"]
        .as_i64()
        .unwrap_or(1);
    harness.api.reset();
    let threads = Arc::clone(&harness.threads);
    let waiting = tokio::spawn(async move { threads.comment(CHANNEL, head, "late").await });
    tokio::task::yield_now().await;
    assert!(harness.forward(head, 901));
    assert_eq!(waiting.await.unwrap(), Some(ThreadMode::Discussion));
    assert_eq!(
        harness.api.sent_to(GROUP)[0]["reply_parameters"]["message_id"],
        json!(901)
    );
}

#[tokio::test]
async fn an_unreachable_channel_falls_back_to_the_owner_with_one_notice() {
    let api = FakeApi::default();
    api.channel_refuses.store(true, Ordering::SeqCst);
    let mut harness = Harness::start(api, Duration::from_millis(50)).await;
    harness.ingest("firing", FIRST, "warning").await;
    let owner = harness.api.sent_to(OWNER);
    assert_eq!(owner.len(), 2, "the alert and one notice");
    let notice = UNDELIVERED_TEXT.split('{').next().unwrap_or_default();
    assert!(owner.iter().any(|body| text_of(body).starts_with(notice)));
    assert_eq!(harness.relay.status()["telegram_chat"]["ok"], false);
    harness.api.reset();

    harness.ingest("firing", SECOND, "warning").await;
    let owner = harness.api.sent_to(OWNER);
    assert_eq!(
        owner.len(),
        1,
        "the comment in the owner chat, no second notice"
    );
    assert!(owner[0].get("reply_parameters").is_some());
    let edits = harness.api.calls("editMessageText");
    assert_eq!(edits[0]["chat_id"], json!(OWNER));
}

#[tokio::test]
async fn alerts_return_to_the_channel_and_a_new_failure_gives_a_new_notice() {
    let api = FakeApi::default();
    api.chat_missing.store(true, Ordering::SeqCst);
    let mut harness = Harness::start(api, Duration::from_millis(50)).await;
    harness.ingest("firing", FIRST, "warning").await;
    assert_eq!(
        harness.api.sent_to(OWNER).len(),
        2,
        "the alert and a notice"
    );
    assert!(harness.api.sent_to(CHANNEL).is_empty());

    harness.api.chat_missing.store(false, Ordering::SeqCst);
    tokio::time::sleep(RETRY).await;
    harness.api.reset();
    harness.ingest_as("b", "firing", FIRST, "warning").await;
    assert_eq!(harness.api.sent_to(CHANNEL).len(), 1);
    assert!(harness.api.sent_to(OWNER).is_empty());
    assert_eq!(harness.relay.status()["telegram_chat"]["ok"], true);

    harness.api.channel_refuses.store(true, Ordering::SeqCst);
    harness.api.reset();
    harness.ingest_as("c", "firing", FIRST, "warning").await;
    assert_eq!(
        harness.api.sent_to(OWNER).len(),
        2,
        "the alert and a fresh notice"
    );
    tokio::time::sleep(RETRY).await;
    harness.api.reset();
    harness.ingest_as("d", "firing", FIRST, "warning").await;
    assert_eq!(
        harness.api.sent_to(OWNER).len(),
        1,
        "the same failure gives no second notice"
    );
}

#[tokio::test]
async fn an_update_telegram_refused_is_delivered_later() {
    let mut harness = Harness::start(FakeApi::default(), Duration::from_millis(50)).await;
    harness.ingest("firing", FIRST, "warning").await;
    harness.api.down.store(true, Ordering::SeqCst);
    harness.ingest("resolved", FIRST, "warning").await;
    harness.api.down.store(false, Ordering::SeqCst);
    harness.api.reset();
    let resolved = |bodies: Vec<Value>| {
        bodies
            .iter()
            .filter(|body| text_of(body).contains(RESOLVED_TEXT))
            .count()
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while resolved(harness.api.sent_to(CHANNEL)) == 0 {
        assert!(tokio::time::Instant::now() < deadline, "not delivered");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(harness.api.calls("editMessageText").len(), 1);
    tokio::time::sleep(RETRY * 4).await;
    assert_eq!(resolved(harness.api.sent_to(CHANNEL)), 1);
}

#[tokio::test]
async fn a_restart_keeps_the_head_and_thread_mapping() {
    let mut harness = Harness::start(FakeApi::default(), Duration::from_secs(10)).await;
    harness.ingest("firing", FIRST, "warning").await;
    let head = harness.api.sent_to(CHANNEL)[0]["message_id"]
        .as_i64()
        .unwrap_or(1);
    assert!(harness.forward(head, 905));
    harness.stop.cancel();
    harness.api.reset();

    let (relay, _threads) = relay_for(
        &harness.client,
        &harness.store,
        Some(ChatRef::Id(CHANNEL)),
        Duration::from_secs(10),
    );
    relay.check().await;
    let message = harness
        .chat
        .page_for(
            Some(agent_host::conversations::ALERTS_SESSION),
            None,
            Some(10),
            true,
        )
        .unwrap()
        .messages
        .into_iter()
        .find(|message| message.kind == home_chat::model::Kind::Alert)
        .unwrap();
    let resolved = home_chat::model::Message {
        version: message.version + 1,
        ..message
    };
    relay.deliver(&resolved).await;
    assert_eq!(
        harness.api.calls("editMessageText")[0]["message_id"],
        json!(head)
    );
    assert_eq!(
        harness.api.sent_to(GROUP)[0]["reply_parameters"]["message_id"],
        json!(905)
    );
    assert!(harness.api.sent_to(CHANNEL).is_empty());
}

#[tokio::test]
async fn reload_moves_alerts_to_another_chat_without_a_restart() {
    let running = parse(&CHANNEL.to_string()).unwrap();
    let old = config_text(&CHANNEL.to_string());
    let new = config_text(&OTHER_CHANNEL.to_string());
    match decide(&running, &old, &new, parse(&OTHER_CHANNEL.to_string())) {
        Decision::Live { alerts_chat, .. } => {
            assert_eq!(alerts_chat, Some(ChatRef::Id(OTHER_CHANNEL)));
        }
        other => panic!("expected a live reload, got {other:?}"),
    }
    assert!(matches!(
        decide(
            &running,
            &old,
            &config_text("not a chat"),
            parse("not a chat")
        ),
        Decision::Invalid(_)
    ));

    let mut harness = Harness::start(FakeApi::default(), Duration::from_millis(50)).await;
    harness.relay.set_target(Some(ChatRef::Id(OTHER_CHANNEL)));
    assert_eq!(
        harness.relay.status()["telegram_chat"]["error"],
        agent_host::watch::text::CHAT_UNCHECKED_TEXT
    );
    assert_eq!(harness.relay.check().await, Some(OTHER_CHANNEL));
    harness.ingest("firing", FIRST, "warning").await;
    assert_eq!(harness.api.sent_to(OTHER_CHANNEL).len(), 1);
    assert!(harness.api.sent_to(CHANNEL).is_empty());
}

#[tokio::test]
async fn alerts_without_a_telegram_chat_stay_in_the_app() {
    let mut harness = Harness::start(FakeApi::default(), Duration::from_millis(50)).await;
    harness.relay.set_target(None);
    harness.api.reset();
    harness.ingest("firing", FIRST, "warning").await;
    assert!(harness.api.calls("sendMessage").is_empty());
    assert_eq!(harness.relay.status()["telegram_chat"], Value::Null);
}

#[test]
fn the_head_text_bolds_the_title_and_links_the_runbook() {
    let message = home_chat::model::Message {
        id: "m1".into(),
        session_id: "home-app".into(),
        seq: 1,
        version: 1,
        client_id: None,
        role: home_chat::model::Role::System,
        kind: home_chat::model::Kind::Alert,
        text: "🟠 DiskFull · warning\n▸ disk".into(),
        reply_to: None,
        status: home_chat::model::Status::Done,
        error: None,
        attachments: Vec::new(),
        transcript: None,
        alert: None,
        card: None,
        suggestions: Vec::new(),
        created_at: 0,
        updated_at: 0,
    };
    assert_eq!(telegram_text(&message), "**🟠 DiskFull · warning**\n▸ disk");
}
