use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::api::{CANCEL_SILENCE, Options, Proxy};
use crate::domain::cancel::DEFAULT_CANCEL_PHRASES;
use crate::domain::clock::SystemClock;
use crate::domain::repair::RepairTable;
use crate::domain::routing::SPEECH_GATEWAY_UNKNOWN;
use crate::relay::{Targets, Upstream};
use crate::services::testing::FakeAgent;
use crate::services::{CommandRepair, Conversed};

const TABLE: &str = include_str!("../../../testdata/repair/table.yaml");
const COMMANDS: &[(&str, &str)] = &[
    ("выключи лампу", "StationLightOff"),
    ("выключи комп", "KompOff"),
    ("включи свет", "HassTurnOn"),
];

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{address}")
}

struct Heard {
    speech: String,
    forwarded: Vec<String>,
    recognized: usize,
    ran: Vec<String>,
}

async fn say(agent: FakeAgent, messages: Value) -> Heard {
    let forwarded = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&forwarded);
    let assistant = serve(Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let messages = body["messages"].as_array().expect("messages").clone();
            let last = messages.last().expect("message")["content"].clone();
            seen.lock()
                .expect("lock")
                .push(last.as_str().expect("text").to_owned());
            async {
                Json(json!({
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "assistant"}}],
                }))
            }
        }),
    ))
    .await;
    let agent = Arc::new(agent);
    let table = RepairTable::parse(TABLE).expect("table");
    let proxy = Arc::new(Proxy::new(Options {
        upstream: Upstream::new(&assistant, Duration::from_secs(2)).expect("upstream"),
        targets: Targets::new(),
        reasoning_effort: "low".to_owned(),
        max_body: 1 << 20,
        cancel_phrases: DEFAULT_CANCEL_PHRASES
            .iter()
            .map(|phrase| (*phrase).to_owned())
            .collect(),
        repair: Some(Arc::new(CommandRepair::new(table, agent.clone()))),
        router: None,
        clock: Arc::new(SystemClock),
    }));
    let proxy = serve(proxy.router()).await;
    let response = reqwest::Client::new()
        .post(format!("{proxy}/v1/chat/completions"))
        .header("content-type", "application/json")
        .body(json!({"messages": messages}).to_string())
        .send()
        .await
        .expect("send");
    assert_eq!(response.headers()["x-should-retry"], "false");
    let body: Value = serde_json::from_slice(&response.bytes().await.expect("body")).expect("json");
    let forwarded = forwarded.lock().expect("lock").clone();
    let ran = agent.ran.lock().expect("lock").clone();
    let recognized = *agent.recognized.lock().expect("lock");
    Heard {
        speech: body["choices"][0]["message"]["content"]
            .as_str()
            .expect("speech")
            .to_owned(),
        forwarded,
        recognized,
        ran,
    }
}

fn user(text: &str) -> Value {
    json!([{"role": "user", "content": text}])
}

fn agent(result: Conversed) -> FakeAgent {
    FakeAgent::new(COMMANDS, result)
}

fn working() -> FakeAgent {
    agent(Conversed::Answered("Выключаю лампу".to_owned()))
}

#[tokio::test]
async fn a_repaired_command_runs_once_and_never_reaches_the_assistant() {
    let heard = say(working(), user("Карда выключи лампу")).await;
    assert_eq!(heard.speech, "Выключаю лампу.");
    assert_eq!(heard.ran, ["выключи лампу"]);
    assert!(heard.forwarded.is_empty());
}

#[tokio::test]
async fn an_unknown_outcome_is_neither_repeated_nor_forwarded() {
    let heard = say(agent(Conversed::Unknown), user("карда выключи лампу")).await;
    assert_eq!(heard.speech, SPEECH_GATEWAY_UNKNOWN);
    assert_eq!(heard.ran.len(), 1);
    assert!(heard.forwarded.is_empty());
}

#[tokio::test]
async fn a_command_that_did_not_run_is_forwarded_as_it_was_heard() {
    let heard = say(agent(Conversed::NotExecuted), user("Карда выключи лампу")).await;
    assert_eq!(heard.speech, "assistant");
    assert_eq!(heard.ran.len(), 1);
    assert_eq!(heard.forwarded, ["Карда выключи лампу"]);
}

#[tokio::test]
async fn a_failed_recognition_forwards_the_original_and_runs_nothing() {
    let mut broken = working();
    broken.recognizes = false;
    let heard = say(broken, user("Карда выключи лампу")).await;
    assert!(heard.ran.is_empty());
    assert_eq!(heard.forwarded, ["Карда выключи лампу"]);
}

#[tokio::test]
async fn unmatched_built_in_and_risky_repairs_are_forwarded() {
    for text in [
        "да расскажи про погоду",
        "карда включи свет",
        "выключи камп",
    ] {
        let heard = say(working(), user(text)).await;
        assert_eq!(heard.recognized, 1, "{text}");
        assert!(heard.ran.is_empty(), "{text}");
        assert_eq!(heard.forwarded, [text]);
    }
}

#[tokio::test]
async fn an_unchanged_text_costs_no_home_assistant_call() {
    for text in ["какая погода завтра", "да", "карда", "выключи лампу"]
    {
        let heard = say(working(), user(text)).await;
        assert_eq!(heard.recognized, 0, "{text}");
        assert_eq!(heard.forwarded, [text]);
    }
}

#[tokio::test]
async fn a_repaired_cancel_is_silent_without_home_assistant() {
    for text in ["рекарда отмена", "одмена"] {
        let heard = say(working(), user(text)).await;
        assert_eq!(heard.speech, CANCEL_SILENCE, "{text}");
        assert_eq!(heard.recognized, 0, "{text}");
        assert!(heard.forwarded.is_empty(), "{text}");
    }
}

#[tokio::test]
async fn a_reply_to_the_question_of_the_assistant_is_not_repaired() {
    let conversation = |question: &str| {
        json!([
            {"role": "user", "content": "что с лампой"},
            {"role": "assistant", "content": question},
            {"role": "user", "content": "да выключи лампу"},
        ])
    };
    let heard = say(working(), conversation("Она горит. Выключить?")).await;
    assert_eq!(heard.recognized, 0);
    assert_eq!(heard.forwarded, ["да выключи лампу"]);

    let heard = say(working(), conversation("Она горит.")).await;
    assert_eq!(heard.ran, ["выключи лампу"]);
}
