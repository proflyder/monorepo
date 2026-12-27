use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::config::Backend;
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::runner::BoxFuture;
use agent_host::store::Store;
use agent_host::telegram::{BotOptions, TelegramBot, TelegramClient, TelegramDelivery};
use agent_host::tracks::{self, ReplyState, Track, TrackReply, TrackStatus, TrackStore, Tracks};
use agent_host::watch::{self, Card, Delivery, Pressed, Watches};
use agent_host::{InstanceConfig, Runner};
use agent_work::{
    AgentWork, ListWork, SendWork, Sent, StartWork, Started, WorkError, WorkFuture, WorkList,
    WorkResult, WorkState, WorkStatus,
};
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
        Self::start_from(extra_watches, "")
    }

    fn start_refreshing() -> Self {
        Self::start_from(
            &format!("{REFRESH_WATCH}    timeout: 1s\n"),
            "  refresh_watch: tracks-refresh\n",
        )
    }

    fn start_from(extra_watches: &str, tracks_extra: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let text = config_text(dir.path()).replace(
            "  future_field: ignored\n",
            &format!("  future_field: ignored\n{tracks_extra}"),
        );
        let config = InstanceConfig::parse(
            &format!("{text}{extra_watches}"),
            &std::fs::canonicalize(instance_dir()).unwrap(),
        )
        .unwrap();
        Self::start_config(dir, config)
    }

    fn start_config(dir: tempfile::TempDir, mut config: InstanceConfig) -> Self {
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
    assert!(harness.host.connectors.requires(tracks::CHANNEL));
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
    assert_eq!(harness.tracks.sync().await, Some(3));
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
    assert_eq!(send.channel.as_deref(), Some(tracks::REPLY_CHANNEL));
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
        turn.channel.as_deref(),
        Some("watch-tracks-refresh"),
        "a card button runs in the watch channel"
    );
    let reply = harness.watches.reply_turn(message, "why?").unwrap();
    assert_eq!(reply.session, tracks::SESSION);
    assert_eq!(reply.channel.as_deref(), Some("watch-tracks-refresh"));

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

const BB_BLOCK: &str = "bb:
  listen: 127.0.0.1:0
  address_env: UNUSED_BB_ADDRESS
  key_file: /dev/null
  known_hosts_file: /dev/null
  locked: true
  thread_url: https://bb.example.org/t/{id}
  worker_compaction: { context_percent: 80 }
  defaults:
    project: ws-project
    machine: work-mac
";

#[derive(Default)]
struct WorkerBridge {
    requests: Mutex<Vec<Value>>,
    offline: bool,
    result: Mutex<Value>,
    threads: Mutex<Value>,
}

impl WorkerBridge {
    fn new(offline: bool) -> Arc<Self> {
        Arc::new(Self {
            offline,
            result: Mutex::new(json!({ "status": "running" })),
            ..Self::default()
        })
    }

    fn set_result(&self, result: Value) {
        *self.result.lock().unwrap() = result;
    }

    fn calls(&self, method: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|row| row["method"] == method)
            .map(|row| row["params"].clone())
            .collect()
    }

    fn spawns(&self) -> Vec<Value> {
        self.calls("spawn")
    }
}

impl agent_host::bb_tools::Bridge for WorkerBridge {
    fn call(&self, request: Value) -> BoxFuture<'_, Result<Value, String>> {
        self.requests.lock().unwrap().push(request.clone());
        Box::pin(async move {
            let ok = |result: Value| json!({ "ok": true, "result": result });
            Ok(match request["method"].as_str().unwrap_or_default() {
                "spawn" if self.offline => {
                    json!({ "ok": false, "code": "machine_offline", "speech": "offline" })
                }
                "spawn" => ok(json!({ "threadId": "thr_w1" })),
                "turn_result" => {
                    let result = self.result.lock().unwrap().clone();
                    if result["gone"] == true {
                        json!({ "ok": false, "code": "thread_not_found", "speech": "gone" })
                    } else {
                        ok(result)
                    }
                }
                "send" => ok(json!({ "afterSeq": 40 })),
                "status" => ok(json!({ "threads": self.threads.lock().unwrap().clone() })),
                "stop" => ok(json!({ "stopped": true, "children": ["thr_c1"] })),
                "compact" => ok(json!({ "compacted": false })),
                _ => ok(json!({ "projects": [{
                    "projectId": "proj_1", "name": "ws-project", "profile": "work",
                    "providers": [{ "providerId": "provider-a", "models": [
                        { "model": "model-x", "defaultReasoningLevel": "medium", "reasoningLevels": ["low", "medium"] }
                    ]}]
                }]})),
            })
        })
    }
}

fn worker_harness(offline: bool) -> (Harness, Arc<WorkerBridge>) {
    let harness = Harness::start_with(BB_BLOCK);
    let bridge = WorkerBridge::new(offline);
    let bb = harness.host.config.bb.clone().unwrap();
    assert!(bb.locked);
    let threads = agent_host::bb_tools::BbTools::with_lock(
        Arc::clone(&bridge) as Arc<dyn agent_host::bb_tools::Bridge>,
        bb.defaults,
        bb.locked,
    );
    let tools = agent_host::agents::Agents::new(threads, "t".to_owned());
    let _first = harness.host.agents.set(Arc::new(tools));
    (harness, bridge)
}

fn card_ids(chat: &Chat, message: &str) -> Vec<String> {
    chat.message(message)
        .unwrap()
        .card
        .unwrap()
        .actions
        .into_iter()
        .map(|action| action.id)
        .collect()
}

fn card_note(chat: &Chat, message: &str) -> Option<String> {
    chat.message(message).unwrap().card.unwrap().state_note
}

fn latest_card(chat: &Chat) -> String {
    chat.recent(tracks::SESSION, 50)
        .unwrap()
        .into_iter()
        .rev()
        .find(|message| message.card.is_some())
        .unwrap()
        .id
}

async fn shown_worker_track(harness: &Harness) -> String {
    let created = harness
        .call(
            "track_upsert",
            json!({
                "title": "Release blocker",
                "status": "waiting_me",
                "next_step": "Check the failing build",
                "links": [{ "label": "Build", "url": "https://ci.example.org/b/7" }],
                "note": "Owner asked to look at it",
                "reply": { "target": "team thread", "draft": "Looking." },
            }),
        )
        .await;
    let id = created["track"]["id"].as_str().unwrap().to_owned();
    let track = harness.tracks.store.get(&id).unwrap();
    harness.tracks.show(&track, None).await.unwrap();
    latest_card(&harness.chat)
}

fn has(ids: &[String], id: &str) -> bool {
    ids.iter().any(|known| known == id)
}

fn only_track(harness: &Harness) -> Track {
    harness.tracks.store.list(true).unwrap().remove(0)
}

