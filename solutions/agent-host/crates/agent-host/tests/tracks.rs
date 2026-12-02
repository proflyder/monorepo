use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::runner::BoxFuture;
use agent_host::store::Store;
use agent_host::telegram::{BotOptions, TelegramBot, TelegramClient, TelegramDelivery};
use agent_host::tracks::{self, ReplyState, Track, TrackReply, TrackStatus, TrackStore, Tracks};
use agent_host::watch::{self, Card, Delivery, Pressed, Watches};
use agent_host::{InstanceConfig, Runner};
use axum::Json;
use axum::extract::{Path, State};
use axum::routing::post;
use home_chat::Chat;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const OWNER: i64 = 4242;
const TOKEN: &str = "tracks-test-token";

fn instance_dir() -> PathBuf {
    std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    )
}

const REFRESH_WATCH: &str = "  - id: tracks-refresh
    schedule: 1h
    session_title: Tracks refresh
    prompt: Refresh the tracks.
    session: tracks
    model: small
    actions:
      - { id: explain, label: Explain, prompt: Explain it. }
";

fn config_text(state_dir: &std::path::Path) -> String {
    format!(
        "instance: tracks-test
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
tracks:
  listen: 127.0.0.1:0
  session_title: Tracks
  connectors: [\"mcp__account_chat__*\"]
  future_field: ignored
write_tools:
  deny: [\"mcp__account_chat__send_*\"]
  allow_in:
    action:reply: [\"mcp__account_chat__send_*\"]
watches:
  - id: inbox
    schedule: 30m
    session_title: Inbox watch
    prompt: Check the inbox.
",
        state_dir.display()
    )
}

#[derive(Default)]
struct Recorder {
    cards: Mutex<Vec<Card>>,
    messages: Mutex<Vec<String>>,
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
            self.messages.lock().unwrap().push(text.to_owned());
        })
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    runner: Arc<FakeRunner>,
    host: Arc<Host>,
    chat: Arc<Chat>,
    watches: Arc<Watches>,
    tracks: Arc<Tracks>,
    recorder: Arc<Recorder>,
}

impl Harness {
    fn start() -> Self {
        Self::start_with("")
    }

    fn start_with(extra_watches: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = InstanceConfig::parse(
            &format!("{}{extra_watches}", config_text(dir.path())),
            &std::fs::canonicalize(instance_dir()).unwrap(),
        )
        .unwrap();
        assert!(
            config
                .ignored_fields
                .contains(&"tracks.future_field".to_owned())
        );
        tracks::register(&mut config, TOKEN);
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
        let clock: watch::Clock = Arc::new(|| 1_800_000_000_000);
        let watches =
            Watches::start(Arc::clone(&host), Arc::clone(&chat), Arc::clone(&clock)).unwrap();
        let tracks = Tracks::with_store(
            Arc::clone(&host),
            Arc::clone(&chat),
            TrackStore::in_memory().unwrap(),
            TOKEN.to_owned(),
            clock,
        )
        .unwrap();
        let _first = host.tracks.set(Arc::clone(&tracks));
        let _watches = host.watches.set(Arc::clone(&watches));
        let recorder = Arc::new(Recorder::default());
        watches.set_delivery(Arc::clone(&recorder) as Arc<dyn Delivery>);
        tracks.set_delivery(Arc::clone(&recorder) as Arc<dyn Delivery>);
        Self {
            _dir: dir,
            runner,
            host,
            chat,
            watches,
            tracks,
            recorder,
        }
    }

    fn cards(&self) -> Vec<Card> {
        self.recorder.cards.lock().unwrap().clone()
    }

    async fn call(&self, name: &str, args: Value) -> Value {
        self.tracks.call_tool(name, &args).await.unwrap()
    }

    async fn run_in(&self, session: &str, channel: &str) -> String {
        let _created = self.host.store.create(session, "test", None);
        let mut events = self
            .host
            .turn(
                session,
                channel,
                agent_host::runner::TurnInput::text("go"),
                &json!("go"),
            )
            .await
            .unwrap();
        while events.recv().await.is_some() {}
        self.runner.channels().last().cloned().unwrap_or_default()
    }
}

#[tokio::test]
async fn the_session_and_channels_exist_and_every_channel_may_use_the_track_tools() {
    let harness = Harness::start();
    let session = harness.chat.session(tracks::SESSION).unwrap();
    assert!(session.pinned);
    assert_eq!(session.title.as_deref(), Some("Tracks"));
    let config = &harness.host.config;
    assert!(config.channels[tracks::CHANNEL].account_connectors);
    assert!(config.mcp_servers[tracks::SERVER].builtin);
    let policies = agent_host::policy::resolve(config, &[]).unwrap();
    for name in ["telegram", "app", "watch-inbox", tracks::CHANNEL] {
        assert!(policies[name].allows("mcp__tracks__track_upsert"), "{name}");
        assert!(
            policies[name]
                .mcp_servers
                .iter()
                .any(|server| server == tracks::SERVER),
            "{name}"
        );
        assert!(
            !policies[name].allows("mcp__account_chat__send_message"),
            "{name}"
        );
    }
    assert!(policies[tracks::REPLY_CHANNEL].allows("mcp__account_chat__send_message"));
}

#[tokio::test]
async fn tools_create_update_note_and_close_tracks() {
    let harness = Harness::start();
    let created = harness
        .call(
            "track_upsert",
            json!({ "title": "Release sign-off", "status": "waiting_others", "sources": ["mail-7"],
                    "links": [{ "label": "Doc", "url": "https://example.org/doc" }] }),
        )
        .await;
    assert_eq!(created["created"], true);
    assert_eq!(created["track"]["id"], "t1");
    let same = harness
        .call(
            "track_upsert",
            json!({ "sources": ["mail-7"], "next_step": "Ping the reviewer" }),
        )
        .await;
    assert_eq!(same["created"], false);
    assert_eq!(same["track"]["status"], "waiting_others");
    harness
        .call(
            "track_note",
            json!({ "id": "t1", "note": "reviewer is out" }),
        )
        .await;
    let listed = harness.call("track_list", json!({})).await;
    assert_eq!(listed["tracks"][0]["history"][0]["text"], "reviewer is out");
    assert!(
        harness
            .tracks
            .call_tool("track_upsert", &json!({ "status": "later" }))
            .await
            .unwrap_err()
            .contains("unknown status")
    );
    harness
        .call("track_close", json!({ "id": "t1", "note": "signed" }))
        .await;
    assert_eq!(
        harness.call("track_list", json!({})).await["tracks"],
        json!([])
    );
    assert_eq!(
        harness
            .call("track_list", json!({ "include_done": true }))
            .await["tracks"][0]["status"],
        "done"
    );
    assert!(harness.cards().is_empty(), "no reply, no card");
}

#[tokio::test]
async fn sync_shows_a_grouped_summary_and_one_card_per_open_track() {
    let harness = Harness::start();
    for (title, status) in [
        ("Budget", "waiting_me"),
        ("Hiring", "waiting_others"),
        ("Migration", "in_progress"),
        ("Old", "done"),
    ] {
        harness
            .call(
                "track_upsert",
                json!({ "title": title, "status": status, "next_step": format!("{title} next") }),
            )
            .await;
    }
    assert_eq!(harness.tracks.sync().await, 3);
    let all_cards = harness.cards();
    let summary = all_cards[0].text.clone();
    assert!(all_cards[0].actions.is_empty());
    assert!(summary.starts_with("**Треки** · 3 открытых"), "{summary}");
    let me = summary.find(tracks::text::WAITING_ME).unwrap();
    let others = summary.find(tracks::text::WAITING_OTHERS).unwrap();
    let progress = summary.find(tracks::text::IN_PROGRESS).unwrap();
    assert!(me < others && others < progress);
    assert!(summary.contains("- t1 Budget — _Budget next_"));
    assert!(!summary.contains("Old"));
    let cards = all_cards[1..].to_vec();
    assert_eq!(cards.len(), 3);
    let ids: Vec<&str> = cards[0].actions.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, [tracks::REFRESH_ACTION, tracks::CLOSE_ACTION]);
    let mirrored = harness.chat.recent(tracks::SESSION, 10).unwrap();
    assert!(
        mirrored
            .iter()
            .any(|message| message.text.starts_with("**Треки** · 3 открытых"))
    );
    assert!(!harness.tracks.owns(100));
    assert!(harness.tracks.owns(101));
    assert!(harness.tracks.press(101, "track-next").is_none());
    let Some(Pressed::Turn(refresh)) = harness.tracks.press(101, tracks::REFRESH_ACTION) else {
        panic!("refresh starts a turn");
    };
    assert_eq!(refresh.session, tracks::SESSION);
    assert!(refresh.text.starts_with(tracks::text::REFRESH_PROMPT));
    let card_track = cards[0].key.clone();
    assert!(refresh.text.contains(&format!("\"id\": \"{card_track}\"")));
    assert!(matches!(
        harness.tracks.press(101, tracks::CLOSE_ACTION),
        Some(Pressed::Notice(_))
    ));
    assert_eq!(
        harness.tracks.store.get(&card_track).unwrap().status,
        TrackStatus::Done
    );
    let quoted = harness.tracks.reply_turn(102, "add the vendor").unwrap();
    assert!(quoted.text.ends_with("Owner: add the vendor"));
}

