use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use agent_names::{AgentNames, Offer, Project, Refusal, Wish};
use agent_work::{
    AgentChoice, AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkError,
    WorkFuture, WorkList, WorkResult, WorkStatus,
};
use agent_work_hub::Failure;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use home_secret::Token;
use serde_json::{Value, json};

use crate::config::{AGENTS_SERVER, AGENTS_TOKEN_ENV, AgentsConfig, InstanceConfig, McpServer};
use crate::store::Store;
use crate::work_tools;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const HUB_NOT_READY: &str = "Помощник не зарегистрирован на узле или его ключ не читается.";
pub const MAX_TITLE_CHARS: usize = 80;
const LIST_LIMIT: u32 = 100;

pub struct Agents {
    hub: Option<Arc<dyn WorkList>>,
    names: AgentNames,
    target: Option<String>,
    locked: bool,
    titles: Option<Arc<Store>>,
    token: Token,
}

#[must_use]
pub fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn register(config: &mut InstanceConfig, token: &str) {
    let Some(agents) = &config.agents else {
        return;
    };
    let url = format!("http://{}/mcp", agents.listen);
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        format!("Bearer ${{{AGENTS_TOKEN_ENV}}}"),
    );
    config.mcp_servers.insert(
        AGENTS_SERVER.to_owned(),
        McpServer {
            url,
            token_env: None,
            headers,
            builtin: true,
            description: Some("coding agents this instance may start and follow".to_owned()),
            login: None,
        },
    );
    if let Some(process) = config.process_mut() {
        process
            .secret_env
            .0
            .insert(AGENTS_TOKEN_ENV.to_owned(), token.to_owned());
    }
}

fn load_names(settings: &AgentsConfig) -> AgentNames {
    let read = |path: &PathBuf| {
        std::fs::read(path)
            .map_err(|error| format!("{}: {error}", path.display()))
            .and_then(|data| AgentNames::parse(&data))
    };
    let mut names = settings
        .names_file
        .as_ref()
        .map_or_else(|| Ok(AgentNames::default()), read)
        .unwrap_or_else(|error| {
            eprintln!(
                "agent-host: warning: spoken agent names and shared worker rules are unavailable: {error}"
            );
            AgentNames::default()
        });
    if let Some(rules) = &settings.prompt_rules {
        rules.trim().clone_into(&mut names.prompt_rules);
    }
    names
}

fn unavailable(spoken: &str, refusal: &Refusal) -> String {
    let reason = if refusal.ambiguous {
        "matches several projects"
    } else {
        "is not available to this instance"
    };
    format!(
        "project {spoken} {reason}; available projects: {}",
        refusal.available.join(", ")
    )
}

impl Agents {
    #[must_use]
    pub fn new(hub: Option<Arc<dyn WorkList>>, settings: &AgentsConfig, token: String) -> Self {
        Self {
            hub,
            names: load_names(settings),
            target: settings.target.clone(),
            locked: settings.locked,
            titles: None,
            token: Token::new(token),
        }
    }

    #[must_use]
    pub fn with_titles(mut self, store: Arc<Store>) -> Self {
        self.titles = Some(store);
        self
    }

    #[must_use]
    pub const fn locked(&self) -> bool {
        self.locked
    }

    pub fn hub(&self) -> Result<&dyn WorkList, WorkError> {
        self.hub
            .as_deref()
            .ok_or_else(|| WorkError::new("not_enrolled", HUB_NOT_READY))
    }

    pub fn router(self: Arc<Self>) -> Router {
        Router::new().route("/mcp", post(handle)).with_state(self)
    }