async fn started_worker(harness: &Harness) -> String {
    let message = shown_worker_track(harness).await;
    let actions =
        agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat));
    actions
        .press(
            agent_host::cards::Target::Message(&message),
            tracks::WORKER_ACTION,
            None,
        )
        .await
        .unwrap();
    actions
        .press(
            agent_host::cards::Target::Message(&message),
            tracks::WORKER_START_ACTION,
            None,
        )
        .await
        .unwrap();
    message
}

#[tokio::test]
async fn the_worker_button_offers_two_choices_and_starts_one_pinned_thread_with_a_comment() {
    let (harness, bridge) = worker_harness(false);
    let message = shown_worker_track(&harness).await;
    assert!(has(
        &card_ids(&harness.chat, &message),
        tracks::WORKER_ACTION
    ));
    let actions =
        agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat));
    let target = || agent_host::cards::Target::Message(&message);

    let offered = actions
        .press(target(), tracks::WORKER_ACTION, None)
        .await
        .unwrap();
    assert!(matches!(offered.pressed, Some(Pressed::Swap { .. })));
    let ids = card_ids(&harness.chat, &message);
    for choice in [
        tracks::WORKER_START_ACTION,
        tracks::WORKER_COMMENT_ACTION,
        tracks::WORKER_CANCEL_ACTION,
    ] {
        assert!(has(&ids, choice));
    }
    assert!(!has(&ids, tracks::WORKER_ACTION));

    actions
        .press(target(), tracks::WORKER_CANCEL_ACTION, None)
        .await
        .unwrap();
    let ids = card_ids(&harness.chat, &message);
    assert!(has(&ids, tracks::WORKER_ACTION));
    assert!(!has(&ids, tracks::WORKER_START_ACTION));

    actions
        .press(target(), tracks::WORKER_ACTION, None)
        .await
        .unwrap();
    let asked = actions
        .press(target(), tracks::WORKER_COMMENT_ACTION, None)
        .await
        .unwrap();
    assert!(matches!(asked.pressed, Some(Pressed::Edit)));
    assert!(bridge.spawns().is_empty());

    let prompts = harness.runner.prompts().len();
    let started = actions
        .press(
            target(),
            tracks::WORKER_COMMENT_ACTION,
            Some("Start from the logs"),
        )
        .await
        .unwrap();
    let Some(Pressed::Swap {
        note: Some(notice), ..
    }) = started.pressed
    else {
        panic!("no notice");
    };
    assert!(
        notice.contains("https://bb.example.org/t/thr_w1"),
        "{notice}"
    );
    assert_eq!(
        card_note(&harness.chat, &message).as_deref(),
        Some(notice.as_str())
    );
    let ids = card_ids(&harness.chat, &message);
    assert!(has(&ids, tracks::WORKER_STOP_ACTION));
    assert!(!has(&ids, tracks::WORKER_ACTION));
    assert!(!has(&ids, tracks::WORKER_START_ACTION));

    let spawns = bridge.spawns();
    assert_eq!(spawns.len(), 1);
    let spawn = &spawns[0];
    assert_eq!(spawn["title"], "Release blocker · Start from the logs");
    assert_eq!(spawn["machine"], "work-mac");
    assert_eq!(spawn["providerId"], "provider-a");
    assert!(
        spawn["idempotencyKey"]
            .as_str()
            .unwrap()
            .starts_with("track-worker-")
    );
    let prompt = spawn["prompt"].as_str().unwrap();
    for part in [
        "AGENTS.md",
        "Title: Release blocker",
        "Status: waiting_me",
        "Next step: Check the failing build",
        "Reply target: team thread",
        "- Build: https://ci.example.org/b/7",
        "- Owner asked to look at it",
        "Owner comment:\nStart from the logs",
        "TRACK-ASK:",
        "TRACK-REVIEW:",
        "bb thread spawn --parent-self --lifecycle-owner-thread \"$BB_THREAD_ID\" --project proj_1 --machine work-mac --provider provider-a --model model-x --reasoning-level low",
        "never start other threads",
        "bb thread delete <child id> --yes",
    ] {
        assert!(prompt.contains(part), "{part} missing in {prompt}");
    }
    assert_eq!(harness.runner.prompts().len(), prompts, "no model turn");
    assert!(
        only_track(&harness)
            .history
            .iter()
            .any(|note| note.text.contains("thr_w1"))
    );

    let again = actions
        .press(target(), tracks::WORKER_START_ACTION, None)
        .await
        .unwrap();
    assert!(again.pressed.is_none());
    let busy = actions.press(target(), tracks::WORKER_ACTION, None);
    assert!(
        busy.await.unwrap().pressed.is_none(),
        "the button is gone while a worker runs"
    );
    let track = only_track(&harness);
    assert_eq!(harness.tracks.store.offer_worker(&track.id).unwrap(), None);
    assert_eq!(bridge.spawns().len(), 1);
}

#[tokio::test]
async fn an_unreachable_machine_shows_a_notice_and_keeps_the_worker_button() {
    let (harness, bridge) = worker_harness(true);
    let message = started_worker(&harness).await;
    let note = card_note(&harness.chat, &message).unwrap();
    assert!(
        note.contains(agent_host::bb_tools::MACHINE_UNAVAILABLE),
        "{note}"
    );
    assert_eq!(bridge.spawns().len(), 1);
    assert!(has(
        &card_ids(&harness.chat, &message),
        tracks::WORKER_ACTION
    ));
    let actions =
        agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat));
    let retried = actions
        .press(
            agent_host::cards::Target::Message(&message),
            tracks::WORKER_ACTION,
            None,
        )
        .await
        .unwrap();
    assert!(matches!(retried.pressed, Some(Pressed::Swap { .. })));
}

#[tokio::test]
async fn without_a_bb_block_the_card_has_no_worker_button() {
    let harness = Harness::start();
    let message = shown_worker_track(&harness).await;
    assert!(!has(
        &card_ids(&harness.chat, &message),
        tracks::WORKER_ACTION
    ));
}

#[tokio::test]
async fn a_launch_cut_by_a_restart_is_settled_from_bb() {
    for known in [true, false] {
        let (harness, bridge) = worker_harness(false);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tracks.db");
        let store = TrackStore::open(&path).unwrap();
        let track = store
            .upsert(
                tracks::Upsert {
                    title: Some("Release blocker".to_owned()),
                    ..tracks::Upsert::default()
                },
                1,
            )
            .unwrap()
            .track;
        store.offer_worker(&track.id).unwrap().unwrap();
        let press = store.claim_worker(&track.id).unwrap().unwrap();
        drop(store);
        let tracks = Tracks::with_store(
            Arc::clone(&harness.host),
            Arc::clone(&harness.chat),
            TrackStore::open(&path).unwrap(),
            TOKEN.to_owned(),
            Arc::new(|| 1_800_000_000_000),
        )
        .unwrap();
        assert_eq!(tracks.store.offer_worker(&track.id).unwrap(), None);
        if known {
            *bridge.threads.lock().unwrap() = json!([
                { "threadId": "thr_other", "idempotencyKey": "track-worker-other" },
                { "threadId": "thr_w9", "idempotencyKey": format!("track-worker-{press}") },
            ]);
        }
        assert_eq!(tracks.watch_workers().await, 1);
        if known {
            let worker = tracks.store.active_worker(&track.id).unwrap();
            assert_eq!(worker.thread, "thr_w9");
        } else {
            assert!(tracks.store.offer_worker(&track.id).unwrap().is_some());
        }
        assert!(bridge.spawns().is_empty());
        assert_eq!(tracks.watch_workers().await, 0);
    }
}