#[tokio::test]
async fn a_proposed_track_reply_waits_for_the_send_button() {
    let harness = Harness::start();
    harness
        .call("track_upsert", json!({ "title": "Question from the team" }))
        .await;
    harness
        .call(
            "track_upsert",
            json!({ "id": "t1", "reply": { "target": "team thread", "draft": "Tomorrow." } }),
        )
        .await;
    let card = harness.cards().last().cloned().unwrap();
    assert!(card.text.contains("team thread"));
    assert!(card.actions.iter().any(|(id, _)| id == watch::SEND_ACTION));
    assert!(
        harness.runner.prompts().is_empty(),
        "nothing runs before the press"
    );
    assert_eq!(
        harness.tracks.press(100, watch::EDIT_ACTION),
        Some(Pressed::Edit)
    );
    assert!(harness.tracks.begin_edit(100, 160));
    assert!(harness.tracks.replace_draft(100, "Tomorrow at ten.").await);
    let Some(Pressed::Turn(send)) = harness.tracks.press(101, watch::SEND_ACTION) else {
        panic!("send starts a turn");
    };
    assert!(send.text.contains("\"text\":\"Tomorrow at ten.\""));
    assert_eq!(
        harness.run_in(tracks::SESSION, tracks::CHANNEL).await,
        tracks::REPLY_CHANNEL
    );
    assert!(matches!(
        harness.tracks.press(101, watch::SEND_ACTION),
        Some(Pressed::Notice(_))
    ));
    assert_eq!(
        harness.run_in(tracks::SESSION, tracks::CHANNEL).await,
        tracks::CHANNEL,
        "later turns lose the write grant"
    );
}