    pub async fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        work_tools::call(self, name, args).await
    }

    pub fn pinned_target(&self) -> Result<&str, WorkError> {
        self.target.as_deref().ok_or_else(|| {
            WorkError::new(
                "target_needed",
                "no project is configured; set agents.target in the workspace overlay",
            )
        })
    }

    fn check_lock(&self, request: &StartWork) -> Result<(), WorkError> {
        let locked = |key: &str| {
            let words = format!("{key} is locked by the instance config; omit it");
            Err(WorkError::new("locked", words))
        };
        let pinned = self.pinned_target()?;
        if request
            .target
            .as_deref()
            .is_some_and(|given| !given.eq_ignore_ascii_case(pinned))
        {
            return locked("project");
        }
        let agent = &request.agent;
        for (key, given) in [
            ("provider", &agent.provider),
            ("model", &agent.model),
            ("reasoning_level", &agent.effort),
            ("machine", &agent.machine),
        ] {
            if given.is_some() {
                return locked(key);
            }
        }
        Ok(())
    }

    async fn resolved(&self, hub: &dyn WorkList, spoken: &str) -> Result<Target, WorkError> {
        let mut targets = hub.targets().await?;
        let live: Vec<Project<'_>> = targets
            .iter()
            .map(|target| Project {
                id: &target.id,
                name: &target.name,
            })
            .collect();
        let index = self
            .names
            .project(&live, spoken)
            .map_err(|refusal| WorkError::new("target_unknown", unavailable(spoken, &refusal)))?;
        Ok(targets.swap_remove(index))
    }

    fn chosen(&self, target: &Target, agent: AgentChoice) -> Result<AgentChoice, WorkError> {
        let wish = Wish {
            provider: agent.provider.as_deref(),
            model: agent.model.as_deref(),
            effort: agent.effort.as_deref(),
        };
        let offers: Vec<Offer<'_>> = target
            .agents
            .iter()
            .map(|agent| Offer {
                provider: &agent.provider,
                model: &agent.model,
                efforts: &agent.efforts,
            })
            .collect();
        match self.names.choice(&offers, wish) {
            Ok(None) => Ok(agent),
            Ok(Some(chosen)) => Ok(AgentChoice {
                provider: Some(chosen.provider),
                model: Some(chosen.model),
                effort: chosen.effort,
                machine: agent.machine,
            }),
            Err(_) => Err(not_offered(&offers)),
        }
    }

    async fn start_named(&self, mut request: StartWork) -> Result<Started, WorkError> {
        let hub = self.hub()?;
        if request.text.trim().is_empty() {
            return Err(WorkError::new("refused", "prompt is required"));
        }
        if self.locked() {
            self.check_lock(&request)?;
            request.target = Some(self.pinned_target()?.to_owned());
        } else {
            let spoken = request
                .target
                .as_deref()
                .or(self.target.as_deref())
                .ok_or_else(|| WorkError::new("target_needed", "project is required"))?;
            let target = self.resolved(hub, spoken).await?;
            request.agent = self.chosen(&target, request.agent)?;
            request.target = Some(target.id);
        }
        let task = request.text;
        request.title = request
            .title
            .or_else(|| task.trim().lines().next().map(str::to_owned));
        request.text = self
            .names
            .worker_prompt(&task)
            .map_err(|_| WorkError::new("text_size", "prompt is too long"))?;
        self.launch(request).await
    }

    pub async fn launch(&self, request: StartWork) -> Result<Started, WorkError> {
        let title: Option<String> = request
            .title
            .as_deref()
            .map(|title| title.chars().take(MAX_TITLE_CHARS).collect());
        let started = self.hub()?.start(request).await?;
        if let (Some(titles), Some(title)) = (&self.titles, title)
            && let Err(error) = titles.remember_task(&started.id, &title)
        {
            eprintln!(
                "{}",
                json!({ "event": "agent_task_title_not_saved", "error": error.to_string() })
            );
        }
        Ok(started)
    }

    fn name_task(&self, row: &mut Value) {
        let title = self
            .titles
            .as_ref()
            .zip(row["threadId"].as_str())
            .and_then(|(titles, id)| titles.task_title(id));
        if let (Some(title), Some(row)) = (title, row.as_object_mut()) {
            row.insert("title".to_owned(), json!(title));
        }
    }
}

fn not_offered(offers: &[Offer<'_>]) -> WorkError {
    if offers.is_empty() {
        let failure = Failure::AgentChosenByNode;
        return WorkError::new(failure.code(), failure.text());
    }
    let failure = Failure::AgentNotAllowed;
    let offered: Vec<String> = offers
        .iter()
        .map(|offer| {
            let efforts = offer.efforts.join(", ");
            format!("{} {} ({efforts})", offer.provider, offer.model)
        })
        .collect();
    let text = format!("{} Есть: {}.", failure.text(), offered.join("; "));
    WorkError::new(failure.code(), text)
}

impl AgentWork for Agents {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        Box::pin(async move {
            let mut targets = self.hub()?.targets().await?;
            if self.locked {
                let pinned = self.pinned_target()?;
                targets.retain(|target| target.id.eq_ignore_ascii_case(pinned));
            }
            Ok(targets)
        })
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        Box::pin(self.start_named(request))
    }

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus> {
        Box::pin(async move {
            let mut status = self.hub()?.status(id).await?;
            self.name_task(&mut status.detail);
            Ok(status)
        })
    }

    fn result<'a>(&'a self, id: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        Box::pin(async move { self.hub()?.result(id, after).await })
    }

    fn send(&self, request: SendWork) -> WorkFuture<'_, Sent> {
        Box::pin(async move { self.hub()?.send(request).await })
    }

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value> {
        Box::pin(async move { self.hub()?.stop(id).await })
    }
}