const HUB_BLOCK: &str = "agents:
  backend: hub
  hub_state_dir: hub
  target: lab
bb:
  listen: 127.0.0.1:0
  address_env: UNUSED_BB_ADDRESS
  key_file: /dev/null
  known_hosts_file: /dev/null
  locked: true
  worker_compaction: { context_percent: 80 }
";

#[derive(Default)]
struct FakeNode {
    starts: Mutex<Vec<StartWork>>,
    sends: Mutex<Vec<SendWork>>,
    stops: Mutex<Vec<String>>,
    follows: Mutex<Vec<i64>>,
    refusal: Mutex<Option<&'static str>>,
    result: Mutex<Option<WorkResult>>,
}

impl FakeNode {
    fn refuse(&self, code: Option<&'static str>) {
        *self.refusal.lock().unwrap() = code;
    }

    fn answer(&self, state: WorkState, turn: i64, text: &str, truncated: bool) {
        *self.result.lock().unwrap() = Some(WorkResult {
            state,
            cursor: (turn > 0).then_some(turn),
            spoken: None,
            text: text.to_owned(),
            detail: json!({ "truncated": truncated }),
        });
    }

    fn give<T: Send + 'static>(&self, answer: T) -> WorkFuture<'_, T> {
        let refusal = *self.refusal.lock().unwrap();
        Box::pin(async move {
            refusal.map_or(Ok(answer), |code| {
                Err(WorkError::new(code, format!("refused: {code}")))
            })
        })
    }
}

impl AgentWork for FakeNode {
    fn targets(&self) -> WorkFuture<'_, Vec<agent_work::Target>> {
        self.give(Vec::new())
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        self.starts.lock().unwrap().push(request);
        self.give(Started {
            id: "task-1".to_owned(),
            repeated: false,
            detail: json!({}),
        })
    }

    fn status<'a>(&'a self, _: &'a str) -> WorkFuture<'a, WorkStatus> {
        self.give(WorkStatus {
            state: WorkState::Running,
            detail: json!({}),
        })
    }

    fn result<'a>(&'a self, _: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        self.follows.lock().unwrap().push(after);
        let result = self.result.lock().unwrap().clone();
        self.give(result.unwrap_or(WorkResult {
            state: WorkState::Running,
            cursor: None,
            spoken: None,
            text: String::new(),
            detail: json!({}),
        }))
    }

    fn send(&self, request: SendWork) -> WorkFuture<'_, Sent> {
        self.sends.lock().unwrap().push(request);
        self.give(Sent {
            cursor: 1,
            detail: json!({}),
        })
    }

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value> {
        self.stops.lock().unwrap().push(id.to_owned());
        self.give(json!({}))
    }
}

impl WorkList for FakeNode {
    fn list(&self, _: ListWork) -> WorkFuture<'_, Value> {
        self.give(json!({ "threads": [] }))
    }
}

fn hub_harness() -> (Harness, Arc<FakeNode>, Arc<WorkerBridge>) {
    let harness = Harness::start_with(HUB_BLOCK);
    let node = Arc::new(FakeNode::default());
    let bridge = WorkerBridge::new(false);
    let threads = agent_host::bb_tools::BbTools::with_lock(
        Arc::clone(&bridge) as Arc<dyn agent_host::bb_tools::Bridge>,
        agent_host::config::BbDefaults::default(),
        true,
    );
    let config = &harness.host.config.agents;
    let tools = agent_host::agents::Agents::new(threads, "t".to_owned())
        .with_hub(Some(node.clone()), config.target.clone())
        .starting_in(config.backend);
    let _first = harness.host.agents.set(Arc::new(tools));
    (harness, node, bridge)
}

async fn press_card(harness: &Harness, card: &str, action: &str, text: Option<&str>) {
    agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat))
        .press(agent_host::cards::Target::Message(card), action, text)
        .await
        .unwrap();
}

fn restarted(harness: &Harness, path: &std::path::Path) -> Arc<Tracks> {
    Tracks::with_store(
        Arc::clone(&harness.host),
        Arc::clone(&harness.chat),
        TrackStore::open(path).unwrap(),
        TOKEN.to_owned(),
        Arc::new(|| 1_800_000_000_000),
    )
    .unwrap()
}