#[tokio::test]
async fn watch_items_are_promoted_and_then_absorbed_by_their_track() {
    let harness = Harness::start();
    harness.runner.script(FakeReply::Text(
        json!({ "items": [{ "key": "mail-1", "title": "Contract", "verdict": "Sign it" }] })
            .to_string(),
    ));
    harness.watches.run_now("inbox").await.unwrap();
    let card = harness.cards()[0].clone();
    assert!(
        card.actions
            .iter()
            .any(|(id, _)| id == watch::PROMOTE_ACTION)
    );
    let (config, item) = harness.watches.card(100).unwrap();
    let notice = harness
        .tracks
        .promote(&config.session_title, &item)
        .await
        .unwrap();
    assert!(notice.contains("t1"));
    let track = harness.tracks.store.get("t1").unwrap();
    assert_eq!(track.next_step, "Sign it");
    assert_eq!(track.sources, vec!["mail-1".to_owned()]);

    harness
        .call("track_upsert", json!({ "id": "t1", "sources": ["mail-2"] }))
        .await;
    let before = harness.cards().len();
    harness.runner.script(FakeReply::Text(
        json!({ "items": [{ "key": "mail-2", "title": "Contract v2" }] }).to_string(),
    ));
    let outcome = harness.watches.run_now("inbox").await.unwrap();
    assert_eq!(outcome.delivered, 0);
    assert_eq!(harness.cards().len(), before, "absorbed items get no card");
    let track = harness.tracks.store.get("t1").unwrap();
    assert_eq!(
        track.history.last().unwrap().text,
        "Inbox watch: Contract v2"
    );
}

