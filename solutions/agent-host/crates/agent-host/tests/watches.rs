use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::runner::{BoxFuture, Event, FailureKind};
use agent_host::store::Store;
use agent_host::telegram::{BotOptions, TelegramBot, TelegramClient, TelegramDelivery};
use agent_host::watch::{self, Card, Delivery, RunError, Watches, text};
use agent_host::{InstanceConfig, Runner};
use axum::Json;
use axum::extract::{Path, State};
use axum::routing::post;
use home_chat::Chat;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const OWNER: i64 = 4242;
const START: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;

fn instance_dir() -> PathBuf {
    std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    )
}

fn config_text(state_dir: &std::path::Path) -> String {
    format!(
        "instance: watch-test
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
  - id: inbox
    schedule: 30m
    session_title: Inbox watch
    prompt: Check the inbox for items that need the owner.
    model: small
    reasoning: low
    stale_after: 1d
    timeout: 1s
    tools: [\"mcp__notes__read\"]
    connectors: [\"mcp__account_mail__*\"]
    followup:
      after: 2h
      prompt: Re-check whether each pending item got an answer.
      reasoning: minimal
    actions:
      - id: draft
        label: Draft a reply
        prompt: Draft a reply to this item.
        confirm: true
        model: large
        reasoning: high
      - id: explain
        label: Explain
        prompt: Explain this item in two sentences.
",
        state_dir.display()
    )
}

#[derive(Default)]
struct Recorder {
    cards: Mutex<Vec<Card>>,
    escalations: Mutex<Vec<String>>,
    next: AtomicI64,
}

impl Delivery for Recorder {
    fn card<'a>(&'a self, card: &'a Card) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async move {
            self.cards.lock().unwrap().push(card.clone());
            Some(self.next.fetch_add(1, Ordering::SeqCst) + 100)
        })
    }

    fn escalate<'a>(&'a self, text: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.escalations.lock().unwrap().push(text.to_owned());
        })
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    runner: Arc<FakeRunner>,
    host: Arc<Host>,
    chat: Arc<Chat>,
    watches: Arc<Watches>,
    clock: Arc<AtomicI64>,
    recorder: Arc<Recorder>,
}

impl Harness {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = InstanceConfig::parse(
            &config_text(dir.path()),
            &std::fs::canonicalize(instance_dir()).unwrap(),
        )
        .unwrap();
        let config = Arc::new(config);
        let runner = FakeRunner::new();
        let dyn_runner: Arc<dyn Runner> = Arc::clone(&runner) as Arc<dyn Runner>;
        let host = Arc::new(Host::new(
            config,
            dyn_runner,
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
        let recorder = Arc::new(Recorder::default());
        watches.set_delivery(Arc::clone(&recorder) as Arc<dyn Delivery>);
        Self {
            _dir: dir,
            runner,
            host,
            chat,
            watches,
            clock,
            recorder,
        }
    }

    fn reply(&self, report: &Value) {
        self.runner.script(FakeReply::Text(report.to_string()));
    }

    fn advance(&self, millis: i64) {
        self.clock.fetch_add(millis, Ordering::SeqCst);
    }

    fn cards(&self) -> Vec<Card> {
        self.recorder.cards.lock().unwrap().clone()
    }

    fn escalations(&self) -> Vec<String> {
        self.recorder.escalations.lock().unwrap().clone()
    }

    fn last_prompt(&self) -> String {
        self.runner.prompts().last().cloned().unwrap_or_default()
    }
}

fn state_of(prompt: &str) -> Value {
    let line = prompt
        .lines()
        .find_map(|line| line.strip_prefix(text::STATE_HEADER))
        .unwrap_or_default();
    serde_json::from_str(line.trim()).unwrap_or_default()
}

fn stamp(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis)
        .unwrap()
        .to_string()
}

fn item(key: &str, status: &str) -> Value {
    json!({
        "key": key,
        "title": format!("Item {key}"),
        "summary": "Someone asked a question.",
        "verdict": "Needs an answer",
        "links": [{ "label": "Open", "url": "https://example.org/item" }],
        "status": status,
    })
}

