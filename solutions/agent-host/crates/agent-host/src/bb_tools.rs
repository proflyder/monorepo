use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use agent_work::{
    AgentWork, ListWork, SendWork, Sent, StartWork, Started, WorkError, WorkFuture, WorkList,
    WorkResult, WorkState, WorkStatus,
};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use bb_targets::{BbTargets, MAX_PROMPT_BYTES, Project, Refusal};
use home_secret::Token;
use serde_json::{Value, json};

use crate::config::{
    BB_SERVER, BB_TOKEN_ENV, BbConfig, BbDefaults, BbSpawnConfig, InstanceConfig, McpServer,
};
use crate::work_tools;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_TITLE_CHARS: usize = 80;
const STATUS_LIMIT: u32 = 100;
pub const MACHINE_UNAVAILABLE: &str = "машина недоступна";

pub trait Bridge: Send + Sync {
    fn call(&self, request: Value) -> crate::runner::BoxFuture<'_, Result<Value, String>>;
}

pub struct SshBridge {
    runner: forced_ssh::SshRunner,
}

impl SshBridge {
    pub fn from_env(config: &BbConfig) -> Result<Self, String> {
        let address = std::env::var(&config.address_env)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if address.is_empty() {
            return Err(format!("{} is not set", config.address_env));
        }
        Ok(Self {
            runner: forced_ssh::SshRunner::new(forced_ssh::Options {
                address,
                user: config.user.clone(),
                key_file: config.key_file.clone(),
                known_hosts_file: config.known_hosts_file.clone(),
                command: "bb-dispatch".to_owned(),
                timeout: Some(Duration::from_secs(config.timeout_s)),
                max_answer_bytes: Some(1 << 20),
            }),
        })
    }
}

impl Bridge for SshBridge {
    fn call(&self, request: Value) -> crate::runner::BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let payload = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
            let answer = self
                .runner
                .run(&payload)
                .await
                .map_err(|error| format!("bb bridge {}", error.class().as_str()))?;
            serde_json::from_slice(&answer.stdout)
                .map_err(|_| "bb bridge returned a malformed answer".to_owned())
        })
    }
}

pub struct BbTools {
    bridge: Arc<dyn Bridge>,
    defaults: BbDefaults,
    locked: bool,
    token: Token,
    names: BbTargets,
    hub: Option<Arc<dyn WorkList>>,
}

pub const PINNED_KEYS: [&str; 5] = ["project", "provider", "model", "reasoning_level", "machine"];

#[must_use]
pub fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn register(config: &mut InstanceConfig, token: &str) {
    let Some(bb) = &config.bb else {
        return;
    };
    let url = format!("http://{}/mcp", bb.listen);
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        format!("Bearer ${{{BB_TOKEN_ENV}}}"),
    );
    config.mcp_servers.insert(
        BB_SERVER.to_owned(),
        McpServer {
            url,
            token_env: None,
            headers,
            builtin: true,
            description: Some("bb threads of this instance's profiles".to_owned()),
            login: None,
        },
    );
    if let Some(process) = config.process_mut() {
        process
            .secret_env
            .0
            .insert(BB_TOKEN_ENV.to_owned(), token.to_owned());
    }
}

fn list_query(args: &Value) -> ListWork {
    let within = |key: &str, longest: u32| {
        let given = args[key].as_u64()?;
        Some(u32::try_from(given).unwrap_or(longest).clamp(1, longest))
    };
    ListWork {
        limit: within("limit", STATUS_LIMIT).unwrap_or(20),
        recent_hours: within("recent_hours", 168),
    }
}

impl BbTools {
    #[must_use]
    pub fn new(bridge: Arc<dyn Bridge>, defaults: BbDefaults, token: String) -> Arc<Self> {
        Self::with_lock(bridge, defaults, false, token)
    }