#[tokio::test]
async fn the_mcp_endpoint_needs_the_token() {
    let harness = Harness::start();
    let post = |body: Value, token: Option<&str>| {
        let mut request =
            axum::http::Request::post("/mcp").header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let request = request
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let router = Arc::clone(&harness.tracks).router();
        async move {
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&bytes).unwrap_or_default(),
            )
        }
    };
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    assert_eq!(post(list.clone(), None).await.0, 401);
    let (_, listed) = post(list, Some(TOKEN)).await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names,
        ["track_list", "track_upsert", "track_note", "track_close"]
    );
    let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                       "params": { "name": "track_upsert", "arguments": { "title": "Via MCP" } } });
    let (_, called) = post(call, Some(TOKEN)).await;
    assert_eq!(called["result"]["isError"], false);
    assert_eq!(
        harness.tracks.store.list(false).unwrap()[0].title,
        "Via MCP"
    );
}

#[derive(Default)]
struct FakeApi {
    updates: Mutex<VecDeque<Value>>,
    calls: Mutex<Vec<(String, Value)>>,
    next_message: Mutex<i64>,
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

    fn push(&self, update: Value) {
        self.updates.lock().unwrap().push_back(update);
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

fn message(id: i64, text: &str, reply_to: Option<i64>) -> Value {
    let mut message = json!({
        "message_id": id,
        "chat": { "id": OWNER, "type": "private" },
        "from": { "id": OWNER, "is_bot": false },
        "text": text,
    });
    if let Some(reply_to) = reply_to {
        message["reply_to_message"] = json!({ "message_id": reply_to, "text": "card" });
    }
    json!({ "update_id": id, "message": message })
}

fn press(id: &str, card: i64, data: &str) -> Value {
    json!({
        "update_id": 1000,
        "callback_query": {
            "id": id,
            "from": { "id": OWNER },
            "data": data,
            "message": { "message_id": card, "chat": { "id": OWNER, "type": "private" } },
        },
    })
}

#[tokio::test]
async fn telegram_sync_edit_and_send_flow() {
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
        .tracks
        .set_delivery(Arc::new(TelegramDelivery::new(bot.client(), OWNER)));
    let bot = bot
        .with_watches(Arc::clone(&harness.watches))
        .with_tracks(Arc::clone(&harness.tracks));
    let stop = CancellationToken::new();
    tokio::spawn(bot.run(stop.clone()));

    harness
        .call(
            "track_upsert",
            json!({ "title": "Vendor question", "reply": { "target": "vendor thread", "draft": "We agree." } }),
        )
        .await;
    let card = 1;
    api.push(message(500, "/sync", None));
    eventually(|| api.calls("sendMessage").len() >= 3).await;
    let sent = api.calls("sendMessage");
    assert!(
        sent[1]["text"]
            .as_str()
            .unwrap()
            .starts_with("<b>Треки</b> · 1 открытых")
    );
    let synced_card = 3;
    assert_eq!(
        sent[2]["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
        "watch:reply-send"
    );

    api.push(press("edit", card, "watch:reply-edit"));
    eventually(|| {
        api.calls("sendMessage")
            .iter()
            .any(|body| body["text"] == watch::text::EDIT_PROMPT_TEXT)
    })
    .await;
    let prompts_before = harness.runner.prompts().len();
    api.push(message(501, "We agree, see attached.", Some(card)));
    eventually(|| {
        api.calls("sendMessage").iter().any(|body| {
            body["text"]
                .as_str()
                .is_some_and(|text| text.ends_with("<i>We agree, see attached.</i>"))
        })
    })
    .await;
    assert_eq!(
        harness.runner.prompts().len(),
        prompts_before,
        "edits never run the model"
    );
    let reshown = *api.next_message.lock().unwrap();

    api.push(press("send", reshown, "watch:reply-send"));
    eventually(|| harness.runner.prompts().len() > prompts_before).await;
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(prompt.contains("\"text\":\"We agree, see attached.\""));
    eventually(|| {
        harness.runner.channels().last().map(String::as_str) == Some(tracks::REPLY_CHANNEL)
    })
    .await;

    api.push(press("close", synced_card, "watch:track-close"));
    eventually(|| {
        harness
            .tracks
            .store
            .list(false)
            .is_ok_and(|open| open.is_empty())
    })
    .await;
    stop.cancel();
}

fn texts(chat: &Chat, session: &str) -> Vec<String> {
    chat.recent(session, 50)
        .unwrap()
        .into_iter()
        .map(|message| message.text)
        .collect()
}

async fn settled(chat: &Chat, session: &str, reply: &str) -> String {
    for _ in 0..250 {
        if let Some(message) = chat
            .recent(session, 50)
            .unwrap()
            .into_iter()
            .find(|message| message.id == reply && message.status.is_final())
        {
            return message.text;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("reply {reply} did not settle");
}

fn send(chat: &Chat, session: &str, client: &str, text: &str) -> String {
    chat.send(&home_chat::model::SendRequest {
        client_id: client.to_owned(),
        session_id: Some(session.to_owned()),
        text: text.to_owned(),
        reply_to: None,
        attachments: Vec::new(),
    })
    .unwrap()
    .reply
    .id
}

#[tokio::test]
async fn a_watch_delivers_into_the_tracks_session_and_chat_there_keeps_the_tracks_channel() {
    let harness = Harness::start_with(REFRESH_WATCH);
    let refresh = harness.watches.config("tracks-refresh").unwrap();
    assert_eq!(refresh.session(), tracks::SESSION);
    assert!(harness.chat.session("watch-tracks-refresh").is_err());
    assert!(harness.watches.owner_of(tracks::SESSION).is_none());

    harness.runner.script(FakeReply::Text(
        json!({ "items": [{ "key": "r-1", "title": "Refreshed" }], "notes": "Checked 3 tracks." })
            .to_string(),
    ));
    let outcome = harness.watches.run_now("tracks-refresh").await.unwrap();
    assert_eq!(outcome.delivered, 1);
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some("watch-tracks-refresh.poll")
    );
    let session_texts = texts(&harness.chat, tracks::SESSION);
    assert!(
        session_texts
            .iter()
            .any(|text| text.starts_with("**Refreshed"))
    );
    assert!(
        session_texts
            .iter()
            .all(|text| !text.contains("Checked 3 tracks."))
    );
    let status = harness
        .watches
        .statuses()
        .into_iter()
        .find(|status| status.id == "tracks-refresh")
        .unwrap();
    assert_eq!(status.session, tracks::SESSION);
    assert_eq!(status.last_notes.as_deref(), Some("Checked 3 tracks."));
    let card = harness.cards().last().unwrap().clone();
    assert_eq!(card.watch, "tracks-refresh");

    harness
        .runner
        .script(FakeReply::Text("Two tracks wait.".to_owned()));
    let reply = send(&harness.chat, tracks::SESSION, "c-1", "what is open?");
    assert_eq!(
        settled(&harness.chat, tracks::SESSION, &reply).await,
        "Two tracks wait."
    );
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some(tracks::CHANNEL)
    );
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(
        prompt.contains("watch \"tracks-refresh\" (Tracks refresh)"),
        "{prompt}"
    );
    assert!(prompt.contains("watch_run"));
    assert!(prompt.contains("- Refreshed"));
    assert!(prompt.ends_with("what is open?"));

    let message = 100 + i64::try_from(harness.cards().len() - 1).unwrap();
    let turn = harness.watches.action_turn(message, "explain").unwrap();
    assert_eq!(turn.session, tracks::SESSION);
    assert_eq!(
        harness.run_in(tracks::SESSION, tracks::CHANNEL).await,
        "watch-tracks-refresh",
        "a card button runs in the watch channel"
    );
    let reply = harness.watches.reply_turn(message, "why?").unwrap();
    assert_eq!(reply.session, tracks::SESSION);
    assert_eq!(
        harness.run_in(tracks::SESSION, tracks::CHANNEL).await,
        "watch-tracks-refresh"
    );
    assert_eq!(
        harness.run_in(tracks::SESSION, tracks::CHANNEL).await,
        tracks::CHANNEL
    );

    let reply = send(&harness.chat, tracks::SESSION, "c-2", "/run tracks-refresh");
    assert_eq!(
        settled(&harness.chat, tracks::SESSION, &reply).await,
        "Запускаю наблюдение tracks-refresh."
    );
}

#[tokio::test]
async fn the_tracks_session_without_a_redirected_watch_gets_no_watch_note() {
    let harness = Harness::start();
    harness.runner.script(FakeReply::Text("ok".to_owned()));
    let reply = send(&harness.chat, tracks::SESSION, "c-1", "hello");
    assert_eq!(settled(&harness.chat, tracks::SESSION, &reply).await, "ok");
    assert_eq!(
        harness.runner.prompts().last().map(String::as_str),
        Some("hello")
    );
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some(tracks::CHANNEL)
    );
}

const NOW: i64 = 1_796_153_660_844;
const DAY: i64 = 86_400_000;

fn sample_track(id: &str, status: TrackStatus, url: Option<&str>) -> Track {
    Track {
        id: id.to_owned(),
        title: format!("{id} title"),
        status,
        next_step: format!("{id} next"),
        links: url
            .map(|url| {
                vec![watch::Link {
                    label: "source".into(),
                    url: url.into(),
                }]
            })
            .unwrap_or_default(),
        created: NOW - 3 * DAY,
        updated: NOW - DAY,
        ..Track::default()
    }
}

fn with_reply(mut track: Track, target: &str, label: &str) -> Track {
    track.reply = Some(TrackReply {
        target: target.into(),
        label: label.into(),
        draft: "Line one.\nLine two.".into(),
        ..TrackReply::default()
    });
    track
}

#[test]
fn card_links_the_title_and_shows_a_compact_meta_line() {
    let linked = tracks::card_text(
        &sample_track(
            "t13",
            TrackStatus::WaitingMe,
            Some("https://example.com/m/1"),
        ),
        NOW,
    );
    assert_eq!(
        linked,
        "**[t13 title](https://example.com/m/1)**\n_ждут меня · обновлён вчера_\n**Дальше:** t13 next\n\nСсылки: [source](https://example.com/m/1)"
    );
    let html = agent_host::markup::to_telegram_html(&linked);
    assert!(html.starts_with("<b><a href=\"https://example.com/m/1\">t13 title</a></b>\n<i>ждут меня · обновлён вчера</i>\n<b>Дальше:</b> t13 next"), "{html}");
    let plain = agent_host::markup::to_plain(&linked);
    assert!(
        plain.starts_with("t13 title\nждут меня · обновлён вчера\nДальше: t13 next"),
        "{plain}"
    );

    let bare = tracks::card_text(&sample_track("t2", TrackStatus::InProgress, None), NOW);
    assert!(
        bare.starts_with("**t2 title**\n_в работе · обновлён вчера_"),
        "{bare}"
    );
    assert!(!bare.contains("Ссылки"));
    assert_eq!(tracks::updated_text(NOW, NOW), "сегодня");
    assert_eq!(tracks::updated_text(NOW - 3 * DAY, NOW), "3 дн. назад");
    assert_eq!(tracks::updated_text(NOW - 15 * DAY, NOW), "2 нед. назад");
}

#[test]
fn updated_text_reads_unix_milliseconds() {
    let updated = 1_796_041_340_844;
    let now = updated + 13 * DAY / 10;
    assert_eq!(tracks::updated_text(updated, now), "вчера");
    assert_eq!(
        tracks::updated_text(updated, updated + 3 * DAY),
        "3 дн. назад"
    );
    assert_eq!(
        tracks::updated_text(updated, updated + 15 * DAY),
        "2 нед. назад"
    );
    assert_eq!(tracks::updated_text(updated, updated + DAY - 1), "сегодня");
}

#[test]
fn reply_block_uses_the_label_and_hides_raw_ids() {
    let labelled = with_reply(
        sample_track("t13", TrackStatus::WaitingMe, None),
        "DM U057N4C5WM7 1764490000.123456",
        "DM с Иваном",
    );
    let card = tracks::card_text(&labelled, NOW);
    assert!(
        card.ends_with("\n\n**Ответ** в DM с Иваном:\n_Line one._\n_Line two._"),
        "{card}"
    );
    assert_eq!(
        labelled.reply.as_ref().unwrap().reply().target,
        "DM U057N4C5WM7 1764490000.123456"
    );

    let raw = with_reply(
        sample_track("t13", TrackStatus::WaitingMe, None),
        "DM с Иваном Петровым (U057N4C5WM7), 2026-11-30 13:45 +05",
        "",
    );
    let card = tracks::card_text(&raw, NOW);
    assert!(card.contains("**Ответ** в DM:"), "{card}");
    for hidden in ["U057N4C5WM7", "2026-11-30", "13:45", "+05"] {
        assert!(!card.contains(hidden), "{hidden} in {card}");
    }

    let place = |target: &str, label: &str| {
        watch::reply_place(&watch::Reply {
            target: target.into(),
            label: label.into(),
            draft: "x".into(),
        })
    };
    assert_eq!(place("#team-build C0123ABCD", ""), "#team-build");
    assert_eq!(
        place("thread 1764490000.123456 in #team-build", ""),
        "тред в #team-build"
    );
    assert_eq!(place("D0ABCDEF12", ""), "DM");
    assert_eq!(place("C0123ABCD 1764490000.123456", ""), "чат");
    assert_eq!(place("team thread", ""), "team thread");
    assert_eq!(place("#ops", "U057N4C5WM7"), "#ops");
    assert_eq!(place("#ops", "тред в #ops (C0123ABCD)"), "тред в #ops");
}

#[test]
fn replies_without_a_label_still_parse_and_render() {
    let old: TrackReply =
        serde_json::from_value(json!({ "target": "#ops", "draft": "Ok." })).unwrap();
    assert!(old.label.is_empty());
    assert!(!serde_json::to_string(&old).unwrap().contains("label"));
    assert_eq!(watch::reply_text(&old.reply()), "**Ответ** в #ops:\n_Ok._");
    let item: watch::Item = serde_json::from_value(json!({
        "key": "k",
        "title": "Question",
        "reply": { "target": "thread 1764490000.123456 in #ops", "label": "тред в #ops", "draft": "Да." }
    }))
    .unwrap();
    let card = watch::card_text(&item, None);
    assert!(card.ends_with("**Ответ** в тред в #ops:\n_Да._"), "{card}");
    let html = agent_host::markup::to_telegram_html(&card);
    assert!(
        html.ends_with("<b>Ответ</b> в тред в #ops:\n<i>Да.</i>"),
        "{html}"
    );
}

#[test]
fn sync_summary_groups_links_and_splits_long_lists() {
    let summary = tracks::summary_text(&[
        sample_track(
            "t13",
            TrackStatus::WaitingMe,
            Some("https://example.com/m/13"),
        ),
        sample_track("t14", TrackStatus::WaitingMe, None),
        sample_track("t15", TrackStatus::InProgress, None),
    ]);
    assert_eq!(
        summary,
        "**Треки** · 3 открытых\n\n**Ждут меня · 2**\n- [t13](https://example.com/m/13) t13 title — _t13 next_\n- t14 t14 title — _t14 next_\n\n**В работе · 1**\n- t15 t15 title — _t15 next_"
    );
    let html = agent_host::markup::to_telegram_html(&summary);
    assert!(html.contains("<b>Ждут меня · 2</b>\n• <a href=\"https://example.com/m/13\">t13</a> t13 title — <i>t13 next</i>"), "{html}");

    let many: Vec<Track> = (0..200)
        .map(|index| {
            sample_track(
                &format!("t{index}"),
                TrackStatus::WaitingMe,
                Some("https://example.com/m/long-path-for-size"),
            )
        })
        .collect();
    let long = tracks::summary_text(&many);
    let parts = agent_host::markup::split_for_telegram(&long, 4096);
    assert!(parts.len() > 1);
    for part in &parts {
        assert!(part.html.chars().count() <= 4096);
        assert_eq!(
            part.html.matches("<a ").count(),
            part.html.matches("</a>").count()
        );
    }
    let joined: String = parts
        .iter()
        .map(|part| part.plain.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined.contains("t199 t199 title — t199 next"));
}

fn action_ids(track: &Track) -> Vec<String> {
    Tracks::actions(track)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

fn track_with(status: TrackStatus, reply: Option<(&str, ReplyState)>) -> Track {
    Track {
        id: "t1".into(),
        title: "Vendor".into(),
        status,
        reply: reply.map(|(target, state)| TrackReply {
            target: target.into(),
            draft: "We agree.".into(),
            state,
            ..TrackReply::default()
        }),
        ..Track::default()
    }
}

#[test]
fn track_without_reply_target_offers_refresh_and_close() {
    for status in TrackStatus::OPEN {
        assert_eq!(
            action_ids(&track_with(status, None)),
            [tracks::REFRESH_ACTION, tracks::CLOSE_ACTION]
        );
    }
    assert_eq!(
        action_ids(&track_with(
            TrackStatus::WaitingMe,
            Some(("  ", ReplyState::Sent))
        )),
        [tracks::REFRESH_ACTION, tracks::CLOSE_ACTION]
    );
}

#[test]
fn waiting_me_track_with_reply_target_offers_propose() {
    for state in [ReplyState::Sent, ReplyState::Skipped] {
        assert_eq!(
            action_ids(&track_with(
                TrackStatus::WaitingMe,
                Some(("vendor thread", state))
            )),
            [
                tracks::REFRESH_ACTION,
                tracks::CLOSE_ACTION,
                tracks::PROPOSE_ACTION
            ]
        );
    }
    for status in [TrackStatus::WaitingOthers, TrackStatus::InProgress] {
        assert_eq!(
            action_ids(&track_with(
                status,
                Some(("vendor thread", ReplyState::Sent))
            )),
            [tracks::REFRESH_ACTION, tracks::CLOSE_ACTION]
        );
    }
}

#[test]
fn open_draft_offers_reply_buttons_without_propose() {
    assert_eq!(
        action_ids(&track_with(
            TrackStatus::WaitingMe,
            Some(("vendor thread", ReplyState::Open))
        )),
        [
            watch::SEND_ACTION,
            watch::EDIT_ACTION,
            watch::SKIP_ACTION,
            tracks::REFRESH_ACTION,
            tracks::CLOSE_ACTION
        ]
    );
}
