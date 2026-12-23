use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::{HeaderValue, McpServer, SecretEnv, header_value};

const PROTOCOL_VERSION: &str = "2025-06-18";
const SESSION_HEADER: &str = "mcp-session-id";
const MAX_PAGES: usize = 20;
pub const DEFAULT_TTL: Duration = Duration::from_secs(300);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
pub const CALL_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInfo {
    pub name: String,
    pub input_schema: Value,
}

pub struct ToolCatalog {
    http: reqwest::Client,
    ttl: Duration,
    cache: Mutex<BTreeMap<String, (Instant, Vec<ToolInfo>)>>,
}

impl ToolCatalog {
    pub fn new(ttl: Duration) -> Result<Self, String> {
        home_tls::install_crypto_provider();
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.without_url().to_string())?;
        Ok(Self {
            http,
            ttl,
            cache: Mutex::default(),
        })
    }

    fn last_known(&self, server: &str) -> Option<Vec<ToolInfo>> {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(server)
            .map(|(_, tools)| tools.clone())
    }

    fn cached(&self, server: &str) -> Option<Vec<ToolInfo>> {
        let cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .get(server)
            .filter(|(fetched, _)| fetched.elapsed() < self.ttl)
            .map(|(_, tools)| tools.clone())
    }

    fn remember(&self, server: &str, tools: &[ToolInfo]) {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.insert(server.to_owned(), (Instant::now(), tools.to_vec()));
    }

    pub async fn tools(
        &self,
        server: &str,
        definition: &McpServer,
        secrets: &SecretEnv,
    ) -> Result<Vec<String>, String> {
        let tools = self.describe(server, definition, secrets).await?;
        Ok(tools.into_iter().map(|tool| tool.name).collect())
    }

    pub async fn describe(
        &self,
        server: &str,
        definition: &McpServer,
        secrets: &SecretEnv,
    ) -> Result<Vec<ToolInfo>, String> {
        if let Some(tools) = self.cached(server) {
            return Ok(tools);
        }
        let lookup = |name: &str| {
            secrets
                .0
                .get(name)
                .cloned()
                .or_else(|| std::env::var(name).ok())
                .filter(|value| !value.trim().is_empty())
        };
        let (token, headers) = credentials(definition, &lookup);
        let session = Session {
            http: &self.http,
            url: &definition.url,
            token: token.as_deref(),
            headers: &headers,
        };
        match session.list().await {
            Ok(tools) => {
                self.remember(server, &tools);
                Ok(tools)
            }
            Err(error) => {
                let known = self.last_known(server).ok_or_else(|| error.clone())?;
                eprintln!(
                    "{}",
                    json!({ "event": "mcp_tools_stale", "server": server, "error": error })
                );
                Ok(known)
            }
        }
    }
}

fn credentials(
    definition: &McpServer,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> (Option<String>, Vec<(String, String)>) {
    let token = definition.bearer_env().and_then(lookup);
    let mut headers = Vec::new();
    for (name, value) in &definition.headers {
        if name.eq_ignore_ascii_case("authorization") {
            continue;
        }
        match header_value(value) {
            Ok(HeaderValue::Literal(literal)) => {
                headers.push((name.clone(), literal.to_owned()));
            }
            Ok(HeaderValue::Env(env)) => {
                if let Some(resolved) = lookup(env) {
                    headers.push((name.clone(), resolved));
                }
            }
            Ok(HeaderValue::BearerEnv(env)) => {
                if let Some(resolved) = lookup(env) {
                    headers.push((name.clone(), format!("Bearer {resolved}")));
                }
            }
            Err(_) => {}
        }
    }
    (token, headers)
}

pub async fn call_tool(
    definition: &McpServer,
    tool: &str,
    arguments: Value,
) -> Result<Value, String> {
    home_tls::install_crypto_provider();
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(CALL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.without_url().to_string())?;
    let lookup = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    };
    let (token, headers) = credentials(definition, &lookup);
    let session = Session {
        http: &http,
        url: &definition.url,
        token: token.as_deref(),
        headers: &headers,
    };
    session.call(tool, arguments).await
}