    #[must_use]
    pub fn with_lock(
        bridge: Arc<dyn Bridge>,
        defaults: BbDefaults,
        locked: bool,
        token: String,
    ) -> Arc<Self> {
        Arc::new(Self {
            bridge,
            defaults,
            locked,
            token: Token::new(token),
            names: BbTargets::default(),
            hub: None,
        })
    }

    #[must_use]
    pub fn with_spawn(self: Arc<Self>, spawn: &BbSpawnConfig) -> Arc<Self> {
        let names = spawn.targets_file.as_ref().map_or_else(
            || Ok(BbTargets::default()),
            |path| {
                std::fs::read(path)
                    .map_err(|error| format!("{}: {error}", path.display()))
                    .and_then(|data| BbTargets::parse(&data))
            },
        );
        let mut names = names.unwrap_or_else(|error| {
            eprintln!(
                "agent-host: warning: spoken bb names and shared worker rules are unavailable: {error}"
            );
            BbTargets::default()
        });
        if let Some(rules) = &spawn.prompt_rules {
            rules.trim().clone_into(&mut names.prompt_rules);
        }
        Arc::new(Self {
            bridge: Arc::clone(&self.bridge),
            defaults: self.defaults.clone(),
            locked: self.locked,
            token: self.token.clone(),
            names,
            hub: self.hub.clone(),
        })
    }

    #[must_use]
    pub fn with_hub(self: Arc<Self>, work: Arc<dyn WorkList>) -> Arc<Self> {
        Arc::new(Self {
            bridge: Arc::clone(&self.bridge),
            defaults: self.defaults.clone(),
            locked: self.locked,
            token: self.token.clone(),
            names: self.names.clone(),
            hub: Some(work),
        })
    }

    #[must_use]
    pub fn locked(&self) -> bool {
        self.locked
    }

    fn pinned(&self, key: &str) -> Option<&str> {
        match key {
            "project" => self.defaults.project.as_deref(),
            "provider" => self.defaults.provider.as_deref(),
            "model" => self.defaults.model.as_deref(),
            "machine" => self.defaults.machine.as_deref(),
            _ => self.defaults.reasoning_level.as_deref(),
        }
    }

    pub fn check_lock(&self, args: &Value) -> Result<(), String> {
        if !self.locked {
            return Ok(());
        }
        for key in PINNED_KEYS {
            let Some(given) = args[key]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            if self
                .pinned(key)
                .is_none_or(|pinned| !pinned.eq_ignore_ascii_case(given))
            {
                return Err(format!(
                    "{key} is locked by the instance config; omit it to use the configured value"
                ));
            }
        }
        Ok(())
    }

    pub fn router(self: Arc<Self>) -> Router {
        Router::new().route("/mcp", post(handle)).with_state(self)
    }

    async fn plugin(&self, method: &str, params: Value) -> Result<Value, String> {
        let answer = self
            .bridge
            .call(json!({ "method": method, "params": params }))
            .await?;
        if answer["ok"].as_bool() == Some(true) {
            Ok(answer["result"].clone())
        } else {
            Err(format!(
                "{}: {}",
                answer["code"].as_str().unwrap_or("bridge_error"),
                answer["speech"]
                    .as_str()
                    .unwrap_or("bb refused the request")
            ))
        }
    }