#[tokio::test]
async fn a_worker_on_the_hub_starts_asks_gets_its_answer_and_stops_without_bb() {
    let (harness, node, bridge) = hub_harness();
    let message = started_worker(&harness).await;
    let starts = node.starts.lock().unwrap().clone();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].target.as_deref(), Some("lab"));
    assert_eq!(starts[0].agent, agent_work::AgentChoice::default());
    assert!(starts[0].idempotency_key.starts_with("track-worker-"));
    assert!(!starts[0].text.contains("bb"), "{}", starts[0].text);
    assert!(starts[0].text.contains("start every answer"));
    let note = card_note(&harness.chat, &message).unwrap();
    assert!(note.contains("task-1 (T3 Code)"), "{note}");

    node.answer(
        WorkState::Finished,
        1,
        "TRACK-ASK: Revert or patch?\nlong",
        true,
    );
    assert_eq!(harness.tracks.watch_workers().await, 1);
    assert_eq!(only_track(&harness).next_step, "Revert or patch?");
    let card = latest_card(&harness.chat);
    press_card(&harness, &card, tracks::WORKER_ANSWER_ACTION, Some("Patch")).await;
    assert_eq!(node.sends.lock().unwrap()[0].text, "Patch");
    assert_eq!(harness.tracks.watch_workers().await, 0);
    assert_eq!(node.follows.lock().unwrap().last(), Some(&1));

    node.answer(WorkState::WaitsForOwner, 0, "", false);
    harness.tracks.watch_workers().await;
    assert!(only_track(&harness).next_step.contains("T3 Code"));
    let card = latest_card(&harness.chat);
    assert!(!has(
        &card_ids(&harness.chat, &card),
        tracks::WORKER_ANSWER_ACTION
    ));
    press_card(&harness, &card, tracks::WORKER_STOP_ACTION, None).await;
    assert_eq!(*node.stops.lock().unwrap(), ["task-1"]);
    assert!(bridge.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn ends_of_a_worker_on_the_hub_are_told_once() {
    for (state, text, truncated, refusal, words) in [
        (
            WorkState::Other("stopped".into()),
            "",
            false,
            None,
            "остановлен на узле",
        ),
        (
            WorkState::Finished,
            "a long report",
            true,
            None,
            "отчёт обрезан",
        ),
        (
            WorkState::Running,
            "",
            false,
            Some("no_grant"),
            "больше не слежу",
        ),
        (WorkState::Failed, "", false, None, "ошибка"),
    ] {
        let (harness, node, _) = hub_harness();
        started_worker(&harness).await;
        node.answer(state, 1, text, truncated);
        node.refuse(refusal);
        assert_eq!(harness.tracks.watch_workers().await, 1, "{words}");
        let track = only_track(&harness);
        assert!(track.next_step.contains(words), "{}", track.next_step);
        assert_eq!(track.status, TrackStatus::WaitingMe);
        assert!(harness.tracks.store.active_worker(&track.id).is_none());
        let asked = node.follows.lock().unwrap().len();
        assert_eq!(harness.tracks.watch_workers().await, 0);
        assert_eq!(node.follows.lock().unwrap().len(), asked, "{words}");
    }
}

#[tokio::test]
async fn a_launch_without_an_answer_is_repeated_with_the_same_key() {
    let (harness, node, _) = hub_harness();
    node.refuse(Some("unavailable"));
    let message = started_worker(&harness).await;
    let note = card_note(&harness.chat, &message).unwrap();
    assert_eq!(note, tracks::text::WORKER_UNSURE_TEXT);
    assert_eq!(harness.tracks.watch_workers().await, 0);
    node.refuse(None);
    assert_eq!(harness.tracks.watch_workers().await, 1);
    let track = only_track(&harness);
    let worker = harness.tracks.store.active_worker(&track.id).unwrap();
    assert_eq!(worker.thread, "task-1");
    let starts = node.starts.lock().unwrap().clone();
    assert_eq!(starts.len(), 3);
    assert!(starts.iter().all(|start| *start == starts[0]));
}

#[tokio::test]
async fn a_refused_launch_is_not_repeated() {
    let (harness, node, _) = hub_harness();
    node.refuse(Some("no_grant"));
    let message = started_worker(&harness).await;
    let note = card_note(&harness.chat, &message).unwrap();
    assert!(note.contains("refused: no_grant"), "{note}");
    node.refuse(None);
    assert_eq!(harness.tracks.watch_workers().await, 0);
    assert_eq!(node.starts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_interrupted_launch_on_the_hub_is_settled_after_a_restart() {
    for (sent, refusal, runs) in [
        (true, None, true),
        (true, Some("no_grant"), false),
        (false, None, false),
    ] {
        let (harness, node, _) = hub_harness();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tracks.db");
        let store = TrackStore::open(&path).unwrap();
        let wanted = tracks::Upsert {
            title: Some("Release blocker".to_owned()),
            ..tracks::Upsert::default()
        };
        let track = store.upsert(wanted, 1).unwrap().track;
        store.offer_worker(&track.id).unwrap().unwrap();
        let press = store.claim_worker(&track.id).unwrap().unwrap();
        let launch = StartWork {
            target: Some("lab".to_owned()),
            text: "fix".to_owned(),
            idempotency_key: format!("track-worker-{press}"),
            ..StartWork::default()
        };
        store
            .note_launch(&press, Backend::Hub, sent.then_some(&launch))
            .unwrap();
        drop(store);
        node.refuse(refusal);
        let tracks = restarted(&harness, &path);
        assert_eq!(tracks.watch_workers().await, 1);
        assert_eq!(tracks.store.active_worker(&track.id).is_some(), runs);
        let expected: &[StartWork] = if sent {
            std::slice::from_ref(&launch)
        } else {
            &[]
        };
        assert_eq!(*node.starts.lock().unwrap(), expected);
        node.refuse(None);
        tracks.watch_workers().await;
        assert_eq!(node.starts.lock().unwrap().len(), expected.len());
    }
}

#[tokio::test]
async fn a_worker_started_in_bb_is_followed_and_stopped_in_bb_after_the_switch() {
    let (harness, node, bridge) = hub_harness();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tracks.db");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(
        "CREATE TABLE track_workers (
            press TEXT PRIMARY KEY, track TEXT NOT NULL, state TEXT NOT NULL, thread TEXT,
            cursor INTEGER NOT NULL DEFAULT 0, handled INTEGER NOT NULL DEFAULT 0
        );
        INSERT INTO track_workers VALUES ('p1', 't1', 'running', 'thr_w1', 3, 3);",
    )
    .unwrap();
    drop(old);
    let tracks = restarted(&harness, &path);
    let wanted = tracks::Upsert {
        title: Some("Release blocker".to_owned()),
        ..tracks::Upsert::default()
    };
    let track = tracks.store.upsert(wanted, 1).unwrap().track;
    assert_eq!(track.id, "t1");
    assert_eq!(
        tracks.store.active_worker("t1").unwrap().backend,
        Backend::Bb
    );
    bridge.set_result(json!({ "status": "idle", "completedSeq": 9, "tail": "TRACK-ASK: Which?" }));
    assert_eq!(tracks.watch_workers().await, 1);
    assert_eq!(bridge.calls("turn_result")[0]["afterSeq"], 3);
    let next = tracks.store.get("t1").unwrap().next_step;
    assert_eq!(next, "Which?");
    assert!(node.follows.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_second_sync_is_refused_and_a_cancelled_one_frees_the_slot() {
    let harness = Harness::start_refreshing();
    harness.runner.script(FakeReply::Hang);
    let tracks = Arc::clone(&harness.tracks);
    let sync = tokio::spawn(async move { tracks.sync().await });
    while harness.runner.prompts().is_empty() {
        tokio::task::yield_now().await;
    }
    assert_eq!(harness.tracks.sync().await, None);
    assert!(!harness.tracks.start_sync());
    sync.abort();
    let _aborted = sync.await;
    assert!(!harness.tracks.header().running);
    assert!(harness.tracks.start_sync());
}

#[tokio::test]
async fn a_running_worker_shows_its_link_and_compacts_when_idle() {
    let (harness, bridge) = worker_harness(false);
    started_worker(&harness).await;
    harness.tracks.show(&only_track(&harness), None).await;
    let card = latest_card(&harness.chat);
    assert!(
        card_note(&harness.chat, &card)
            .unwrap()
            .starts_with("Воркер работает:")
    );
    assert_eq!(harness.tracks.watch_workers().await, 0);
    assert!(
        bridge.calls("compact").is_empty(),
        "a busy worker is not compacted"
    );
    bridge.set_result(json!({ "status": "idle", "completedSeq": null }));
    harness.tracks.watch_workers().await;
    let compact = bridge.calls("compact");
    assert_eq!(compact.len(), 1);
    assert_eq!(compact[0]["threadId"], "thr_w1");
    assert_eq!(compact[0]["atContextPercent"], 80);
}

#[tokio::test]
async fn a_worker_question_reaches_the_card_and_the_answer_goes_back() {
    let (harness, bridge) = worker_harness(false);
    started_worker(&harness).await;
    bridge.set_result(json!({
        "status": "idle", "completedSeq": 12,
        "tail": "Looked at the logs.\nTRACK-ASK: Revert or patch forward?\n\u{1F50A} Нужен ответ?",
    }));
    assert_eq!(harness.tracks.watch_workers().await, 1);
    let track = only_track(&harness);
    assert_eq!(track.status, TrackStatus::WaitingMe);
    assert_eq!(track.next_step, "Revert or patch forward?");
    let card = latest_card(&harness.chat);
    let ids = card_ids(&harness.chat, &card);
    assert!(has(&ids, tracks::WORKER_ANSWER_ACTION));
    assert!(has(&ids, tracks::WORKER_STOP_ACTION));
    assert!(
        card_note(&harness.chat, &card)
            .unwrap()
            .starts_with("Воркер ждёт ответа:")
    );
    assert_eq!(
        harness.tracks.watch_workers().await,
        0,
        "one completion is handled once"
    );

    let actions =
        agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat));
    let target = || agent_host::cards::Target::Message(&card);
    let ask = actions
        .press(target(), tracks::WORKER_ANSWER_ACTION, None)
        .await
        .unwrap();
    assert!(matches!(ask.pressed, Some(Pressed::Edit)));
    actions
        .press(
            target(),
            tracks::WORKER_ANSWER_ACTION,
            Some("Patch forward"),
        )
        .await
        .unwrap();
    let sent = bridge.calls("send");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["threadId"], "thr_w1");
    assert_eq!(sent[0]["text"], "Patch forward");
    let track = only_track(&harness);
    assert_eq!(track.status, TrackStatus::InProgress);
    let ids = card_ids(&harness.chat, &card);
    assert!(!has(&ids, tracks::WORKER_ANSWER_ACTION));
    assert!(has(&ids, tracks::WORKER_STOP_ACTION));

    bridge.set_result(json!({ "status": "running" }));
    harness.tracks.watch_workers().await;
    let cursor = bridge.calls("turn_result").last().unwrap()["afterSeq"].clone();
    assert_eq!(cursor, 40);
}

