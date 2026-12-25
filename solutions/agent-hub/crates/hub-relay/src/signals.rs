use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use data_encoding::HEXLOWER;
use home_secret::Token;
use hub_protocol::common::{Signal, SignalAck, SignalKind};
use hub_protocol::key::NodeId;
use hub_protocol::port::{SignalSink, SignalUndelivered};
use hub_protocol::signal;
use reqwest::redirect::Policy;
use reqwest::{Client, Url};
use serde::Serialize;
use tokio::time::Instant;

use crate::lock;

const TIMEOUT: Duration = Duration::from_secs(5);
const WINDOW: Duration = Duration::from_secs(60);
const SIGNALS_PER_MINUTE: u32 = 60;

pub async fn forward_signal(
    node: &NodeId,
    signal: Signal,
    sink: &impl SignalSink,
) -> Option<SignalAck> {
    let signal = signal::accept(node, signal).ok()?;
    let signal_id = signal.signal_id.clone();
    sink.deliver(signal).await.ok()?;
    Some(SignalAck {
        signal_id,
        ..SignalAck::default()
    })
}

#[derive(Debug, Default)]
pub struct SignalBudget(Mutex<HashMap<NodeId, (Instant, u32)>>);

impl SignalBudget {
    pub fn spend(&self, node: &NodeId) -> bool {
        let now = Instant::now();
        let mut windows = lock(&self.0);
        windows.retain(|_, (start, _)| now - *start < WINDOW);
        let (_, spent) = windows.entry(node.clone()).or_insert((now, 0));
        *spent += 1;
        let spent = *spent;
        drop(windows);
        spent <= SIGNALS_PER_MINUTE
    }
}

#[derive(Serialize)]
struct SignalBody<'a> {
    signal_id: String,
    kind: &'static str,
    node_id: &'a str,
    #[serde(rename = "ref")]
    reference: String,
    occurred_at_unix_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the push client cannot be built")]
pub struct PushClientError;

pub struct HttpSink {
    client: Client,
    url: Url,
    token: Token,
}

impl HttpSink {
    pub fn new(url: Url, token: Token) -> Result<Self, PushClientError> {
        let client = home_tls::public_https_client()
            .map_err(|_| PushClientError)?
            .timeout(TIMEOUT)
            .redirect(Policy::none())
            .build()
            .map_err(|_| PushClientError)?;
        Ok(Self { client, url, token })
    }
}

impl SignalSink for HttpSink {
    async fn deliver(&self, signal: Signal) -> Result<(), SignalUndelivered> {
        let kind = signal
            .kind
            .as_known()
            .and_then(kind_name)
            .ok_or(SignalUndelivered)?;
        let body = serde_json::to_vec(&SignalBody {
            signal_id: HEXLOWER.encode(&signal.signal_id),
            kind,
            node_id: &signal.node_id,
            reference: HEXLOWER.encode(&signal.r#ref),
            occurred_at_unix_ms: signal.occurred_at_unix_ms,
        })
        .map_err(|_| SignalUndelivered)?;
        let response = self
            .client
            .post(self.url.clone())
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| SignalUndelivered)?;
        if response.status().is_success() {
            Ok(())
        } else {
            tracing::warn!(status = response.status().as_u16(), "push refused a signal");
            Err(SignalUndelivered)
        }
    }
}

pub enum PushSink {
    Http(HttpSink),
    Disabled,
}

impl SignalSink for PushSink {
    async fn deliver(&self, signal: Signal) -> Result<(), SignalUndelivered> {
        match self {
            Self::Http(sink) => sink.deliver(signal).await,
            Self::Disabled => Err(SignalUndelivered),
        }
    }
}

const fn kind_name(kind: SignalKind) -> Option<&'static str> {
    match kind {
        SignalKind::SIGNAL_KIND_FINISHED => Some("finished"),
        SignalKind::SIGNAL_KIND_FAILED => Some("failed"),
        SignalKind::SIGNAL_KIND_NEEDS_APPROVAL => Some("needs_approval"),
        SignalKind::SIGNAL_KIND_NEEDS_ANSWER => Some("needs_answer"),
        SignalKind::SIGNAL_KIND_RESOLVED => Some("resolved"),
        SignalKind::SIGNAL_KIND_UNSPECIFIED => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Bytes;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use hub_testing::{MemorySignals, signal};
    use tokio::net::TcpListener;

    use super::*;

    fn node() -> NodeId {
        NodeId::parse(&"a".repeat(32)).expect("node")
    }

    #[tokio::test]
    async fn only_a_delivered_signal_of_the_same_node_is_acknowledged() {
        let node = node();
        let other = NodeId::parse(&"b".repeat(32)).expect("node");
        let signals = MemorySignals::default();
        assert_eq!(forward_signal(&other, signal(&node), &signals).await, None);
        assert_eq!(signals.delivered(), Vec::new());
        let ack = forward_signal(&node, signal(&node), &signals).await;
        assert_eq!(ack.expect("ack").signal_id, signal(&node).signal_id);
        assert_eq!(signals.delivered(), vec![signal(&node)]);
        signals.refuse(true);
        assert_eq!(forward_signal(&node, signal(&node), &signals).await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_node_cannot_flood_the_push_service() {
        let budget = SignalBudget::default();
        let node = node();
        for _ in 0..SIGNALS_PER_MINUTE {
            assert!(budget.spend(&node));
        }
        assert!(!budget.spend(&node));
        tokio::time::advance(WINDOW).await;
        assert!(budget.spend(&node));
    }

    async fn push_service(status: StatusCode) -> (HttpSink, Arc<Mutex<Vec<(String, Bytes)>>>) {
        let received = Arc::new(Mutex::new(Vec::new()));
        let seen = received.clone();
        let app = Router::new().route(
            "/signals",
            post(move |headers: HeaderMap, body: Bytes| async move {
                let token = headers["authorization"].to_str().expect("text").to_owned();
                lock(&seen).push((token, body));
                status
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        let url = format!("http://{address}/signals").parse().expect("url");
        let sink = HttpSink::new(url, Token::new("push-token")).expect("sink");
        (sink, received)
    }

    #[tokio::test]
    async fn the_push_service_gets_identifiers_only() {
        let (sink, received) = push_service(StatusCode::NO_CONTENT).await;
        sink.deliver(signal(&node())).await.expect("delivered");
        let (token, body) = lock(&received).pop().expect("request");
        assert_eq!(token, "Bearer push-token");
        let body: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(
            body,
            serde_json::json!({
                "signal_id": "01".repeat(16),
                "kind": "needs_approval",
                "node_id": node().as_str(),
                "ref": "02".repeat(16),
                "occurred_at_unix_ms": 1_767_225_600_000_i64,
            })
        );
    }

    #[tokio::test]
    async fn a_refusal_or_a_redirect_is_not_a_delivery() {
        for status in [StatusCode::UNAUTHORIZED, StatusCode::TEMPORARY_REDIRECT] {
            let (sink, _) = push_service(status).await;
            assert!(sink.deliver(signal(&node())).await.is_err());
        }
        assert!(PushSink::Disabled.deliver(signal(&node())).await.is_err());
    }
}