#[tokio::test]
async fn watch_session_is_pinned_and_the_channel_carries_the_watch_tools() {
    let harness = Harness::start();
    let session = harness.chat.session("watch-inbox").unwrap();
    assert!(session.pinned);
    assert_eq!(session.kind, Some(home_chat::model::SessionKind::Watch));
    let channel = &harness.host.config.channels["watch-inbox"];
    assert!(channel.account_connectors);
    assert_eq!(channel.required_connectors, ["mcp__account_mail__*"]);
    assert!(harness.host.connectors.requires("watch-inbox"));
    assert_eq!(
        channel.process,
        agent_host::config::ProcessMode::Cold,
        "watch runs never keep warm processes"
    );
    assert!(channel.allow_tools.contains(&"mcp__notes__read".to_owned()));
    assert!(
        channel
            .allow_tools
            .contains(&"mcp__account_mail__*".to_owned())
    );
}

#[tokio::test]
async fn items_are_delivered_once_and_deduplicated_by_key() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [item("a", "new"), item("b", "done")], "notes": "" }));
    let first = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(first.delivered, 2);
    assert!(first.failures.is_empty());
    let cards = harness.cards();
    assert_eq!(cards.len(), 2);
    assert!(cards[0].text.starts_with("**Item a**\nNeeds an answer"));
    assert!(
        cards[0]
            .text
            .contains("Ссылки: [Open](https://example.org/item)")
    );
    assert_eq!(
        cards[0].actions,
        vec![
            ("draft".to_owned(), "Draft a reply".to_owned()),
            ("explain".to_owned(), "Explain".to_owned())
        ]
    );
    let posted = harness.chat.recent("watch-inbox", 10).unwrap();
    assert!(
        posted
            .iter()
            .any(|message| message.text.starts_with("**Item a**"))
    );

    harness.advance(HOUR);
    harness.reply(&json!({ "items": [item("a", "new"), item("b", "new"), item("c", "new")] }));
    let second = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(second.delivered, 1);
    assert_eq!(harness.cards().len(), 3);
    let prompt = harness.last_prompt();
    assert!(prompt.starts_with("Check the inbox"));
    assert!(
        !prompt.contains("Item a"),
        "delivered items are not echoed back"
    );
    assert!(state_of(&prompt).get("pending").is_none());
    assert!(prompt.contains(text::RESULT_CONTRACT));
    assert!(
        harness
            .host
            .store
            .get("watch-inbox-run-0")
            .unwrap()
            .is_none(),
        "run sessions are removed after the run"
    );
}

#[tokio::test]
async fn pending_items_are_followed_up_until_done() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [item("p", "pending")] }));
    let first = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!((first.delivered, first.pending), (1, 1));
    let original = 100;

    harness.advance(HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    let early = harness.last_prompt();
    assert!(state_of(&early)["pending"].get("p").is_some());
    assert!(state_of(&early).get("due").is_none());

    harness.advance(2 * HOUR);
    harness.reply(&json!({ "items": [item("p", "pending")] }));
    harness.watches.run_now("inbox").await.unwrap();
    let due = harness.last_prompt();
    assert_eq!(state_of(&due)["due"], json!(["p"]));
    assert!(due.contains("Re-check whether each pending item got an answer."));
    assert_eq!(
        harness.cards().len(),
        1,
        "a pending item is not re-delivered"
    );

    harness.advance(3 * HOUR);
    harness.reply(&json!({ "items": [item("p", "done")] }));
    let done = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!((done.updated, done.pending), (1, 0));
    let cards = harness.cards();
    let update = cards.last().unwrap();
    assert!(update.text.starts_with(text::DONE_MARK));
    assert_eq!(update.reply_to, Some(original));
    let status = harness.watches.statuses();
    assert_eq!(status[0].pending, 0);
    assert_eq!(status[0].runs, 4);
}

#[tokio::test]
async fn followup_due_from_the_runner_sets_the_next_check() {
    let harness = Harness::start();
    let mut pending = item("q", "pending");
    let due = jiff::Timestamp::from_millisecond(START + 10 * HOUR).unwrap();
    pending["followup_due"] = json!(due.to_string());
    harness.reply(&json!({ "items": [pending] }));
    harness.watches.run_now("inbox").await.unwrap();
    harness.advance(3 * HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    assert!(state_of(&harness.last_prompt()).get("due").is_none());
    harness.advance(8 * HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(state_of(&harness.last_prompt())["due"], json!(["q"]));
}

#[tokio::test]
async fn stale_pending_items_escalate_with_a_card() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [item("s", "pending")] }));
    harness.watches.run_now("inbox").await.unwrap();
    harness.advance(25 * HOUR);
    harness.reply(&json!({ "items": [] }));
    let outcome = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!((outcome.stale, outcome.pending), (1, 0));
    let cards = harness.cards();
    let stale = cards.last().unwrap();
    assert!(stale.text.starts_with(text::STALE_MARK));
    assert!(stale.text.contains("Item s"));
    assert_eq!(stale.reply_to, Some(100));
    harness.advance(HOUR);
    harness.reply(&json!({ "items": [item("s", "pending")] }));
    let again = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(again.delivered, 0, "a stale item is not delivered again");
}