#[tokio::test]
async fn a_finished_worker_asks_for_review_and_frees_the_track() {
    let (harness, bridge) = worker_harness(false);
    started_worker(&harness).await;
    bridge.set_result(json!({
        "status": "idle", "completedSeq": 30,
        "tail": "TRACK-REVIEW: PR ready https://git.example.org/pr/9",
    }));
    harness.tracks.watch_workers().await;
    let track = only_track(&harness);
    assert_eq!(track.status, TrackStatus::WaitingMe);
    assert_eq!(track.next_step, "PR ready https://git.example.org/pr/9");
    assert!(track.history.iter().any(|note| note.text.contains("pr/9")));
    let card = latest_card(&harness.chat);
    assert!(has(&card_ids(&harness.chat, &card), tracks::WORKER_ACTION));
    assert_eq!(card_note(&harness.chat, &card), None);
    let turns = bridge.calls("turn_result").len();
    harness.tracks.watch_workers().await;
    assert_eq!(
        bridge.calls("turn_result").len(),
        turns,
        "a finished worker is not watched"
    );
}

#[tokio::test]
async fn a_done_worker_proposes_closing() {
    let (harness, bridge) = worker_harness(false);
    started_worker(&harness).await;
    bridge.set_result(json!({ "status": "idle", "completedSeq": 5, "tail": "TRACK-DONE: merged" }));
    harness.tracks.watch_workers().await;
    let track = only_track(&harness);
    assert_eq!(
        track.next_step,
        "Проверить итог воркера и закрыть трек: merged"
    );
}

#[tokio::test]
async fn a_worker_that_ends_without_an_answer_is_finished() {
    let (harness, bridge) = worker_harness(false);
    started_worker(&harness).await;
    bridge.set_result(json!({ "status": "idle", "completedSeq": 5, "tail": "" }));
    assert_eq!(harness.tracks.watch_workers().await, 1);
    let track = only_track(&harness);
    assert_eq!(track.status, TrackStatus::WaitingMe);
    assert_eq!(track.next_step, tracks::text::WORKER_SILENT_NEXT);
    assert!(harness.tracks.store.active_worker(&track.id).is_none());
}

#[tokio::test]
async fn a_closed_track_stays_closed_and_offers_to_stop_its_worker() {
    let (harness, bridge) = worker_harness(false);
    let message = started_worker(&harness).await;
    let track = only_track(&harness).id;
    let actions =
        agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat));
    let target = || agent_host::cards::Target::Message(&message);
    actions
        .press(target(), tracks::CLOSE_ACTION, None)
        .await
        .unwrap();
    assert_eq!(
        card_ids(&harness.chat, &message),
        [tracks::WORKER_STOP_ACTION]
    );

    bridge.set_result(json!({
        "status": "idle", "completedSeq": 12, "tail": "TRACK-ASK: Revert or patch?",
    }));
    harness.tracks.watch_workers().await;
    let (status, note) = status_of(&harness, &track);
    assert_eq!(status, TrackStatus::Done);
    assert!(note.contains("Revert or patch?"), "{note}");
    assert_eq!(
        card_ids(&harness.chat, &latest_card(&harness.chat)),
        [tracks::WORKER_STOP_ACTION]
    );

    actions
        .press(target(), tracks::WORKER_STOP_ACTION, None)
        .await
        .unwrap();
    assert_eq!(bridge.calls("stop").len(), 1);
    assert!(card_ids(&harness.chat, &message).is_empty());
    assert!(harness.tracks.store.active_worker(&track).is_none());
}

#[tokio::test]
async fn worker_failures_waits_and_deletions_update_the_track() {
    let (harness, bridge) = worker_harness(false);
    started_worker(&harness).await;
    bridge.set_result(json!({ "status": "waiting_input" }));
    harness.tracks.watch_workers().await;
    assert_eq!(
        only_track(&harness).next_step,
        "Открыть тред воркера в bb и ответить ему"
    );
    bridge.set_result(json!({ "status": "failed", "speech": "Ход прерван." }));
    harness.tracks.watch_workers().await;
    let track = only_track(&harness);
    assert_eq!(track.status, TrackStatus::WaitingMe);
    assert_eq!(track.next_step, "Воркер: ошибка: Ход прерван.");
    assert!(harness.tracks.store.active_worker(&track.id).is_none());

    let (harness, bridge) = worker_harness(false);
    started_worker(&harness).await;
    bridge.set_result(json!({ "gone": true }));
    harness.tracks.watch_workers().await;
    let track = only_track(&harness);
    assert!(
        track
            .history
            .iter()
            .any(|note| note.text.contains("удалён"))
    );
    assert!(harness.tracks.store.active_worker(&track.id).is_none());
}