impl WorkList for Agents {
    fn list(&self, query: ListWork) -> WorkFuture<'_, Value> {
        Box::pin(async move {
            let mut listed = self.hub()?.list(query).await?;
            let rows = listed.get_mut("threads").and_then(Value::as_array_mut);
            if let Some(rows) = rows {
                rows.iter_mut().for_each(|row| self.name_task(row));
            }
            Ok(listed)
        })
    }
}

#[must_use]
pub fn tool_list(locked: bool) -> Value {
    let thread = json!({ "type": "string", "description": "threadId of an agent thread" });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
        })
    };
    json!([
        tool(
            "agent_threads",
            "List the agent threads this instance may see.",
            json!({
                "limit": { "type": "integer", "minimum": 1, "maximum": LIST_LIMIT },
                "recent_hours": { "type": "integer", "minimum": 1, "maximum": 168 },
            }),
            &[]
        ),
        start_tool(locked),
        tool(
            "agent_thread_status",
            "Status of one agent thread.",
            json!({ "thread_id": thread }),
            &["thread_id"]
        ),
        tool(
            "agent_thread_send",
            "Send a message to an agent thread started by this instance.",
            json!({
                "thread_id": thread,
                "text": { "type": "string" },
            }),
            &["thread_id", "text"]
        ),
        tool(
            "agent_thread_result",
            "Result of the latest turn after a sequence cursor.",
            json!({
                "thread_id": thread,
                "after_seq": { "type": "integer", "minimum": 0 },
            }),
            &["thread_id"]
        ),
        tool(
            "agent_thread_stop",
            "Stop an agent thread started by this instance.",
            json!({ "thread_id": thread }),
            &["thread_id"]
        ),
    ])
}

fn start_tool(locked: bool) -> Value {
    let mut properties = json!({
        "prompt": { "type": "string" },
        "title": { "type": "string" },
    });
    let project = json!({ "type": "string", "description": "project name as the owner said it, or a project id" });
    let mut required = vec!["prompt"];
    let place = if locked {
        "Project, provider, model, reasoning level and machine are locked by the instance config: omit them; a different value is rejected."
    } else {
        properties["project"] = project;
        for (key, description) in [
            ("provider", "omit unless the owner named an agent"),
            (
                "model",
                "agent or model as the owner said it; omit for the default",
            ),
            (
                "reasoning_level",
                "effort as the owner said it; omit for the default",
            ),
        ] {
            properties[key] = json!({ "type": "string", "description": description });
        }
        required.push("project");
        "The machine of the owner offers a list of agents per project and takes the first one by default; a refusal names what it offers."
    };
    json!({
        "name": "agent_thread_start",
        "description": format!("Start a visible agent thread. Call only after the owner explicitly confirmed this exact start in a previous turn. {place}"),
        "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
    })
}

pub fn authorized(headers: &HeaderMap, token: &Token) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|given| token.ct_eq(given))
}

async fn handle(
    State(tools): State<Arc<Agents>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !authorized(&headers, &tools.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return rpc_error(&Value::Null, -32700, "parse error");
    };
    let id = request["id"].clone();
    if id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "agent-host-agents", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list(tools.locked()) }),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or_default();
            let args = &request["params"]["arguments"];
            match tools.call_tool(name, args).await {
                Ok(value) => json!({
                    "content": [{ "type": "text", "text": value.to_string() }],
                    "isError": false,
                }),
                Err(error) => json!({
                    "content": [{ "type": "text", "text": error }],
                    "isError": true,
                }),
            }
        }
        _ => return rpc_error(&id, -32601, "method not found"),
    };
    axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

pub fn rpc_error(id: &Value, code: i64, message: &str) -> Response {
    axum::Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }))
        .into_response()
}