    pub async fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        if let Some(hub) = &self.hub {
            return self.call_hub(hub.as_ref(), name, args).await;
        }
        if name != "bb_threads" {
            return work_tools::call(self, name, args).await;
        }
        let query = list_query(args);
        let mut params = json!({ "limit": query.limit });
        if let Some(hours) = query.recent_hours {
            params["recentHours"] = json!(hours);
        }
        self.plugin("status", params).await
    }

    async fn call_hub(
        &self,
        hub: &dyn WorkList,
        name: &str,
        args: &Value,
    ) -> Result<Value, String> {
        match name {
            "bb_threads" => {
                let listed = hub.list(list_query(args)).await;
                return listed.map_err(|error| error.message);
            }
            "bb_thread_start" => {}
            _ => return work_tools::call(hub, name, args).await,
        }
        let spoken = argument(args, "project").ok_or("project is required")?;
        let targets = hub.targets().await.map_err(|error| error.message)?;
        let live: Vec<Project<'_>> = targets
            .iter()
            .map(|target| Project {
                id: &target.id,
                name: &target.name,
            })
            .collect();
        let (index, _) = self
            .names
            .project(&live, spoken)
            .map_err(|refusal| unavailable(spoken, &refusal))?;
        let task = argument(args, "prompt").ok_or("prompt is required")?;
        let prompt = self
            .names
            .worker_prompt(task)
            .map_err(|_| "prompt is too long")?;
        let mut args = args.clone();
        args["project"] = json!(targets[index].id);
        args["prompt"] = json!(prompt);
        work_tools::call(hub, name, &args).await
    }

    async fn thread(&self, id: &str) -> Result<Value, String> {
        let result = self
            .plugin("status", json!({ "limit": STATUS_LIMIT }))
            .await?;
        result["threads"]
            .as_array()
            .and_then(|threads| {
                threads
                    .iter()
                    .find(|row| row["threadId"] == id || row["id"] == id)
            })
            .cloned()
            .ok_or_else(|| format!("thread {id} is not visible to this instance"))
    }

    pub async fn resolve(&self, args: &Value) -> Result<Target, String> {
        let given = argument(args, "project");
        let targets = match (given, &self.defaults.project) {
            (None, None) => {
                return Err("project is required: no default project is configured".into());
            }
            _ => self.plugin("targets", json!({})).await?,
        };
        let projects = targets["projects"].as_array().cloned().unwrap_or_default();
        let project = match given {
            Some(spoken) => self.spoken_project(&projects, spoken)?,
            None => configured_project(
                &projects,
                self.defaults.project.as_deref().unwrap_or_default(),
            )?,
        };
        let choice = choose(project, args, &self.defaults, &self.names)?;
        let machine = argument(args, "machine")
            .map(str::to_owned)
            .or_else(|| self.defaults.machine.clone());
        Ok(Target {
            profile: project["profile"].clone(),
            project_id: project["projectId"].as_str().unwrap_or_default().to_owned(),
            choice,
            machine,
        })
    }

    fn spoken_project<'a>(&self, projects: &'a [Value], spoken: &str) -> Result<&'a Value, String> {
        let live: Vec<Project<'_>> = projects
            .iter()
            .map(|row| Project {
                id: row["projectId"].as_str().unwrap_or_default(),
                name: row["name"].as_str().unwrap_or_default(),
            })
            .collect();
        self.names
            .project(&live, spoken)
            .map(|(index, _)| &projects[index])
            .map_err(|refusal| unavailable(spoken, &refusal))
    }

    pub async fn pinned_target(&self) -> Result<Target, String> {
        self.resolve(&json!({})).await
    }

    pub async fn spawn_target(
        &self,
        target: &Target,
        title: &str,
        prompt: &str,
        idempotency_key: &str,
    ) -> Result<Value, String> {
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err("prompt is too long".into());
        }
        let title: String = title.chars().take(MAX_TITLE_CHARS).collect();
        let mut params = json!({
            "profile": target.profile,
            "projectId": target.project_id,
            "providerId": target.choice.provider,
            "model": target.choice.model,
            "reasoningLevel": target.choice.reasoning,
            "title": title,
            "prompt": prompt,
            "idempotencyKey": idempotency_key,
        });
        if let Some(machine) = &target.machine {
            params["machine"] = json!(machine);
        }
        self.plugin("spawn", params).await.map_err(|error| {
            if error.starts_with("machine_offline") || error.starts_with("machine_mismatch") {
                format!("{MACHINE_UNAVAILABLE}: {error}")
            } else {
                error
            }
        })
    }

    async fn start_thread(&self, request: StartWork) -> Result<Value, String> {
        let mut args = json!({
            "project": request.target,
            "provider": request.agent.provider,
            "model": request.agent.model,
            "reasoning_level": request.agent.effort,
            "machine": request.agent.machine,
        });
        self.check_lock(&args)?;
        if self.locked {
            if self.defaults.project.is_none() {
                return Err("bb is locked without a configured project; set bb.project in the workspace overlay".into());
            }
            args = json!({});
        }
        let task = request.text.as_str();
        if task.is_empty() {
            return Err("prompt is required".into());
        }
        let prompt = self
            .names
            .worker_prompt(task)
            .map_err(|_| "prompt is too long")?;
        let target = self.resolve(&args).await?;
        let title = request
            .title
            .as_deref()
            .unwrap_or_else(|| task.lines().next().unwrap_or("task"));
        self.spawn_target(&target, title, &prompt, &request.idempotency_key)
            .await
    }

    pub async fn spawned_thread(&self, idempotency_key: &str) -> Result<Option<String>, String> {
        let result = self
            .plugin("status", json!({ "limit": STATUS_LIMIT }))
            .await?;
        Ok(result["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["idempotencyKey"] == idempotency_key)
            .and_then(|row| row["threadId"].as_str())
            .map(str::to_owned))
    }

    pub async fn send(
        &self,
        thread: &str,
        text: &str,
        idempotency_key: &str,
    ) -> Result<Value, String> {
        self.plugin(
            "send",
            json!({ "threadId": thread, "text": text, "idempotencyKey": idempotency_key }),
        )
        .await
    }

    pub async fn turn_result(&self, thread: &str, after_seq: i64) -> Result<Value, String> {
        self.plugin(
            "turn_result",
            json!({ "threadId": thread, "afterSeq": after_seq.max(0) }),
        )
        .await
    }

    pub async fn stop_tree(&self, thread: &str) -> Result<Value, String> {
        self.plugin("stop", json!({ "threadId": thread, "children": true }))
            .await
    }

    pub async fn compact(&self, thread: &str, percent: u8) -> Result<Value, String> {
        self.plugin(
            "compact",
            json!({ "threadId": thread, "atContextPercent": percent }),
        )
        .await
    }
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

fn refused(message: String) -> WorkError {
    WorkError::new("refused", message)
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

impl AgentWork for BbTools {
    fn targets(&self) -> WorkFuture<'_, Vec<agent_work::Target>> {
        Box::pin(async move {
            let answer = self.plugin("targets", json!({})).await.map_err(refused)?;
            let projects = answer["projects"].as_array().into_iter().flatten();
            Ok(projects
                .map(|row| agent_work::Target {
                    id: string(&row["projectId"]),
                    name: string(&row["name"]),
                })
                .collect())
        })
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        Box::pin(async move {
            let detail = self.start_thread(request).await.map_err(refused)?;
            Ok(Started {
                id: string(&detail["threadId"]),
                repeated: detail["idempotent"] == true,
                detail,
            })
        })
    }

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus> {
        Box::pin(async move {
            let detail = self.thread(id).await.map_err(refused)?;
            Ok(WorkStatus {
                state: WorkState::from_bb(&string(&detail["status"])),
                detail,
            })
        })
    }

    fn result<'a>(&'a self, id: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        Box::pin(async move {
            let detail = self.turn_result(id, after).await.map_err(refused)?;
            Ok(WorkResult {
                state: WorkState::from_bb(&string(&detail["status"])),
                cursor: detail["completedSeq"].as_i64(),
                spoken: detail["spoken"].as_str().map(str::to_owned),
                text: string(&detail["text"]),
                detail,
            })
        })
    }

    fn send(&self, request: SendWork) -> WorkFuture<'_, Sent> {
        Box::pin(async move {
            if request.text.len() > MAX_PROMPT_BYTES {
                return Err(refused("text is too long".to_owned()));
            }
            let detail = Self::send(self, &request.id, &request.text, &request.idempotency_key)
                .await
                .map_err(refused)?;
            Ok(Sent {
                cursor: detail["afterSeq"].as_i64().unwrap_or_default(),
                detail,
            })
        })
    }

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value> {
        Box::pin(async move {
            self.plugin("stop", json!({ "threadId": id }))
                .await
                .map_err(refused)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub profile: Value,
    pub project_id: String,
    pub choice: Choice,
    pub machine: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub provider: String,
    pub model: String,
    pub reasoning: String,
}

fn argument<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn configured_project<'a>(projects: &'a [Value], wanted: &str) -> Result<&'a Value, String> {
    projects
        .iter()
        .find(|row| {
            row["projectId"] == wanted
                || row["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(wanted))
        })
        .ok_or_else(|| format!("project {wanted} is not available to this instance"))
}

fn offers(provider: &Value, model: &str) -> bool {
    provider["models"]
        .as_array()
        .is_some_and(|models| models.iter().any(|row| row["model"] == model))
}

struct Wanted {
    provider: Option<String>,
    model: Option<String>,
}

fn wanted_agent(providers: &[Value], args: &Value, names: &BbTargets) -> Result<Wanted, String> {
    let mut wanted = Wanted {
        provider: argument(args, "provider").map(str::to_owned),
        model: argument(args, "model").map(str::to_owned),
    };
    let spoken_provider = wanted
        .provider
        .as_deref()
        .filter(|id| !providers.iter().any(|row| row["providerId"] == *id))
        .and_then(|spoken| names.agent(spoken));
    if let Some(agent) = spoken_provider {
        wanted.provider = Some(agent.provider.clone());
        wanted.model = wanted.model.or_else(|| agent.model.clone());
    }
    let spoken_model = wanted
        .model
        .as_deref()
        .filter(|id| !providers.iter().any(|row| offers(row, id)))
        .and_then(|spoken| names.agent(spoken));
    if let Some(agent) = spoken_model {
        if let Some(provider) = wanted.provider.filter(|id| *id != agent.provider) {
            return Err(format!(
                "provider {provider} does not run the requested model; omit one of them"
            ));
        }
        wanted.provider = Some(agent.provider.clone());
        wanted.model.clone_from(&agent.model);
    }
    Ok(wanted)
}

fn pick_provider<'a>(
    providers: &'a [Value],
    wanted: &Wanted,
    defaults: &BbDefaults,
) -> Result<&'a Value, String> {
    let named = |id: &str| {
        providers
            .iter()
            .find(|row| row["providerId"] == id)
            .ok_or_else(|| format!("provider {id} is not allowed for this project"))
    };
    if let Some(id) = &wanted.provider {
        return named(id);
    }
    let default = defaults.provider.as_deref().map(named).transpose();
    if let Some(model) = &wanted.model {
        if let Ok(Some(row)) = &default
            && offers(row, model)
        {
            return Ok(row);
        }
        let mut offering = providers.iter().filter(|row| offers(row, model));
        return match (offering.next(), offering.next()) {
            (Some(row), None) => Ok(row),
            (Some(_), Some(_)) => Err(format!(
                "model {model} is offered by several providers; name the provider"
            )),
            (None, _) => Err(format!("model {model} is not offered by the provider")),
        };
    }
    default?
        .or_else(|| providers.first())
        .ok_or_else(|| "no provider is allowed for this project".to_owned())
}

