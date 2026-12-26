use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{
    Detail, EventId, FeedItem, Milestone, RequestId, RunId, SseParser, T3Error, ThreadId, Topic,
    WaitKind,
};

#[derive(Deserialize)]
struct Reply {
    result: Option<ToolResult>,
    error: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolResult {
    #[serde(default)]
    is_error: bool,
    structured_content: Option<Value>,
}

pub fn tool_result<T: DeserializeOwned>(body: &[u8], streamed: bool) -> Result<T, T3Error> {
    let reply = if streamed {
        streamed_reply(body)?
    } else {
        serde_json::from_slice(body).map_err(|_| T3Error::Unexpected)?
    };
    if reply.error.is_some() {
        return Err(T3Error::Refused);
    }
    let result = reply.result.ok_or(T3Error::Unexpected)?;
    if result.is_error {
        return Err(T3Error::Refused);
    }
    let content = result.structured_content.ok_or(T3Error::Unexpected)?;
    serde_json::from_value(content).map_err(|_| T3Error::Unexpected)
}

fn streamed_reply(body: &[u8]) -> Result<Reply, T3Error> {
    SseParser::new(body.len() + 1)
        .push(body)
        .map_err(|_| T3Error::Unexpected)?
        .iter()
        .filter_map(|event| serde_json::from_slice::<Reply>(event).ok())
        .find(|reply| reply.result.is_some() || reply.error.is_some())
        .ok_or(T3Error::Interrupted)
}

#[derive(Deserialize)]
struct Notification {
    method: Option<String>,
    #[serde(default)]
    params: Params,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Params {
    cursor: Option<String>,
    #[serde(default)]
    truncated: bool,
    event_id: Option<String>,
    timestamp: Option<String>,
    data: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventData {
    r#type: String,
    thread_id: String,
    outcome: Option<String>,
    request_id: Option<String>,
    run_id: Option<String>,
    kind: Option<String>,
}

pub fn feed_item(topic: Topic, message: &[u8]) -> Result<Option<FeedItem>, T3Error> {
    let Notification { method, params } =
        serde_json::from_slice(message).map_err(|_| T3Error::Unexpected)?;
    let method = method.ok_or(T3Error::Interrupted)?;
    match method.as_str() {
        "notifications/events/active" => Ok(Some(FeedItem::Opened {
            cursor: params.cursor,
            truncated: params.truncated,
        })),
        "notifications/events/heartbeat" => Ok(Some(FeedItem::Position {
            cursor: params.cursor,
        })),
        "notifications/events/event" => {
            let cursor = params.cursor.clone();
            Ok(Some(match milestone(topic, params) {
                Some(milestone) => FeedItem::Milestone { cursor, milestone },
                None => FeedItem::Unreadable { cursor },
            }))
        }
        "notifications/events/terminated" => Err(T3Error::Interrupted),
        _ => Ok(None),
    }
}

fn milestone(topic: Topic, params: Params) -> Option<Milestone> {
    let data: EventData = serde_json::from_value(params.data?).ok()?;
    if data.r#type != topic.as_str() {
        return None;
    }
    let request = || RequestId::parse(data.request_id.as_deref()?);
    let detail = match topic {
        Topic::RunSettled => match data.outcome.as_deref()? {
            "completed" => Detail::Completed,
            "failed" => Detail::Failed,
            "interrupted" | "cancelled" => Detail::Ended,
            _ => return None,
        },
        Topic::NeedsInput => Detail::Waits {
            request: request()?,
            kind: match data.kind.as_deref()? {
                "approval" => WaitKind::Approval,
                "user_input" => WaitKind::Question,
                _ => return None,
            },
        },
        Topic::InputResolved => Detail::Resolved {
            request: request()?,
        },
    };
    Some(Milestone {
        id: EventId::parse(&params.event_id?)?,
        thread: ThreadId::parse(&data.thread_id)?,
        run: data.run_id.as_deref().and_then(RunId::parse),
        occurred_at_ms: unix_ms(&params.timestamp?)?,
        detail,
    })
}

pub fn unix_ms(timestamp: &str) -> Option<i64> {
    timestamp
        .parse::<Timestamp>()
        .ok()
        .map(Timestamp::as_millisecond)
}

#[cfg(test)]
mod tests {
    use rand::rngs::StdRng;
    use rand::{RngExt as _, SeedableRng as _};
    use serde_json::json;