struct Session<'a> {
    http: &'a reqwest::Client,
    url: &'a str,
    token: Option<&'a str>,
    headers: &'a [(String, String)],
}

impl Session<'_> {
    async fn open(&self) -> Result<Option<String>, String> {
        let initialize = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "agent-host", "version": env!("CARGO_PKG_VERSION") },
            },
        });
        let (session_id, _) = self.post(None, &initialize, Some(1)).await?;
        let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        self.post(session_id.as_deref(), &initialized, None).await?;
        Ok(session_id)
    }

    async fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let session_id = self.open().await?;
        let request = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments },
        });
        let (_, result) = self.post(session_id.as_deref(), &request, Some(2)).await?;
        Ok(result.unwrap_or(Value::Null))
    }

    async fn list(&self) -> Result<Vec<ToolInfo>, String> {
        let session_id = self.open().await?;
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for page in 0..MAX_PAGES {
            let id = u64::try_from(page).unwrap_or(0) + 2;
            let params = cursor
                .as_ref()
                .map_or_else(|| json!({}), |cursor| json!({ "cursor": cursor }));
            let request =
                json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list", "params": params });
            let (_, result) = self.post(session_id.as_deref(), &request, Some(id)).await?;
            let result = result.unwrap_or(Value::Null);
            tools.extend(listed_tools(&result));
            cursor = result["nextCursor"]
                .as_str()
                .filter(|next| !next.is_empty())
                .map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        tools.sort_by(|left, right| left.name.cmp(&right.name));
        tools.dedup_by(|left, right| left.name == right.name);
        Ok(tools)
    }

    async fn post(
        &self,
        session: Option<&str>,
        body: &Value,
        id: Option<u64>,
    ) -> Result<(Option<String>, Option<Value>), String> {
        let mut request = self
            .http
            .post(self.url)
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            )
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string());
        if let Some(token) = self.token {
            request = request.bearer_auth(token);
        }
        for (name, value) in self.headers {
            request = request.header(name.as_str(), value.as_str());
        }
        if let Some(session) = session {
            request = request.header(SESSION_HEADER, session);
        }
        let response = request
            .send()
            .await
            .map_err(|error| error.without_url().to_string())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("MCP server answered {status}"));
        }
        let session_id = response
            .headers()
            .get(SESSION_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let Some(id) = id else {
            return Ok((session_id, None));
        };
        let text = response
            .text()
            .await
            .map_err(|error| error.without_url().to_string())?;
        response_result(&text, id).map(|result| (session_id, Some(result)))
    }
}

fn response_result(text: &str, id: u64) -> Result<Value, String> {
    candidates(text)
        .into_iter()
        .find(|message| message["id"].as_u64() == Some(id))
        .ok_or_else(|| "MCP server sent no response".to_owned())
        .and_then(|message| {
            message.get("error").map_or_else(
                || Ok(message["result"].clone()),
                |error| Err(format!("MCP error: {error}")),
            )
        })
}

fn candidates(text: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(text).map_or_else(
        |_| {
            text.lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .filter_map(|data| serde_json::from_str(data.trim()).ok())
                .collect()
        },
        |value| vec![value],
    )
}

fn listed_tools(result: &Value) -> Vec<ToolInfo> {
    result["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| {
                    Some(ToolInfo {
                        name: tool["name"].as_str()?.to_owned(),
                        input_schema: tool["inputSchema"].clone(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_names(result: &Value) -> Vec<String> {
        listed_tools(result)
            .into_iter()
            .map(|tool| tool.name)
            .collect()
    }

    #[test]
    fn reads_plain_and_event_stream_responses() {
        let plain = r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"a"},{"name":"b"}]}}"#;
        assert_eq!(
            tool_names(&response_result(plain, 2).unwrap()),
            vec!["a", "b"]
        );
        let stream = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[{\"name\":\"c\"}]}}\n\n";
        assert_eq!(tool_names(&response_result(stream, 3).unwrap()), vec!["c"]);
    }

    #[test]
    fn errors_and_missing_responses_fail() {
        let error = r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"no"}}"#;
        assert!(response_result(error, 2).is_err());
        assert!(response_result("", 2).is_err());
        assert!(response_result(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#, 2).is_err());
    }
}