#[tokio::test]
async fn failures_escalate_once_per_distinct_failure() {
    let harness = Harness::start();
    let auth = || FakeReply::Events(vec![Event::failed(FailureKind::Auth, "sign-in required")]);
    harness.runner.script(auth());
    let first = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(first.failures.len(), 1);
    harness.runner.script(auth());
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(
        harness.escalations().len(),
        1,
        "a repeated failure is not repeated"
    );
    assert!(harness.escalations()[0].contains(text::KIND_RUNNER));
    assert!(harness.escalations()[0].contains("sign-in required"));

    harness
        .runner
        .script(FakeReply::Text("I could not decide.".to_owned()));
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(harness.escalations().len(), 2);
    assert!(harness.escalations()[1].contains(text::KIND_UNPARSABLE));

    harness.runner.script(FakeReply::Hang);
    harness.watches.run_now("inbox").await.unwrap();
    assert!(harness.escalations()[2].contains(text::KIND_TIMEOUT));

    harness.runner.script(FakeReply::Events(vec![
        Event::McpStatus {
            server: "account mail".to_owned(),
            status: agent_host::McpAuth::NeedsAuth,
        },
        Event::McpStatus {
            server: "unrelated".to_owned(),
            status: agent_host::McpAuth::NeedsAuth,
        },
        Event::ToolDenied {
            name: "mcp__other__write".to_owned(),
        },
        Event::Completed {
            text: json!({ "items": [], "problems": [{ "kind": "tool_missing", "detail": "calendar tool" }] }).to_string(),
            usage: None,
        },
    ]));
    let mixed = harness.watches.run_now("inbox").await.unwrap();
    let kinds: Vec<_> = mixed.failures.iter().map(|failure| failure.kind).collect();
    assert_eq!(kinds.len(), 3, "{kinds:?}");
    let escalations = harness.escalations();
    assert!(escalations[3].contains(text::KIND_NEEDS_AUTH));
    assert!(escalations[3].contains("account mail"));
    assert!(escalations.iter().all(|text| !text.contains("unrelated")));
    assert!(escalations[4].contains("mcp__other__write"));
    assert!(escalations[5].contains("calendar tool"));
    let status = &harness.watches.statuses()[0];
    assert!(status.last_error.is_some());

    harness.reply(&json!({ "items": [] }));
    let healthy = harness.watches.run_now("inbox").await.unwrap();
    assert!(healthy.failures.is_empty());
    assert!(harness.watches.statuses()[0].last_error.is_none());
    harness.runner.script(auth());
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(
        harness.escalations().len(),
        7,
        "a failure that returns after recovery escalates again"
    );
    let posted = harness.chat.recent("watch-inbox", 20).unwrap();
    assert!(
        posted
            .iter()
            .any(|message| message.text.contains(text::KIND_RUNNER))
    );
}

#[tokio::test]
async fn unknown_and_concurrent_runs_are_refused() {
    let harness = Harness::start();
    assert!(matches!(
        harness.watches.run_now("missing").await,
        Err(RunError::Unknown)
    ));
    harness.runner.script(FakeReply::Hang);
    let watches = Arc::clone(&harness.watches);
    let running = tokio::spawn(async move { watches.run_now("inbox").await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(matches!(
        harness.watches.run_now("inbox").await,
        Err(RunError::Busy)
    ));
    assert!(running.await.unwrap().is_ok());
}

#[tokio::test]
async fn buttons_and_replies_route_into_the_watch_session_with_the_item() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [item("r", "new")] }));
    harness.watches.run_now("inbox").await.unwrap();
    let draft = harness.watches.action_turn(100, "draft").unwrap();
    assert_eq!(draft.session, "watch-inbox");
    assert_eq!(draft.label, "Draft a reply");
    assert!(draft.text.starts_with("Draft a reply to this item."));
    assert!(draft.text.contains("\"key\": \"r\""));
    assert!(draft.text.ends_with(text::CONFIRM_RULE));
    let explain = harness.watches.action_turn(100, "explain").unwrap();
    assert!(!explain.text.contains(text::CONFIRM_RULE));
    assert!(harness.watches.action_turn(100, "missing").is_none());
    assert!(harness.watches.action_turn(999, "draft").is_none());
    let reply = harness.watches.reply_turn(100, "is it urgent?").unwrap();
    assert_eq!(reply.session, "watch-inbox");
    assert!(reply.text.contains("\"title\": \"Item r\""));
    assert!(reply.text.ends_with("is it urgent?"));
}