    use super::*;

    fn event(data: &Value) -> Vec<u8> {
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/events/event",
            "params": {
                "eventId": "evt_1",
                "cursor": "e.4",
                "timestamp": "2026-01-01T00:00:00.500Z",
                "data": data,
            },
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn a_question_becomes_a_milestone_without_text() {
        let message = event(&json!({
            "type": "thread.needs_input", "threadId": "t-1", "requestId": "r-1",
            "kind": "user_input", "title": "canary",
        }));
        let item = feed_item(Topic::NeedsInput, &message).expect("message");
        assert_eq!(
            item,
            Some(FeedItem::Milestone {
                cursor: Some("e.4".to_owned()),
                milestone: Milestone {
                    id: EventId::parse("evt_1").expect("event"),
                    thread: ThreadId::parse("t-1").expect("thread"),
                    run: None,
                    occurred_at_ms: 1_767_225_600_500,
                    detail: Detail::Waits {
                        request: RequestId::parse("r-1").expect("request"),
                        kind: WaitKind::Question,
                    },
                },
            })
        );
    }

    #[test]
    fn an_event_with_unknown_values_is_reported_as_unreadable() {
        for data in [
            json!({}),
            json!({ "type": "thread.run_settled", "threadId": "t", "outcome": "paused" }),
            json!({ "type": "thread.needs_input", "threadId": "t", "outcome": "failed" }),
            json!({ "type": "thread.run_settled", "threadId": "a b", "outcome": "failed" }),
        ] {
            assert_eq!(
                feed_item(Topic::RunSettled, &event(&data)),
                Ok(Some(FeedItem::Unreadable {
                    cursor: Some("e.4".to_owned())
                })),
                "{data}"
            );
        }
    }

    #[test]
    fn the_end_of_a_stream_is_not_an_event() {
        let ended = br#"{"jsonrpc":"2.0","id":1,"result":{"resultType":"complete"}}"#;
        assert_eq!(
            feed_item(Topic::RunSettled, ended),
            Err(T3Error::Interrupted)
        );
        let other = br#"{"method":"notifications/message","params":{}}"#;
        assert_eq!(feed_item(Topic::RunSettled, other), Ok(None));
    }

    #[test]
    fn tool_failures_carry_no_message_onwards() {
        let refused = br#"{"result":{"isError":true,"content":[{"type":"text","text":"canary"}]}}"#;
        let failed = tool_result::<Value>(refused, false).expect_err("refused");
        assert_eq!(failed, T3Error::Refused);
        assert!(!format!("{failed}{failed:?}").contains("canary"));
        let rpc = br#"{"error":{"code":-32602,"message":"canary"}}"#;
        assert_eq!(tool_result::<Value>(rpc, false), Err(T3Error::Refused));
        let asks = br#"{"result":{"resultType":"input_required"}}"#;
        assert_eq!(tool_result::<Value>(asks, false), Err(T3Error::Unexpected));
    }

    #[test]
    fn a_reply_may_arrive_as_an_event_stream() {
        let body = b"data: {\"method\":\"notifications/progress\"}\n\ndata: {\"result\":{\"structuredContent\":7}}\n\n";
        assert_eq!(tool_result::<u8>(body, true), Ok(7));
        assert_eq!(tool_result::<u8>(b"", true), Err(T3Error::Interrupted));
    }

    #[test]
    fn mutated_messages_never_panic() {
        let sample = event(&json!({
            "type": "thread.run_settled", "threadId": "t", "outcome": "failed",
        }));
        let mut random = StdRng::seed_from_u64(3);
        for _ in 0..20_000 {
            let mut message = sample.clone();
            for _ in 0..random.random_range(1..6) {
                let at = random.random_range(0..message.len());
                message[at] = random.random();
            }
            message.truncate(random.random_range(0..=message.len()));
            let _ = feed_item(Topic::RunSettled, &message);
            let _ = tool_result::<Value>(&message, random.random());
        }
    }
}