#[tokio::test]
async fn stop_stops_the_worker_tree_and_brings_the_button_back() {
    let (harness, bridge) = worker_harness(false);
    let message = started_worker(&harness).await;
    let actions =
        agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat));
    let stopped = actions
        .press(
            agent_host::cards::Target::Message(&message),
            tracks::WORKER_STOP_ACTION,
            None,
        )
        .await
        .unwrap();
    assert!(matches!(
        stopped.pressed,
        Some(Pressed::Swap { note: Some(_), .. })
    ));
    let stop = bridge.calls("stop");
    assert_eq!(stop.len(), 1);
    assert_eq!(stop[0]["children"], true);
    assert!(has(
        &card_ids(&harness.chat, &message),
        tracks::WORKER_ACTION
    ));
    assert!(harness.tracks.watch_workers().await == 0);
    assert!(bridge.calls("turn_result").is_empty());
}

#[tokio::test]
async fn telegram_worker_start_comment_and_answer_flow() {
    let (harness, bridge) = worker_harness(false);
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

    shown_worker_track(&harness).await;
    let card = 1;
    let sent = |text: &str| {
        api.calls("sendMessage")
            .iter()
            .filter(|body| {
                body["text"]
                    .as_str()
                    .is_some_and(|value| value.contains(text))
            })
            .count()
    };
    let keyboard_has = |id: &str| {
        api.calls("editMessageReplyMarkup")
            .iter()
            .chain(api.calls("editMessageText").iter())
            .next_back()
            .is_some_and(|body| body.to_string().contains(&format!("watch:{id}\"")))
    };

    api.push(press("w1", card, "watch:track-worker"));
    eventually(|| keyboard_has(tracks::WORKER_START_ACTION)).await;
    api.push(press("w2", card, "watch:track-worker-start"));
    api.push(press("w3", card, "watch:track-worker-start"));
    eventually(|| sent("Воркер запущен") == 1).await;
    eventually(|| keyboard_has(tracks::WORKER_STOP_ACTION)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(bridge.spawns().len(), 1);

    api.push(press("w4", card, "watch:track-worker-stop"));
    eventually(|| keyboard_has(tracks::WORKER_ACTION)).await;
    assert_eq!(bridge.calls("stop").len(), 1);

    api.push(press("w5", card, "watch:track-worker"));
    eventually(|| keyboard_has(tracks::WORKER_COMMENT_ACTION)).await;
    api.push(press("w6", card, "watch:track-worker-comment"));
    eventually(|| sent(tracks::text::WORKER_COMMENT_PROMPT_TEXT) == 1).await;
    let prompt = *api.next_message.lock().unwrap();
    let prompts = harness.runner.prompts().len();
    api.push(message(600, "Ping the owner of the build", Some(prompt)));
    eventually(|| sent("Воркер запущен") == 2).await;
    assert_eq!(bridge.spawns().len(), 2);
    assert!(
        bridge.spawns()[1]["prompt"]
            .as_str()
            .unwrap()
            .contains("Ping the owner of the build")
    );

    bridge.set_result(
        json!({ "status": "idle", "completedSeq": 3, "tail": "TRACK-ASK: Which CI job?" }),
    );
    harness.tracks.watch_workers().await;
    let asked = *api.next_message.lock().unwrap();
    let posted = api.calls("sendMessage").last().cloned().unwrap();
    assert!(posted.to_string().contains("watch:track-worker-answer"));
    api.push(press("w7", asked, "watch:track-worker-answer"));
    eventually(|| sent(tracks::text::WORKER_ANSWER_PROMPT_TEXT) == 1).await;
    let answer_prompt = *api.next_message.lock().unwrap();
    api.push(message(601, "The nightly one", Some(answer_prompt)));
    eventually(|| bridge.calls("send").len() == 1).await;
    assert_eq!(bridge.calls("send")[0]["text"], "The nightly one");
    eventually(|| sent(tracks::text::WORKER_ANSWERED_TEXT) == 1).await;
    assert_eq!(harness.runner.prompts().len(), prompts, "no model turn");
    stop.cancel();
}

#[test]
fn worker_prompt_appends_the_instance_extension_last() {
    let track = Track {
        title: "Sample".into(),
        ..Default::default()
    };
    let plain = tracks::worker_prompt(&track, Some("note"), Backend::Bb, None, None);
    assert_eq!(
        tracks::worker_prompt(&track, Some("note"), Backend::Bb, None, Some("  ")),
        plain
    );
    let extended = tracks::worker_prompt(
        &track,
        Some("note"),
        Backend::Bb,
        None,
        Some(" Extra rule. "),
    );
    assert_eq!(extended, format!("{plain}\n\nExtra rule."));
}

#[test]
fn overlay_worker_prompt_replaces_the_instance_one_and_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = InstanceConfig::parse(
        &config_text(dir.path()),
        &std::fs::canonicalize(instance_dir()).unwrap(),
    )
    .unwrap();
    let overlay: tracks::OverlayTracks =
        serde_saphyr::from_str("worker_prompt: Follow the team checklist.\n").unwrap();
    config.tracks.as_mut().unwrap().merge(&overlay);
    assert_eq!(
        config.tracks.as_ref().unwrap().worker_prompt.as_deref(),
        Some("Follow the team checklist.")
    );
    tracks::validate(&config).unwrap();
    config
        .tracks
        .as_mut()
        .unwrap()
        .merge(&tracks::OverlayTracks::default());
    assert!(config.tracks.as_ref().unwrap().worker_prompt.is_some());
    for bad in [
        " ".to_owned(),
        "x".repeat(tracks::WORKER_PROMPT_EXTRA_CHARS + 1),
    ] {
        config.tracks.as_mut().unwrap().worker_prompt = Some(bad);
        assert!(tracks::validate(&config).is_err());
    }
}

fn refreshed_report() -> FakeReply {
    FakeReply::Text(json!({ "items": [], "notes": "Checked." }).to_string())
}

#[tokio::test]
async fn sync_runs_the_refresh_watch_before_posting_the_cards() {
    let harness = Harness::start_refreshing();
    harness
        .call(
            "track_upsert",
            json!({ "title": "Budget", "status": "waiting_me" }),
        )
        .await;
    harness.runner.script(refreshed_report());
    assert_eq!(harness.tracks.sync().await, Some(1));
    assert_eq!(harness.runner.prompts().len(), 1);
    assert_eq!(harness.runner.unclaimed_replies(), 0);
    let cards = harness.cards();
    assert!(cards[0].text.starts_with("**Треки** · 1 открытых"));
    assert!(!cards[0].text.contains("Источники не проверены"));
    assert!(!harness.tracks.header().running);
}