#[derive(Default)]
struct FakeApi {
    updates: Mutex<VecDeque<Value>>,
    calls: Mutex<Vec<(String, Value)>>,
    next_message: Mutex<i64>,
    rejects_markup: bool,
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
}

async fn bot_api(
    State(api): State<Arc<FakeApi>>,
    Path((_bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    if method == "getUpdates" {
        let ready: Vec<Value> = api.updates.lock().unwrap().drain(..).collect();
        if ready.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        return Json(json!({ "ok": true, "result": ready }));
    }
    if api.rejects_markup && body["parse_mode"] == "HTML" {
        api.calls.lock().unwrap().push((method, body));
        return Json(json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: can't parse entities: unsupported start tag",
        }));
    }
    let result = if method == "sendMessage" {
        let mut next = api.next_message.lock().unwrap();
        *next += 1;
        json!({ "message_id": *next })
    } else {
        json!(true)
    };
    api.calls.lock().unwrap().push((method, body));
    Json(json!({ "ok": true, "result": result }))
}

async fn eventually(check: impl Fn() -> bool) {
    for _ in 0..250 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condition not reached");
}

#[tokio::test]
async fn telegram_cards_carry_buttons_that_only_the_owner_can_press() {
    let harness = Harness::start();
    let api = Arc::new(FakeApi::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = axum::Router::new()
        .route("/{bot}/{method}", post(bot_api))
        .with_state(Arc::clone(&api));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = TelegramClient::new(&base, "TEST-TOKEN", None, Duration::ZERO).unwrap();
    let bot = TelegramBot::new(
        client,
        Arc::clone(&harness.host),
        Arc::clone(&harness.chat),
        BotOptions {
            owner: OWNER,
            channel: "telegram".to_owned(),
            commands: Vec::new(),
            runner_commands: Vec::new(),
            quote_context: true,
            poll_timeout: Duration::ZERO,
            edit_interval: Duration::ZERO,
        },
    );
    harness
        .watches
        .set_delivery(Arc::new(TelegramDelivery::new(bot.client(), OWNER)));
    let bot = bot.with_watches(Arc::clone(&harness.watches));
    let stop = CancellationToken::new();
    tokio::spawn(bot.run(stop.clone()));

    harness.reply(&json!({ "items": [item("t", "new")] }));
    harness.watches.run_now("inbox").await.unwrap();
    let sent = api.calls("sendMessage");
    let card = sent
        .iter()
        .find(|body| body["reply_markup"].is_object())
        .unwrap();
    assert_eq!(card["chat_id"], OWNER);
    assert_eq!(
        card["reply_markup"]["inline_keyboard"][0][0],
        json!({ "text": "Draft a reply", "callback_data": "watch:draft" })
    );
    let card_id = 1;

    let press = |id: &str, from: i64, data: &str| {
        json!({
            "update_id": 10,
            "callback_query": {
                "id": id,
                "from": { "id": from },
                "data": data,
                "message": { "message_id": card_id, "chat": { "id": OWNER, "type": "private" } },
            },
        })
    };
    let prompts_before = harness.runner.prompts().len();
    api.updates
        .lock()
        .unwrap()
        .push_back(press("stranger", 7, "watch:draft"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(harness.runner.prompts().len(), prompts_before);
    assert!(api.calls("answerCallbackQuery").is_empty());

    api.updates
        .lock()
        .unwrap()
        .push_back(press("owner-1", OWNER, "watch:draft"));
    eventually(|| harness.runner.prompts().len() > prompts_before).await;
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(prompt.contains("Draft a reply to this item."));
    assert!(prompt.contains(text::CONFIRM_RULE));
    let answered = api.calls("answerCallbackQuery");
    assert_eq!(answered[0]["callback_query_id"], "owner-1");
    eventually(|| {
        harness
            .chat
            .recent("watch-inbox", 20)
            .unwrap()
            .iter()
            .any(|message| message.text == "Draft a reply")
    })
    .await;
    assert!(
        harness
            .chat
            .recent("watch-inbox", 20)
            .unwrap()
            .iter()
            .filter(|message| message.role == home_chat::model::Role::User)
            .all(|message| !message.text.contains("\"key\""))
    );

    let before_reply = harness.runner.prompts().len();
    api.updates.lock().unwrap().push_back(json!({
        "update_id": 11,
        "message": {
            "message_id": 50,
            "chat": { "id": OWNER, "type": "private" },
            "from": { "id": OWNER, "is_bot": false },
            "text": "who sent it?",
            "reply_to_message": { "message_id": card_id, "text": "Item t" },
        },
    }));
    eventually(|| harness.runner.prompts().len() > before_reply).await;
    let reply_prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(reply_prompt.contains("\"key\": \"t\""));
    assert!(reply_prompt.ends_with("who sent it?"));

    api.updates.lock().unwrap().push_back(json!({
        "update_id": 12,
        "message": {
            "message_id": 51,
            "chat": { "id": OWNER, "type": "private" },
            "from": { "id": OWNER, "is_bot": false },
            "text": "/watch",
        },
    }));
    eventually(|| {
        api.calls("sendMessage").iter().any(|body| {
            body["text"]
                .as_str()
                .is_some_and(|text| text.starts_with(text::LIST_HEADER))
        })
    })
    .await;
    stop.cancel();
}

async fn delivery_with(api: &Arc<FakeApi>) -> TelegramDelivery {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = axum::Router::new()
        .route("/{bot}/{method}", post(bot_api))
        .with_state(Arc::clone(api));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = TelegramClient::new(&base, "TEST-TOKEN", None, Duration::ZERO).unwrap();
    TelegramDelivery::new(Arc::new(client), OWNER)
}

fn digest_card(summary: &str) -> Card {
    let item: agent_host::watch::Item = serde_json::from_value(json!({
        "key": "rm",
        "title": "Release <train> & builds",
        "verdict": "Needs review",
        "summary": summary,
        "links": [
            { "label": "ABC-42", "url": "https://tracker.example.org/ABC-42" },
            { "label": "PR 7", "url": "https://git.example.org/pr/7?a=1&b=2" },
        ],
    }))
    .unwrap();
    Card {
        watch: "digest".to_owned(),
        key: "rm".to_owned(),
        text: agent_host::watch::card_text(&item, None),
        actions: vec![("draft".to_owned(), "Draft a reply".to_owned())],
        reply_to: Some(7),
        view: home_chat::model::Card::default(),
        chat: None,
    }
}

#[tokio::test]
async fn telegram_cards_are_sent_as_html_with_inline_links_and_no_previews() {
    let api = Arc::new(FakeApi::default());
    let delivery = delivery_with(&api).await;
    let card = digest_card("**Сборка** упала: _flaky_ `test_a`\n- первый пункт");
    assert_eq!(delivery.card(&card).await, Some(1));
    let sent = api.calls("sendMessage");
    assert_eq!(sent.len(), 1);
    let body = &sent[0];
    assert_eq!(body["parse_mode"], "HTML");
    assert_eq!(body["link_preview_options"]["is_disabled"], true);
    assert_eq!(body["reply_parameters"]["message_id"], 7);
    assert_eq!(
        body["text"],
        "<b>Release &lt;train&gt; &amp; builds</b>\nNeeds review\n\n<b>Сборка</b> упала: <i>flaky</i> <code>test_a</code>\n• первый пункт\n\nСсылки: <a href=\"https://tracker.example.org/ABC-42\">ABC-42</a> · <a href=\"https://git.example.org/pr/7?a=1&amp;b=2\">PR 7</a>"
    );
    assert!(body["reply_markup"]["inline_keyboard"].is_array());
}

#[tokio::test]
async fn rejected_markup_is_resent_as_the_same_text_in_plain() {
    let api = Arc::new(FakeApi {
        rejects_markup: true,
        ..FakeApi::default()
    });
    let delivery = delivery_with(&api).await;
    let card = digest_card("**Сборка** упала");
    assert_eq!(delivery.card(&card).await, Some(1));
    let sent = api.calls("sendMessage");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["parse_mode"], "HTML");
    assert!(sent[1].get("parse_mode").is_none());
    assert_eq!(
        sent[1]["text"],
        "Release <train> & builds\nNeeds review\n\nСборка упала\n\nСсылки: ABC-42 · PR 7"
    );
    assert_eq!(sent[1]["reply_markup"], sent[0]["reply_markup"]);
}

#[tokio::test]
async fn long_cards_split_on_sections_and_keep_buttons_on_the_last_part() {
    let api = Arc::new(FakeApi::default());
    let delivery = delivery_with(&api).await;
    let section = format!("**Раздел** {}", "слово & ".repeat(60));
    let card = digest_card(&[section.trim_end(); 12].join("\n\n"));
    let last = delivery.card(&card).await.unwrap();
    let sent = api.calls("sendMessage");
    assert!(sent.len() > 1);
    assert_eq!(last, i64::try_from(sent.len()).unwrap());
    for (index, body) in sent.iter().enumerate() {
        let text = body["text"].as_str().unwrap();
        assert!(text.chars().count() <= 4096);
        assert_eq!(text.matches("<b>").count(), text.matches("</b>").count());
        assert_eq!(body["reply_markup"].is_object(), index == sent.len() - 1);
        assert_eq!(body["reply_parameters"].is_object(), index == 0);
    }
}

const ENVELOPE_BEFORE_BYTES: usize = 4510;

#[tokio::test]
async fn the_prompt_envelope_is_compact() {
    let harness = Harness::start();
    for batch in 0..6 {
        let mut items: Vec<Value> = (0..50)
            .map(|n| item(&format!("item-{batch}-{n:02}"), "new"))
            .collect();
        if batch == 5 {
            for pending in items.iter_mut().take(3) {
                pending["status"] = json!("pending");
            }
        }
        harness.reply(&json!({ "items": items }));
        harness.watches.run_now("inbox").await.unwrap();
    }
    harness.advance(3 * HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    let prompt = harness.last_prompt();
    let envelope = prompt
        .replace("Check the inbox for items that need the owner.", "")
        .replace("Re-check whether each pending item got an answer.", "");
    println!(
        "envelope bytes: before {ENVELOPE_BEFORE_BYTES}, after {}",
        envelope.len()
    );
    assert!(
        envelope.len() * 3 < ENVELOPE_BEFORE_BYTES,
        "{}",
        envelope.len()
    );
    assert!(!envelope.contains("item-0-00"), "seen keys stay host-side");
    let state = state_of(&prompt);
    assert_eq!(state["pending"].as_object().unwrap().len(), 3);
    assert_eq!(state["due"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn cache_entries_live_until_they_expire() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [], "cache": {
        "shift": { "value": { "ends": "18:00" }, "expires_at": stamp(START + 2 * HOUR) },
        "team": { "value": ["a", "b"], "expires_at": stamp(START + 5 * HOUR) },
        "old": { "value": 1, "expires_at": stamp(START - HOUR) },
        "broken": { "value": 1 },
    }}));
    harness.watches.run_now("inbox").await.unwrap();
    harness.advance(HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    let cache = state_of(&harness.last_prompt())["cache"].clone();
    assert_eq!(
        cache,
        json!({ "shift": { "ends": "18:00" }, "team": ["a", "b"] })
    );
    harness.advance(2 * HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    let cache = state_of(&harness.last_prompt())["cache"].clone();
    assert_eq!(
        cache,
        json!({ "team": ["a", "b"] }),
        "unreturned entries stay until expiry"
    );
    harness.advance(3 * HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    assert!(state_of(&harness.last_prompt()).get("cache").is_none());
    assert!(harness.watches.state("inbox").cache.is_empty());
}

#[test]
fn a_long_summary_is_shortened_and_the_draft_stays_whole() {
    let draft = "d".repeat(1000);
    let mut long = item("a", "new");
    long["summary"] = json!("s".repeat(5000));
    long["reply"] = json!({ "target": "thread 42", "draft": draft });
    let long: watch::Item = serde_json::from_value(long).unwrap();
    let shown = watch::card_text(&long, None);
    assert!(shown.contains(&draft));
    assert!(shown.contains("https://example.org/item"));
    assert!(shown.chars().count() <= 3800, "{}", shown.chars().count());
}

#[tokio::test]
async fn items_over_the_limit_come_with_the_next_run() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [], "cursor": "old" }));
    harness.watches.run_now("inbox").await.unwrap();
    let items: Vec<Value> = (0..60).map(|n| item(&format!("k{n}"), "new")).collect();
    let report = json!({ "items": items, "cursor": "fresh" });
    harness.reply(&report);
    let cut = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(cut.delivered, 50);
    assert_eq!(cut.failures.len(), 1);
    harness.reply(&report);
    let rest = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(state_of(&harness.last_prompt())["cursor"], "old");
    assert_eq!(rest.delivered, 10);
    assert!(rest.failures.is_empty());
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(state_of(&harness.last_prompt())["cursor"], "fresh");
}

#[tokio::test]
async fn the_cursor_round_trips() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [], "cursor": "msg-41" }));
    harness.watches.run_now("inbox").await.unwrap();
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(state_of(&harness.last_prompt())["cursor"], "msg-41");
    harness.reply(&json!({ "items": [], "cursor": "msg-57" }));
    harness.watches.run_now("inbox").await.unwrap();
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(state_of(&harness.last_prompt())["cursor"], "msg-57");
}