fn default_model(provider: &Value, defaults: &BbDefaults, names: &BbTargets) -> Option<String> {
    let id = provider["providerId"].as_str().unwrap_or_default();
    match (&defaults.provider, &defaults.model) {
        (Some(default), Some(model)) if default == id => return Some(model.clone()),
        (None, Some(model)) if offers(provider, model) => return Some(model.clone()),
        _ => {}
    }
    names
        .provider_model(id)
        .filter(|model| offers(provider, model))
        .map(str::to_owned)
}

pub fn choose(
    project: &Value,
    args: &Value,
    defaults: &BbDefaults,
    names: &BbTargets,
) -> Result<Choice, String> {
    let providers = project["providers"].as_array().cloned().unwrap_or_default();
    let wanted = wanted_agent(&providers, args, names)?;
    let provider = pick_provider(&providers, &wanted, defaults)?;
    let models = provider["models"].as_array().cloned().unwrap_or_default();
    let model = match wanted
        .model
        .or_else(|| default_model(provider, defaults, names))
    {
        Some(id) => models
            .iter()
            .find(|row| row["model"] == id.as_str())
            .ok_or_else(|| format!("model {id} is not offered by the provider"))?,
        None => models.first().ok_or("the provider offers no model")?,
    };
    let levels: Vec<&str> = model["reasoningLevels"]
        .as_array()
        .map(|levels| levels.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let reasoning = match argument(args, "reasoning_level") {
        Some(given) => {
            let level = if levels.contains(&given) {
                given
            } else {
                names.effort(given).unwrap_or(given)
            };
            if !levels.contains(&level) {
                return Err(format!(
                    "reasoning level {given} is not supported by the model; available: {}",
                    levels.join(", ")
                ));
            }
            level.to_owned()
        }
        None => defaults
            .reasoning_level
            .clone()
            .filter(|level| levels.contains(&level.as_str()))
            .or_else(|| model["defaultReasoningLevel"].as_str().map(str::to_owned))
            .or_else(|| levels.first().map(|level| (*level).to_owned()))
            .ok_or("the model has no reasoning level")?,
    };
    Ok(Choice {
        provider: provider["providerId"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        model: model["model"].as_str().unwrap_or_default().to_owned(),
        reasoning,
    })
}

#[must_use]
pub fn tool_list(locked: bool) -> Value {
    let thread = json!({ "type": "string", "description": "bb thread id" });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
        })
    };
    json!([
        tool(
            "bb_threads",
            "List bb threads of the profiles this instance may use.",
            json!({
                "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                "recent_hours": { "type": "integer", "minimum": 1, "maximum": 168 },
            }),
            &[]
        ),
        start_tool(locked),
        tool(
            "bb_thread_status",
            "Status of one bb thread.",
            json!({ "thread_id": thread }),
            &["thread_id"]
        ),
        tool(
            "bb_thread_send",
            "Send a message to a bb thread started by this instance.",
            json!({
                "thread_id": thread,
                "text": { "type": "string" },
            }),
            &["thread_id", "text"]
        ),
        tool(
            "bb_thread_result",
            "Result of the latest turn after a sequence cursor.",
            json!({
                "thread_id": thread,
                "after_seq": { "type": "integer", "minimum": 0 },
            }),
            &["thread_id"]
        ),
        tool(
            "bb_thread_stop",
            "Stop a bb thread started by this instance.",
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
    let description = if locked {
        "Start a visible bb thread. Call only after the owner explicitly confirmed this exact start in a previous turn. Project, provider, model, reasoning level and machine are locked by the instance config: omit them; a different value is rejected."
    } else {
        properties["project"] = json!({ "type": "string", "description": "project name as the owner said it, or a project id" });
        properties["machine"] = json!({ "type": "string", "description": "bb machine id or name" });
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
        "Start a visible bb thread in a project; the default project comes from the workspace. Call only after the owner explicitly confirmed this exact start in a previous turn."
    };
    json!({
        "name": "bb_thread_start",
        "description": description,
        "inputSchema": { "type": "object", "properties": properties, "required": ["prompt"], "additionalProperties": false },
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
    State(tools): State<Arc<BbTools>>,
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
            "serverInfo": { "name": "agent-host-bb", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list(tools.locked) }),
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