#[tokio::test]
async fn sync_awaits_a_refresh_run_already_in_progress_instead_of_starting_another() {
    let harness = Harness::start_refreshing();
    harness.runner.script(FakeReply::Hang);
    harness.runner.script(refreshed_report());
    harness
        .watches
        .start_run("tracks-refresh", |_| Box::pin(async {}))
        .unwrap();
    while harness.runner.prompts().is_empty() {
        tokio::task::yield_now().await;
    }
    let tracks = Arc::clone(&harness.tracks);
    let sync = tokio::spawn(async move { tracks.sync().await });
    while !harness.tracks.header().running {
        tokio::task::yield_now().await;
    }
    assert_eq!(sync.await.unwrap(), Some(0));
    assert_eq!(harness.runner.prompts().len(), 1);
    assert_eq!(harness.runner.unclaimed_replies(), 1);
    assert!(!harness.tracks.header().running);
    let summary = harness.cards()[0].text.clone();
    assert!(summary.contains("Источники не проверены"), "{summary}");
}

#[tokio::test]
async fn a_failed_refresh_still_posts_the_cards_with_one_notice_line() {
    let harness = Harness::start_refreshing();
    harness
        .call(
            "track_upsert",
            json!({ "title": "Budget", "status": "waiting_me" }),
        )
        .await;
    harness
        .runner
        .script(FakeReply::FailBeforeInit("source offline".to_owned()));
    assert_eq!(harness.tracks.sync().await, Some(1));
    let summary = harness.cards()[0].text.clone();
    assert_eq!(
        summary.matches("Источники не проверены").count(),
        1,
        "{summary}"
    );
    assert!(summary.contains("source offline"), "{summary}");
}

#[tokio::test]
async fn sync_without_a_refresh_watch_runs_nothing() {
    let harness = Harness::start_with(REFRESH_WATCH);
    harness
        .call(
            "track_upsert",
            json!({ "title": "Budget", "status": "waiting_me" }),
        )
        .await;
    assert_eq!(harness.tracks.sync().await, Some(1));
    assert!(harness.runner.prompts().is_empty());
    assert!(!harness.cards()[0].text.contains("Источники не проверены"));
}

#[test]
fn an_unknown_refresh_watch_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let text = config_text(dir.path()).replace(
        "  future_field: ignored\n",
        "  future_field: ignored\n  refresh_watch: missing\n",
    );
    let error = InstanceConfig::parse(&text, &std::fs::canonicalize(instance_dir()).unwrap())
        .unwrap_err()
        .to_string();
    assert!(error.contains("tracks.refresh_watch"), "{error}");
}

fn merge_tracks_overlay(state_dir: &std::path::Path, text: &str) -> Result<InstanceConfig, String> {
    let instance = std::fs::canonicalize(instance_dir()).unwrap();
    let base = InstanceConfig::parse(&config_text(state_dir), &instance).unwrap();
    let parsed: agent_host::overlay::Overlay = serde_saphyr::from_str(text).unwrap();
    agent_host::overlay::merge(&base, &instance, &parsed)
}

fn refresh_overlay(refresh_watch: &str) -> String {
    format!(
        "watches:\n{}    timeout: 1s\ntracks:\n  refresh_watch: {refresh_watch}\n",
        REFRESH_WATCH
    )
}

#[tokio::test]
async fn an_overlay_refresh_watch_defined_by_the_overlay_drives_sync() {
    let dir = tempfile::tempdir().unwrap();
    let config = merge_tracks_overlay(dir.path(), &refresh_overlay("tracks-refresh")).unwrap();
    assert_eq!(
        config.tracks.as_ref().unwrap().refresh_watch.as_deref(),
        Some("tracks-refresh")
    );
    let harness = Harness::start_config(dir, config);
    harness
        .call(
            "track_upsert",
            json!({ "title": "Budget", "status": "waiting_me" }),
        )
        .await;
    harness.runner.script(refreshed_report());
    assert_eq!(harness.tracks.sync().await, Some(1));
    assert_eq!(harness.runner.prompts().len(), 1);
    assert!(!harness.cards()[0].text.contains("Источники не проверены"));
}

#[test]
fn an_overlay_refresh_watch_naming_an_unknown_watch_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let error = merge_tracks_overlay(dir.path(), &refresh_overlay("missing")).unwrap_err();
    assert!(error.contains("tracks.refresh_watch"), "{error}");
}

const GITHUB_TOKEN_ENV: &str = "GITHUB_TEST_TOKEN";
const GITHUB_OWNER: &str = "owner-user";
const HEAD: &str = "headsha";

type FakePull = (u16, Value, Value);

#[derive(Clone, Default)]
struct FakeGithub {
    pulls: Arc<Mutex<std::collections::HashMap<u64, FakePull>>>,
    tokens: Arc<Mutex<Vec<String>>>,
}

async fn fake_pull(
    State(github): State<FakeGithub>,
    headers: axum::http::HeaderMap,
    Path((_, _, number)): Path<(String, String, u64)>,
) -> (axum::http::StatusCode, Json<Value>) {
    github.tokens.lock().unwrap().push(
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned(),
    );
    let found = github.pulls.lock().unwrap().get(&number).cloned();
    let (status, pull, _) = found.unwrap_or((404, json!({}), json!([])));
    (
        axum::http::StatusCode::from_u16(status).unwrap(),
        Json(pull),
    )
}

async fn fake_reviews(
    State(github): State<FakeGithub>,
    Path((_, _, number)): Path<(String, String, u64)>,
) -> Json<Value> {
    let pulls = github.pulls.lock().unwrap();
    Json(
        pulls
            .get(&number)
            .map_or_else(|| json!([]), |entry| entry.2.clone()),
    )
}