#[tokio::test]
async fn sleep_until_holds_scheduled_runs_but_not_manual_or_due_followups() {
    let harness = Harness::start();
    harness
        .reply(&json!({ "items": [item("p", "pending")], "sleep_until": stamp(START + 6 * HOUR) }));
    harness.watches.run_now("inbox").await.unwrap();
    let status = &harness.watches.statuses()[0];
    assert_eq!(
        status.sleep_until.as_deref(),
        Some(stamp(START + 6 * HOUR).as_str())
    );
    assert_eq!(
        status.next_run.as_deref(),
        Some(stamp(START + 2 * HOUR).as_str())
    );
    let calls = harness.runner.prompts().len();

    harness.advance(HOUR);
    let idle = harness.watches.run_scheduled("inbox").await.unwrap();
    assert!(idle.skipped);
    assert_eq!(
        harness.runner.prompts().len(),
        calls,
        "no runner call when nothing is due"
    );

    harness.advance(2 * HOUR);
    harness.reply(&json!({ "items": [item("p", "pending")] }));
    let followup = harness.watches.run_scheduled("inbox").await.unwrap();
    assert!(!followup.skipped);
    let prompt = harness.last_prompt();
    assert!(
        prompt.starts_with("Re-check whether"),
        "a sleeping watch runs only its follow-up"
    );
    assert!(!prompt.contains("Check the inbox"));
    assert_eq!(state_of(&prompt)["due"], json!(["p"]));
    assert!(
        harness.watches.state("inbox").sleeping(START + 3 * HOUR),
        "follow-ups keep the sleep"
    );

    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("inbox").await.unwrap();
    assert!(
        harness.last_prompt().starts_with("Check the inbox"),
        "manual runs ignore sleep"
    );
    assert!(
        harness.watches.state("inbox").sleep_until.is_none(),
        "a poll without sleep_until wakes"
    );
}

