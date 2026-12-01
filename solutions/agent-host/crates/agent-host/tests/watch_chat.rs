use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::InstanceConfig;
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::runner::{Event, FailureKind};
use agent_host::store::Store;
use agent_host::telegram::{Inbound, TelegramClient, TelegramDelivery, classify_with};
use agent_host::watch::{Delivery, Watches};
use axum::Json;
use axum::extract::{Path, State};
use axum::routing::post;
use home_chat::Chat;
use serde_json::{Value, json};

const OWNER: i64 = 4242;
const CHANNEL: i64 = -1_009_000_000_001;
const OTHER_CHANNEL: i64 = -1_009_000_000_002;
const START: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;

fn instance_dir() -> PathBuf {
    std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    )
}

fn config_text(state_dir: &std::path::Path, target: &str) -> String {
    config_with(state_dir, target, "")
}

fn config_with(state_dir: &std::path::Path, target: &str, extra: &str) -> String {
    format!(
        "instance: watch-chat-test
state_dir: {}
persona_file: persona.md
channels:
  telegram: {{ process: warm }}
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
  channel: telegram
watches:
  - id: digest
    schedule: 1d
    session_title: Digest
    prompt: Collect the digest.
    timeout: 1s
    telegram_chat: {target}
{extra}    actions:
      - id: explain
        label: Explain
        prompt: Explain this item.
",
        state_dir.display()
    )
}

