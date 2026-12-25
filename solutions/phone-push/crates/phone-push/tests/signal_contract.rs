mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use home_secret::Token;
use hub_protocol::common::SignalKind;
use hub_protocol::key::NodeId;
use hub_protocol::port::SignalSink as _;
use hub_relay::signals::HttpSink;
use phone_push::signal_api::PATH;
use regex::Regex;
use serde_json::Value;
use support::{RELAY_TOKEN, service};

const DECODER: &str = "impl/src/main/kotlin/dev/proflyder/home/feature/push/AgentSignals.kt";
const KINDS: &str = "api/src/main/kotlin/dev/proflyder/home/feature/push/AgentSignal.kt";

const RELAY_KINDS: [SignalKind; 5] = [
    SignalKind::SIGNAL_KIND_FINISHED,
    SignalKind::SIGNAL_KIND_FAILED,
    SignalKind::SIGNAL_KIND_NEEDS_APPROVAL,
    SignalKind::SIGNAL_KIND_NEEDS_ANSWER,
    SignalKind::SIGNAL_KIND_RESOLVED,
];

fn android(file: &str) -> String {
    let root = std::env::var("ANDROID_PUSH_FEATURE").map_or_else(
        |_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../projects/mobile/android/features/push")
        },
        PathBuf::from,
    );
    std::fs::read_to_string(root.join(file)).expect("Android source")
}

fn pairs(source: &str, pattern: &str) -> BTreeMap<String, String> {
    Regex::new(pattern)
        .expect("pattern")
        .captures_iter(source)
        .map(|found| (found[1].to_owned(), found[2].to_owned()))
        .collect()
}

async fn delivered_data() -> Vec<BTreeMap<String, String>> {
    let (url, outside) = service(Some(RELAY_TOKEN)).await;
    let address = format!("{url}{PATH}").parse().expect("url");
    let relay = HttpSink::new(address, Token::new(RELAY_TOKEN)).expect("sink");
    let node = NodeId::parse("abcdefghijklmnopqrstuvwxyz234567").expect("node");
    for (id, kind) in (0_u8..).zip(RELAY_KINDS) {
        let mut signal = hub_testing::signal(&node);
        signal.signal_id = vec![id; 16];
        signal.kind = kind.into();
        relay.deliver(signal).await.expect("accepted");
    }
    let messages = outside.messages.lock().expect("lock").clone();
    messages
        .into_iter()
        .map(|message| {
            let data: Value = message["message"]["data"].clone();
            serde_json::from_value(data).expect("FCM data holds strings only")
        })
        .collect()
}

#[tokio::test]
async fn what_the_relay_sends_arrives_in_the_form_the_phone_decodes() {
    let decoder = android(DECODER);
    let constants = pairs(&decoder, r#"const val (\w+)(?:: String)? = "([^"]+)""#);
    let patterns = pairs(&decoder, r#"val (\w+) = Regex\("([^"]+)"\)"#);
    let kinds: BTreeSet<String> = pairs(&android(KINDS), r#"(?m)^ +([A-Z_]+)\("(\w+)"\)"#)
        .into_values()
        .collect();
    let key = |name: &str| constants[name].as_str();
    let expected: BTreeSet<&str> = constants
        .iter()
        .filter(|(name, _)| name.starts_with("KEY_"))
        .map(|(_, value)| value.as_str())
        .chain(["type"])
        .collect();

    let messages = delivered_data().await;
    let sent_kinds: BTreeSet<String> = messages
        .iter()
        .map(|data| data[key("KEY_KIND")].clone())
        .collect();
    assert_eq!(sent_kinds, kinds);
    assert_eq!(messages.len(), RELAY_KINDS.len());
    for data in messages {
        assert_eq!(
            data.keys().map(String::as_str).collect::<BTreeSet<_>>(),
            expected
        );
        assert_eq!(data["type"], key("TYPE"));
        assert_eq!(data[key("KEY_VERSION")], key("VERSION"));
        assert_eq!(data[key("KEY_TIME")], "1767225600000");
        assert_eq!(data[key("KEY_REF")], "02".repeat(16));
        for (field, pattern) in [("KEY_NODE", "NODE_ID"), ("KEY_REF", "REF")] {
            let whole = Regex::new(&format!("^(?:{})$", patterns[pattern])).expect("pattern");
            assert!(whole.is_match(&data[key(field)]), "{field}");
        }
    }
}