#[tokio::test]
async fn sleep_until_is_bounded_by_max_sleep() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [], "sleep_until": stamp(START + 100 * HOUR) }));
    harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(
        harness.watches.state("inbox").sleep_until,
        Some(START + 24 * HOUR)
    );
}

#[tokio::test]
async fn each_phase_runs_in_its_tuned_channel() {
    let harness = Harness::start();
    let channels = &harness.host.config.channels;
    let poll = &channels["watch-inbox.poll"];
    assert_eq!(
        (poll.model.as_deref(), poll.reasoning.as_deref()),
        (Some("small"), Some("low"))
    );
    let followup = &channels["watch-inbox.followup"];
    assert_eq!(
        (followup.model.as_deref(), followup.reasoning.as_deref()),
        (None, Some("minimal"))
    );
    let draft = &channels["watch-inbox.action.draft"];
    assert_eq!(
        (draft.model.as_deref(), draft.reasoning.as_deref()),
        (Some("large"), Some("high"))
    );
    assert!(!channels.contains_key("watch-inbox.action.explain"));
    assert_eq!(channels["watch-inbox"].model, None);

    harness
        .reply(&json!({ "items": [item("p", "pending")], "sleep_until": stamp(START + 6 * HOUR) }));
    harness.watches.run_now("inbox").await.unwrap();
    harness.advance(3 * HOUR);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_scheduled("inbox").await.unwrap();
    assert_eq!(
        harness.runner.channels(),
        vec![
            "watch-inbox.poll".to_owned(),
            "watch-inbox.followup".to_owned()
        ]
    );
    let button = harness.watches.action_turn(100, "draft").unwrap();
    let _created = harness.host.store.create("watch-inbox", "test", None);
    let mut events = harness
        .host
        .turn(
            "watch-inbox",
            "watch-inbox",
            agent_host::runner::TurnInput {
                channel: button.channel,
                ..agent_host::runner::TurnInput::text("draft")
            },
            &json!("draft"),
        )
        .await
        .unwrap();
    while events.recv().await.is_some() {}
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some("watch-inbox.action.draft"),
        "the button turn runs with the action tuning"
    );
    let mut vars = std::collections::BTreeMap::new();
    draft.insert_model_vars(Some(&"default".to_owned()), &mut vars);
    assert_eq!(
        (vars["model"].as_str(), vars["reasoning"].as_str()),
        ("large", "high")
    );
    let mut vars = std::collections::BTreeMap::new();
    followup.insert_model_vars(Some(&"default".to_owned()), &mut vars);
    assert_eq!(
        (vars["model"].as_str(), vars["reasoning"].as_str()),
        ("default", "minimal")
    );
}

