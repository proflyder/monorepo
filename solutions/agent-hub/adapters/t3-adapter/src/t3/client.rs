use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::{Client, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::http::{body, loopback_client, send};
use super::reply::tool_result;
use super::sse::SseParser;
use super::subscription::McpSubscription;
use super::{AccessToken, EventFeed, Origin, T3Error, Topic};

const PROTOCOL: &str = "2026-07-28";
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const OPEN_TIMEOUT: Duration = Duration::from_secs(20);
const HEARTBEAT: Duration = Duration::from_secs(15);
const MAX_BODY_BYTES: usize = 1024 * 1024;
const EVENT_STREAM: &str = "text/event-stream";

pub trait Credentials: Send + Sync + 'static {
    fn current(&self) -> Option<AccessToken>;

    fn reject(&self, session: i64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Launch,
    List,
    Read,
    Send,
    Interrupt,
    Projects,
}

impl Tool {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Launch => "t3_thread_launch",
            Self::List => "t3_thread_list",
            Self::Read => "t3_thread_read",
            Self::Send => "t3_thread_send",
            Self::Interrupt => "t3_thread_interrupt",
            Self::Projects => "t3_project_list",
        }
    }
}

#[derive(Debug)]
pub struct T3Client<C> {
    http: Client,
    origin: Origin,
    pub(super) credentials: C,
}

impl<C: Credentials> T3Client<C> {
    pub fn new(origin: Origin, credentials: C) -> Result<Self, reqwest::Error> {
        Ok(Self {
            http: loopback_client()?,
            origin,
            credentials,
        })
    }

    pub(super) async fn call<T: DeserializeOwned>(
        &self,
        tool: Tool,
        arguments: Value,
    ) -> Result<T, T3Error> {
        let name = tool.as_str();
        let params = json!({ "name": name, "arguments": arguments });
        let exchange = async {
            let response = self.post("tools/call", name, params).await?;
            let streamed = is_event_stream(&response);
            tool_result(&body(response, MAX_BODY_BYTES).await?, streamed)
        };
        tokio::time::timeout(CALL_TIMEOUT, exchange)
            .await
            .map_err(|_| T3Error::Interrupted)?
    }

    async fn post(
        &self,
        method: &'static str,
        name: &'static str,
        mut params: Value,
    ) -> Result<Response, T3Error> {
        let token = self.credentials.current().ok_or(T3Error::Unauthorized)?;
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": PROTOCOL,
            "io.modelcontextprotocol/clientCapabilities": {
                "extensions": { "io.modelcontextprotocol/events": {} },
            },
            "io.modelcontextprotocol/clientInfo": {
                "name": "t3-adapter",
                "version": env!("CARGO_PKG_VERSION"),
            },
        });
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let request = self
            .http
            .post(self.origin.at("/mcp"))
            .bearer_auth(token.secret.expose())
            .header(ACCEPT, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .header("mcp-method", method)
            .header("mcp-name", name)
            .header("mcp-protocol-version", PROTOCOL)
            .body(message.to_string());
        let response = send(request).await?;
        match response.status() {
            StatusCode::OK => Ok(response),
            StatusCode::UNAUTHORIZED => {
                self.credentials.reject(token.session);
                Err(T3Error::Unauthorized)
            }
            status if status.is_server_error() => Err(T3Error::Interrupted),
            status if status.is_client_error() => Err(T3Error::Refused),
            _ => Err(T3Error::Unexpected),
        }
    }
}

impl<C: Credentials> EventFeed for T3Client<C> {
    type Subscription = McpSubscription;

    async fn subscribe(
        &self,
        topic: Topic,
        cursor: Option<String>,
    ) -> Result<McpSubscription, T3Error> {
        let name = topic.as_str();
        let params = json!({
            "name": name,
            "arguments": { "includeSubagentChildren": topic.includes_children() },
            "cursor": cursor,
            "heartbeatMs": u64::try_from(HEARTBEAT.as_millis()).unwrap_or(u64::MAX),
        });
        let response = tokio::time::timeout(OPEN_TIMEOUT, self.post("events/stream", name, params))
            .await
            .map_err(|_| T3Error::Interrupted)??;
        if !is_event_stream(&response) {
            return Err(T3Error::Unexpected);
        }
        Ok(McpSubscription::new(
            response,
            topic,
            SseParser::new(MAX_BODY_BYTES),
            HEARTBEAT * 3,
        ))
    }
}

fn is_event_stream(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with(EVENT_STREAM))
}