#[derive(Default)]
struct FakeApi {
    calls: Mutex<Vec<(String, Value)>>,
    next_message: Mutex<i64>,
    chat_missing: AtomicBool,
    channel_refuses: AtomicBool,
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

fn refused() -> Json<Value> {
    Json(json!({ "ok": false, "error_code": 400, "description": "Bad Request: chat not found" }))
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
    let to_owner = body["chat_id"] == json!(OWNER);
    match method.as_str() {
        "getChat" if api.chat_missing.load(Ordering::SeqCst) => refused(),
        "getChat" => {
            let id = body["chat_id"].as_i64().unwrap_or(CHANNEL);
            Json(json!({ "ok": true, "result": { "id": id, "type": "channel" } }))
        }
        "sendMessage" if !to_owner && api.channel_refuses.load(Ordering::SeqCst) => Json(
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
    dir: tempfile::TempDir,
    runner: Arc<FakeRunner>,
    host: Arc<Host>,
    chat: Arc<Chat>,
    watches: Arc<Watches>,
    clock: Arc<AtomicI64>,
    api: Arc<FakeApi>,
}

impl Harness {
    async fn start(api: FakeApi) -> Self {
        Self::start_with(api, "").await
    }

    async fn start_with(api: FakeApi, extra: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = Arc::new(
            InstanceConfig::parse(
                &config_with(dir.path(), &CHANNEL.to_string(), extra),
                &std::fs::canonicalize(instance_dir()).unwrap(),
            )
            .unwrap(),
        );
        let runner = FakeRunner::new();
        let host = Arc::new(Host::new(
            config,
            Arc::clone(&runner) as Arc<dyn agent_host::Runner>,
            Arc::new(Store::in_memory().unwrap()),
        ));
        let chat = agent_host::conversations::start(
            &host,
            Arc::new(home_chat::store::Store::in_memory().unwrap()),
            None,
        )
        .unwrap();
        let clock = Arc::new(AtomicI64::new(START));
        let ticking = Arc::clone(&clock);
        let watches = Watches::start(
            Arc::clone(&host),
            Arc::clone(&chat),
            Arc::new(move || ticking.load(Ordering::SeqCst)),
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
        let _ = host
            .threads
            .set(agent_host::threads::Threads::with_copy_wait(
                Arc::clone(&client),
                Arc::clone(&host.store),
                Duration::from_millis(50),
            ));
        watches.set_delivery(Arc::new(TelegramDelivery::new(client, OWNER)) as Arc<dyn Delivery>);
        watches.check_targets().await;
        Self {
            dir,
            runner,
            host,
            chat,
            watches,
            clock,
            api,
        }
    }

    async fn run(&self, report: Option<&Value>) -> agent_host::watch::RunOutcome {
        match report {
            Some(report) => self.runner.script(FakeReply::Text(report.to_string())),
            None => self.runner.script(FakeReply::Events(vec![Event::failed(
                FailureKind::Agent,
                "runner exploded",
            )])),
        }
        let outcome = self.watches.run_now("digest").await.unwrap();
        self.clock.fetch_add(HOUR, Ordering::SeqCst);
        outcome
    }

    fn app_cards(&self) -> usize {
        self.chat
            .recent("watch-digest", 50)
            .unwrap()
            .iter()
            .filter(|message| message.card.is_some())
            .count()
    }
}

fn item(key: &str, summary: &str) -> Value {
    json!({
        "key": key,
        "title": format!("Digest {key}"),
        "summary": summary,
        "links": [{ "label": "Source", "url": "https://example.org/a" }],
        "status": "new",
    })
}

fn report(items: &[Value]) -> Value {
    json!({ "items": items, "notes": "" })
}

#[tokio::test]
async fn item_cards_go_to_the_chat_and_errors_go_to_the_owner() {
    let harness = Harness::start(FakeApi::default()).await;
    let status = harness.watches.chat_status("digest").unwrap();
    assert!(status.ok);
    assert_eq!(status.resolved, Some(CHANNEL));
    assert_eq!(harness.api.calls("getChat")[0]["chat_id"], json!(CHANNEL));

    let outcome = harness
        .run(Some(&report(&[item("a", "**Главное** _сегодня_")])))
        .await;
    assert_eq!(outcome.delivered, 1);
    let posted = harness.api.sent_to(CHANNEL);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0]["parse_mode"], "HTML");
    assert!(
        posted[0]["text"]
            .as_str()
            .unwrap()
            .contains("<b>Главное</b>")
    );
    assert_eq!(posted[0]["link_preview_options"]["is_disabled"], true);
    assert!(posted[0].get("reply_parameters").is_none());
    assert_eq!(
        posted[0]["reply_markup"]["inline_keyboard"],
        json!([[{ "text": "Explain", "callback_data": "watch:explain" }]])
    );
    assert!(harness.api.sent_to(OWNER).is_empty());
    assert_eq!(harness.app_cards(), 1, "the app session keeps the card");

    harness.api.reset();
    let failed = harness.run(None).await;
    assert!(!failed.failures.is_empty());
    assert!(harness.api.sent_to(CHANNEL).is_empty());
    assert_eq!(harness.api.sent_to(OWNER).len(), 1);

    let summary = harness.watches.post_summary("digest");
    summary(failed).await;
    assert!(harness.api.sent_to(CHANNEL).is_empty());
}

#[tokio::test]
async fn quiet_runs_post_nothing_anywhere() {
    let harness = Harness::start(FakeApi::default()).await;
    harness.api.reset();
    let outcome = harness.run(Some(&report(&[]))).await;
    assert_eq!(outcome.delivered, 0);
    assert!(outcome.failures.is_empty());
    assert!(harness.api.calls("sendMessage").is_empty());
    assert_eq!(harness.app_cards(), 0);
}

#[tokio::test]
async fn unavailable_chat_falls_back_to_the_owner_with_one_error_card() {
    let api = FakeApi::default();
    api.chat_missing.store(true, Ordering::SeqCst);
    let harness = Harness::start(api).await;
    let status = &harness.watches.statuses()[0];
    let chat = status.telegram_chat.as_ref().unwrap();
    assert!(!chat.ok);
    assert!(chat.error.as_deref().unwrap().contains("chat not found"));

    harness.run(Some(&report(&[item("a", "first")]))).await;
    assert!(harness.api.sent_to(CHANNEL).is_empty());
    let owner: Vec<String> = harness
        .api
        .sent_to(OWNER)
        .iter()
        .map(|body| body["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(owner.len(), 2, "{owner:?}");
    assert!(owner.iter().any(|text| text.contains("first")));
    assert!(
        owner
            .iter()
            .any(|text| text.contains(agent_host::watch::text::KIND_DELIVERY))
    );

    harness.api.reset();
    harness.run(Some(&report(&[item("b", "second")]))).await;
    let owner = harness.api.sent_to(OWNER);
    assert_eq!(owner.len(), 1, "the error card is not repeated");
    assert!(owner[0]["text"].as_str().unwrap().contains("second"));
    assert_eq!(
        harness.api.calls("getChat").len(),
        1,
        "an unavailable chat is checked again on each run"
    );

    harness.api.chat_missing.store(false, Ordering::SeqCst);
    harness.api.reset();
    harness.run(Some(&report(&[item("c", "third")]))).await;
    assert_eq!(harness.api.sent_to(CHANNEL).len(), 1);
    assert!(harness.api.sent_to(OWNER).is_empty());
    assert!(harness.watches.chat_status("digest").unwrap().ok);
}

#[tokio::test]
async fn refused_posts_fall_back_to_the_owner_for_the_run() {
    let api = FakeApi::default();
    api.channel_refuses.store(true, Ordering::SeqCst);
    let harness = Harness::start(api).await;
    assert!(harness.watches.chat_status("digest").unwrap().ok);

    harness
        .run(Some(&report(&[item("a", "first"), item("b", "second")])))
        .await;
    assert_eq!(
        harness.api.sent_to(CHANNEL).len(),
        1,
        "after the first refusal the run stays with the owner"
    );
    let owner = harness.api.sent_to(OWNER);
    assert_eq!(owner.len(), 3, "two cards and one error card");
    assert!(owner[0].get("reply_markup").is_some());
    let status = harness.watches.chat_status("digest").unwrap();
    assert!(!status.ok);
    assert_eq!(harness.app_cards(), 2);

    harness.api.reset();
    harness.run(Some(&report(&[item("c", "third")]))).await;
    assert_eq!(harness.api.sent_to(CHANNEL).len(), 1);
    assert_eq!(
        harness.api.sent_to(OWNER).len(),
        1,
        "no repeated error card"
    );
}

#[tokio::test]
async fn config_reload_moves_cards_to_the_new_chat() {
    let harness = Harness::start(FakeApi::default()).await;
    let next = InstanceConfig::parse(
        &config_text(harness.dir.path(), &OTHER_CHANNEL.to_string()),
        &std::fs::canonicalize(instance_dir()).unwrap(),
    )
    .unwrap();
    harness.watches.replace(next.watches.clone());
    assert!(harness.watches.chat_status("digest").is_none());
    harness.watches.check_targets().await;
    assert_eq!(
        harness.watches.chat_status("digest").unwrap().resolved,
        Some(OTHER_CHANNEL)
    );
    harness.api.reset();
    harness.run(Some(&report(&[item("a", "moved")]))).await;
    assert!(harness.api.sent_to(CHANNEL).is_empty());
    assert_eq!(harness.api.sent_to(OTHER_CHANNEL).len(), 1);
    assert_eq!(harness.watches.card_chats(), vec![OTHER_CHANNEL]);
}

#[tokio::test]
async fn long_cards_are_split_in_the_chat_with_buttons_on_the_last_part() {
    let harness = Harness::start(FakeApi::default()).await;
    let section = format!("**Раздел** {}", "слово & ".repeat(60));
    let long = std::iter::repeat_n(section, 12)
        .collect::<Vec<_>>()
        .join("\n");
    harness.api.reset();
    harness.run(Some(&report(&[item("long", &long)]))).await;
    let parts = harness.api.sent_to(CHANNEL);
    assert!(parts.len() > 1);
    for part in &parts[..parts.len() - 1] {
        assert!(part.get("reply_markup").is_none());
        assert!(part.get("reply_parameters").is_none());
    }
    assert!(parts.last().unwrap().get("reply_markup").is_some());
    assert!(harness.api.sent_to(OWNER).is_empty());
}

#[tokio::test]
async fn chat_cards_are_linked_for_owner_actions_only() {
    let harness = Harness::start(FakeApi::default()).await;
    harness.run(Some(&report(&[item("a", "first")]))).await;
    let posted = harness.api.sent_to(CHANNEL);
    assert_eq!(posted.len(), 1);
    let message = 1;
    let key = agent_host::cards::remote_key(&harness.host, CHANNEL, message).unwrap();
    assert!(key < 0);
    assert_eq!(
        agent_host::cards::remote_of(&harness.host, key),
        Some((CHANNEL, message))
    );
    let press = |from: i64, chat: i64| {
        json!({ "update_id": 1, "callback_query": {
            "id": "cb", "from": { "id": from }, "data": "watch:explain",
            "message": { "message_id": message, "chat": { "id": chat, "type": "channel" } },
        }})
    };
    let chats = harness.watches.card_chats();
    assert!(matches!(
        classify_with(&press(OWNER, CHANNEL), OWNER, &chats),
        Inbound::Action { chat: CHANNEL, .. }
    ));
    assert!(matches!(
        classify_with(&press(7, CHANNEL), OWNER, &chats),
        Inbound::Ignore
    ));
    assert!(matches!(
        classify_with(&press(OWNER, OTHER_CHANNEL), OWNER, &chats),
        Inbound::Ignore
    ));
}

#[tokio::test]
async fn threaded_items_comment_under_their_head_card() {
    let harness = Harness::start_with(FakeApi::default(), "    telegram_threads: true\n").await;
    let mut pending = item("ci", "build red");
    pending["status"] = json!("pending");
    pending["verdict"] = json!("investigating");
    harness.run(Some(&report(&[pending.clone()]))).await;
    let heads = harness.api.sent_to(CHANNEL);
    assert_eq!(heads.len(), 1);
    let head = 1;
    harness.api.reset();

    pending["verdict"] = json!("flaky test");
    harness.run(Some(&report(&[pending.clone()]))).await;
    let comments = harness.api.sent_to(CHANNEL);
    assert_eq!(comments.len(), 1, "a verdict change is one comment");
    assert_eq!(comments[0]["reply_parameters"]["message_id"], json!(head));
    assert!(comments[0].get("reply_markup").is_none());
    harness.api.reset();

    harness.run(Some(&report(&[pending.clone()]))).await;
    assert!(
        harness.api.sent_to(CHANNEL).is_empty(),
        "an unchanged verdict stays quiet"
    );

    pending["status"] = json!("done");
    harness.run(Some(&report(&[pending]))).await;
    let comments = harness.api.sent_to(CHANNEL);
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["reply_parameters"]["message_id"], json!(head));
    let edits = harness.api.calls("editMessageText");
    assert!(
        edits
            .iter()
            .any(|edit| edit["chat_id"] == json!(CHANNEL) && edit["message_id"] == json!(head))
    );
    assert!(harness.api.sent_to(OWNER).is_empty());
    assert!(harness.app_cards() >= 3, "the app session keeps every card");
}