#[tokio::test]
async fn a_proposed_reply_is_sent_only_by_the_button_with_the_exact_draft() {
    use agent_host::watch::{EDIT_ACTION, Pressed, SEND_ACTION, SKIP_ACTION};
    let harness = Harness::start();
    let mut proposal = item("q", "new");
    proposal["reply"] = json!({ "target": "thread 42", "draft": "Yes, on Friday." });
    harness.reply(&json!({ "items": [proposal, item("plain", "new")] }));
    harness.watches.run_now("inbox").await.unwrap();
    let cards = harness.cards();
    assert!(cards[0].text.contains("thread 42"));
    assert!(cards[0].text.ends_with("_Yes, on Friday._"));
    let ids: Vec<&str> = cards[0].actions.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        ids,
        ["draft", "explain", SEND_ACTION, EDIT_ACTION, SKIP_ACTION]
    );
    assert_eq!(cards[1].actions.len(), 2, "no reply, no reply buttons");
    assert!(
        harness.watches.press(101, SEND_ACTION).is_none(),
        "an item without a reply has nothing to send"
    );
    assert_eq!(harness.runner.prompts().len(), 1, "no turn before a press");

    assert_eq!(harness.watches.press(100, EDIT_ACTION), Some(Pressed::Edit));
    assert!(harness.watches.begin_edit(100, 150));
    assert!(harness.watches.replace_draft(150, "Yes, on Monday.").await);
    let edited = harness.cards().last().cloned().unwrap();
    assert_eq!(edited.reply_to, Some(100));
    assert!(edited.text.ends_with("_Yes, on Monday._"));
    assert!(
        !harness.watches.replace_draft(150, "again").await,
        "one edit per press"
    );

    let Some(Pressed::Turn(turn)) = harness.watches.press(102, SEND_ACTION) else {
        panic!("send must start a turn");
    };
    assert_eq!(turn.session, "watch-inbox");
    assert!(turn.text.starts_with(text::SEND_RULE));
    assert!(
        turn.text
            .contains("{\"target\":\"thread 42\",\"text\":\"Yes, on Monday.\"}")
    );
    assert!(matches!(
        harness.watches.press(100, SEND_ACTION),
        Some(Pressed::Notice(notice)) if notice == text::CLOSED_REPLY_TEXT
    ));
    let _created = harness.host.store.create("watch-inbox", "test", None);
    let mut events = harness
        .host
        .turn(
            "watch-inbox",
            "watch-inbox",
            agent_host::runner::TurnInput {
                channel: turn.channel.clone(),
                ..agent_host::runner::TurnInput::text(turn.text.clone())
            },
            &json!(turn.text),
        )
        .await
        .unwrap();
    while events.recv().await.is_some() {}
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some("watch-inbox.action.reply"),
        "the send turn runs in the only channel that may hold write grants"
    );
    assert!(matches!(
        harness.watches.press(100, SKIP_ACTION),
        Some(Pressed::Notice(notice)) if notice == text::CLOSED_REPLY_TEXT
    ));
}