async fn serve_github(github: FakeGithub) -> String {
    let app = axum::Router::new()
        .route(
            "/repos/{owner}/{repo}/pulls/{number}",
            axum::routing::get(fake_pull),
        )
        .route(
            "/repos/{owner}/{repo}/pulls/{number}/reviews",
            axum::routing::get(fake_reviews),
        )
        .with_state(github);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

fn review(login: &str, state: &str, commit: &str) -> Value {
    json!({
        "user": { "login": login },
        "state": state,
        "commit_id": commit,
        "submitted_at": "2026-01-05T09:30:00Z",
    })
}

fn open_pull() -> Value {
    json!({ "state": "open", "merged": false, "head": { "sha": HEAD } })
}

async fn github_harness(github: &FakeGithub) -> Harness {
    let api = serve_github(github.clone()).await;
    Harness::start_from(
        "",
        &format!(
            "  github: {{ owner_login: {GITHUB_OWNER}, token_env: {GITHUB_TOKEN_ENV}, api_url: \"{api}\" }}\n"
        ),
    )
}

async fn pr_track(harness: &Harness, number: u64, status: &str) -> String {
    let created = harness
        .call(
            "track_upsert",
            json!({
                "title": format!("Review {number}"),
                "status": status,
                "links": [{ "label": "PR", "url": format!("https://github.com/example/repo/pull/{number}") }],
            }),
        )
        .await;
    created["track"]["id"].as_str().unwrap().to_owned()
}

fn status_of(harness: &Harness, id: &str) -> (TrackStatus, String) {
    let track = harness.tracks.store.get(id).unwrap();
    let note = track
        .history
        .last()
        .map(|note| note.text.clone())
        .unwrap_or_default();
    (track.status, note)
}

#[tokio::test]
async fn the_github_resolver_closes_tracks_from_pull_request_state() {
    let github = FakeGithub::default();
    {
        let mut pulls = github.pulls.lock().unwrap();
        pulls.insert(
            1,
            (
                200,
                json!({ "state": "closed", "merged": true, "merged_at": "2026-01-04T12:00:00Z", "head": { "sha": HEAD } }),
                json!([]),
            ),
        );
        pulls.insert(
            2,
            (
                200,
                json!({ "state": "closed", "merged": false, "head": { "sha": HEAD } }),
                json!([]),
            ),
        );
        pulls.insert(
            3,
            (
                200,
                open_pull(),
                json!([review("Owner-User", "APPROVED", "old")]),
            ),
        );
        pulls.insert(
            4,
            (
                200,
                open_pull(),
                json!([review(GITHUB_OWNER, "COMMENTED", "old")]),
            ),
        );
        pulls.insert(
            5,
            (
                200,
                open_pull(),
                json!([review("someone-else", "APPROVED", HEAD)]),
            ),
        );
        pulls.insert(
            6,
            (
                200,
                open_pull(),
                json!([review(GITHUB_OWNER, "APPROVED", HEAD)]),
            ),
        );
    }
    let harness = github_harness(&github).await;
    let merged = pr_track(&harness, 1, "waiting_others").await;
    let closed = pr_track(&harness, 2, "in_progress").await;
    let approved = pr_track(&harness, 3, "waiting_me").await;
    let stale_comment = pr_track(&harness, 4, "waiting_me").await;
    let foreign = pr_track(&harness, 5, "waiting_me").await;
    let not_mine = pr_track(&harness, 6, "waiting_others").await;
    let cards_before = harness.cards().len();

    let run = harness.tracks.resolve_github().await.unwrap();
    assert_eq!((run.checked, run.closed, run.errors), (6, 3, 0));
    assert_eq!(
        status_of(&harness, &merged),
        (TrackStatus::Done, "PR смержен 2026-01-04".to_owned())
    );
    assert_eq!(
        status_of(&harness, &closed),
        (TrackStatus::Done, "PR закрыт без мержа".to_owned())
    );
    assert_eq!(
        status_of(&harness, &approved),
        (TrackStatus::Done, "ревью оставлено 2026-01-05".to_owned())
    );
    for open in [&stale_comment, &foreign, &not_mine] {
        assert_ne!(status_of(&harness, open).0, TrackStatus::Done, "{open}");
    }
    assert_eq!(harness.cards().len(), cards_before + 3);
    assert!(
        github
            .tokens
            .lock()
            .unwrap()
            .iter()
            .all(|token| token == "Bearer fake-github-token")
    );
    let health = harness.tracks.status();
    assert_eq!(health["github"]["last_run"]["closed"], 3);

    let again = harness.tracks.resolve_github().await.unwrap();
    assert_eq!((again.checked, again.closed), (3, 0));
}

#[tokio::test]
async fn a_track_with_two_pull_requests_closes_after_both_are_finished() {
    let merged = || {
        (
            200,
            json!({ "state": "closed", "merged": true, "merged_at": "2026-01-04T12:00:00Z", "head": { "sha": HEAD } }),
            json!([]),
        )
    };
    let github = FakeGithub::default();
    {
        let mut pulls = github.pulls.lock().unwrap();
        pulls.insert(1, merged());
        pulls.insert(2, (200, open_pull(), json!([])));
    }
    let harness = github_harness(&github).await;
    let created = harness
        .call(
            "track_upsert",
            json!({
                "title": "Two parts",
                "status": "waiting_others",
                "links": [
                    { "label": "API", "url": "https://github.com/example/repo/pull/1" },
                    { "label": "App", "url": "https://github.com/example/repo/pull/2" },
                ],
            }),
        )
        .await;
    let track = created["track"]["id"].as_str().unwrap().to_owned();

    let run = harness.tracks.resolve_github().await.unwrap();
    assert_eq!((run.checked, run.closed, run.errors), (1, 0, 0));
    assert_ne!(status_of(&harness, &track).0, TrackStatus::Done);

    github.pulls.lock().unwrap().insert(2, merged());
    let run = harness.tracks.resolve_github().await.unwrap();
    assert_eq!((run.checked, run.closed, run.errors), (1, 1, 0));
    assert_eq!(status_of(&harness, &track).0, TrackStatus::Done);
}

#[tokio::test]
async fn a_github_api_error_changes_nothing_and_shows_in_health() {
    let github = FakeGithub::default();
    github
        .pulls
        .lock()
        .unwrap()
        .insert(7, (502, json!({ "message": "bad gateway" }), json!([])));
    let harness = github_harness(&github).await;
    let id = pr_track(&harness, 7, "waiting_me").await;
    let cards_before = harness.cards().len();
    let run = harness.tracks.resolve_github().await.unwrap();
    assert_eq!((run.checked, run.closed, run.errors), (1, 0, 1));
    assert_eq!(status_of(&harness, &id).0, TrackStatus::WaitingMe);
    assert_eq!(harness.cards().len(), cards_before);
    let health = harness.tracks.status();
    assert_eq!(health["github"]["last_run"]["errors"], 1);
    assert!(
        health["github"]["last_run"]["error_lines"][0]
            .as_str()
            .unwrap()
            .contains("github:example/repo#7: HTTP 502")
    );
}

#[tokio::test]
async fn sync_resolves_github_before_posting_the_cards() {
    let github = FakeGithub::default();
    github.pulls.lock().unwrap().insert(
        8,
        (
            200,
            json!({ "state": "closed", "merged": true, "merged_at": "2026-01-04T12:00:00Z", "head": { "sha": HEAD } }),
            json!([]),
        ),
    );
    let harness = github_harness(&github).await;
    pr_track(&harness, 8, "waiting_others").await;
    assert_eq!(harness.tracks.sync().await, Some(0));
    assert!(harness.tracks.store.list(false).unwrap().is_empty());
}

#[test]
fn an_invalid_github_block_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let text = config_text(dir.path()).replace(
        "  future_field: ignored\n",
        "  future_field: ignored\n  github: { owner_login: \" \", token_env: TOKEN }\n",
    );
    let error = InstanceConfig::parse(&text, &std::fs::canonicalize(instance_dir()).unwrap())
        .unwrap_err()
        .to_string();
    assert!(error.contains("tracks.github.owner_login"), "{error}");
}

#[test]
fn an_overlay_can_set_the_github_resolver() {
    let dir = tempfile::tempdir().unwrap();
    let config = merge_tracks_overlay(
        dir.path(),
        "tracks:\n  github: { owner_login: someone, token_env: SOME_TOKEN }\n",
    )
    .unwrap();
    let github = config.tracks.unwrap().github.unwrap();
    assert_eq!(github.owner_login, "someone");
    assert_eq!(github.api_url, tracks::github::DEFAULT_API_URL);
}
