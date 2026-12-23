mod protocol;
pub mod session_files;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

pub use protocol::{Incoming, TurnTracker, canonical_tool_name};

use crate::cli_stream::{expose_skills, prepare_prompts};
use crate::config::{CliRpcConfig, InstanceConfig, McpServer, ProcessConfig, ProcessMode};
use crate::mcp_catalog::{self, ToolCatalog};
use crate::policy::{self, ChannelPolicy, ServerTools};
use crate::process::{self, AgentProcess, WarmPool};
use crate::runner::{
    BoxFuture, Capabilities, Event, FailureKind, Runner, RunnerCommand, RunnerError, SessionHandle,
    SessionId, SessionSpec, TurnInput, TurnSender, TurnStream, channel_commands,
};

pub const RPC_COMMANDS: [(&str, &str); 3] = [
    ("compact", "Сжать контекст текущего чата"),
    ("model", "Модели; /model <id> переключает"),
    ("status", "Модель и лимиты"),
];
pub const COMPACTED_TEXT: &str = "Контекст сжат.";
pub const MODEL_SET_TEXT: &str = "Модель переключена:";
pub const MODELS_TEXT: &str = "Модели (текущая отмечена):";
pub const MODEL_TEXT: &str = "Модель:";
pub const DEFAULT_MODEL_TEXT: &str = "по умолчанию";
pub const NO_LIMITS_TEXT: &str = "Лимиты недоступны.";
use crate::sessions::{SessionTable, TurnGuard};
use crate::tool_hints::ToolHints;

const PROMPT_NAMESPACE: uuid::Uuid =
    uuid::Uuid::from_u128(0x8b1d_66c0_2f7e_4d0a_9c35_e4a7_51f2_0b98);
const REPLACED_PROMPT_NOTE: &str = "The instructions below replace every earlier developer instruction in this conversation. The conversation itself stays valid.";
const SYSTEM_PROMPT_VAR: &str = "system_prompt";

struct RpcServer {
    name: String,
    definition: McpServer,
    vars: BTreeMap<&'static str, String>,
    tools: ServerTools,
}

struct RpcChannel {
    mode: ProcessMode,
    turn_params: BTreeMap<String, Value>,
    args: Vec<String>,
    servers: Vec<RpcServer>,
    policy: ChannelPolicy,
    vars: BTreeMap<&'static str, String>,
    fingerprint: String,
}

struct Shared {
    process: ProcessConfig,
    mcp_server_args: Vec<Vec<String>>,
    catalog: ToolCatalog,
    hints: Option<ToolHints>,
    thread_params: BTreeMap<String, Value>,
    turn_params: BTreeMap<String, Value>,
    state_dir: PathBuf,
    channels: BTreeMap<String, RpcChannel>,
    pool: Arc<WarmPool>,
    next_id: AtomicU64,
    models: std::sync::Mutex<BTreeMap<SessionId, String>>,
}

pub struct CliRpcRunner {
    commands: BTreeMap<String, Vec<RunnerCommand>>,
    shared: Arc<Shared>,
    sessions: Arc<SessionTable>,
}

impl CliRpcRunner {
    pub fn new(config: &InstanceConfig, runner: &CliRpcConfig) -> Result<Arc<Self>, RunnerError> {
        crate::isolation::prepare(config)?;
        let policies = policy::resolve(config, &runner.process.default_deny_tools)?;
        let prompts = prepare_prompts(config)?;
        if let Some(link) = &runner.skills_link {
            expose_skills(config, link)?;
        }
        let hints_key = serde_json::to_string(&config.tool_hints)
            .map_err(|error| RunnerError::Config(error.to_string()))?;
        let mut channels = BTreeMap::new();
        for (name, channel) in &config.channels {
            let policy = policies[name].clone();
            let prompt_file = &prompts[name];
            let mut vars = BTreeMap::new();
            vars.insert("instance", config.instance.clone());
            vars.insert("channel", name.clone());
            let prompt = std::fs::read_to_string(prompt_file)?;
            let fingerprint = uuid::Uuid::new_v5(
                &PROMPT_NAMESPACE,
                format!("{hints_key}\n{prompt}").as_bytes(),
            )
            .to_string();
            vars.insert(SYSTEM_PROMPT_VAR, prompt);
            vars.insert(
                "system_prompt_file",
                prompt_file.to_string_lossy().into_owned(),
            );
            vars.insert("state_dir", config.state_dir.to_string_lossy().into_owned());
            channel.insert_model_vars(runner.process.model.as_ref(), &mut vars);
            let args = process::expand(&runner.args, &vars);
            let servers = policy
                .mcp_servers
                .iter()
                .map(|server| rpc_server(config, &policy, &vars, server))
                .collect();
            channels.insert(
                name.clone(),
                RpcChannel {
                    mode: channel.process,
                    turn_params: channel.turn_params.clone(),
                    args,
                    servers,
                    policy,
                    vars,
                    fingerprint,
                },
            );
        }
        let pool = WarmPool::new(
            Duration::from_millis(runner.process.idle_timeout_ms),
            Duration::from_millis(runner.process.cancel_grace_ms),
        );
        Ok(Arc::new(Self {
            commands: channel_commands(config, &RPC_COMMANDS),
            shared: Arc::new(Shared {
                process: runner.process.clone(),
                mcp_server_args: runner.mcp_server_args.clone(),
                catalog: ToolCatalog::new(mcp_catalog::DEFAULT_TTL).map_err(RunnerError::Config)?,
                hints: config.tool_hints.clone().map(ToolHints::new),
                thread_params: runner.thread_params.clone(),
                turn_params: runner.turn_params.clone(),
                state_dir: config.state_dir.clone(),
                channels,
                pool,
                next_id: AtomicU64::new(1),
                models: std::sync::Mutex::default(),
            }),
            sessions: Arc::default(),
        }))
    }
}

pub async fn interactive_server_args(
    config: &InstanceConfig,
    runner: &CliRpcConfig,
    channel: &str,
    policy: &ChannelPolicy,
) -> Result<Vec<String>, RunnerError> {
    let catalog = ToolCatalog::new(mcp_catalog::DEFAULT_TTL).map_err(RunnerError::Config)?;
    let mut vars = BTreeMap::new();
    vars.insert("instance", config.instance.clone());
    vars.insert("channel", channel.to_owned());
    vars.insert("state_dir", config.state_dir.to_string_lossy().into_owned());
    vars.insert("model", runner.process.model.clone().unwrap_or_default());
    let mut args = Vec::new();
    for name in &policy.mcp_servers {
        let server = rpc_server(config, policy, &vars, name);
        let tools = match &server.tools {
            ServerTools::All => None,
            ServerTools::Exact(names) => Some(names.clone()),
            ServerTools::Discover => Some(
                catalog
                    .tools(&server.name, &server.definition, &runner.process.secret_env)
                    .await
                    .map(|names| policy::allowed_discovered(policy, &server.name, &names))
                    .unwrap_or_default(),
            ),
        };
        let mut server_vars = server.vars.clone();
        server_vars.insert("server_tools", policy::server_tools_value(tools.as_deref()));
        args.extend(process::expand(&runner.mcp_server_args, &server_vars));
    }
    Ok(args)
}

fn rpc_server(
    config: &InstanceConfig,
    policy: &ChannelPolicy,
    vars: &BTreeMap<&'static str, String>,
    server: &str,
) -> RpcServer {
    let definition = config.mcp_servers[server].clone();
    let mut server_vars = vars.clone();
    server_vars.insert("name", server.to_owned());
    server_vars.insert("url", definition.url.clone());
    server_vars.insert(
        "token_env",
        definition.bearer_env().unwrap_or_default().to_owned(),
    );
    server_vars.insert("env_http_headers", toml_table(&definition.env_headers()));
    server_vars.insert("http_headers", toml_table(&definition.literal_headers()));
    RpcServer {
        name: server.to_owned(),
        definition,
        vars: server_vars,
        tools: policy::server_tools(policy, server),
    }
}

fn toml_table(entries: &BTreeMap<&str, &str>) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let quote = |value: &str| serde_json::to_string(value).unwrap_or_default();
    let body: Vec<String> = entries
        .iter()
        .map(|(key, value)| format!("{} = {}", quote(key), quote(value)))
        .collect();
    format!("{{ {} }}", body.join(", "))
}

fn render_params(
    params: &BTreeMap<String, Value>,
    vars: &BTreeMap<&'static str, String>,
) -> serde_json::Map<String, Value> {
    params
        .iter()
        .filter_map(|(key, value)| render_value(value, vars).map(|value| (key.clone(), value)))
        .collect()
}

fn render_value(value: &Value, vars: &BTreeMap<&'static str, String>) -> Option<Value> {
    match value {
        Value::String(text) => process::expand(&[vec![text.clone()]], vars)
            .pop()
            .map(Value::String),
        Value::Array(items) => Some(Value::Array(
            items
                .iter()
                .filter_map(|item| render_value(item, vars))
                .collect(),
        )),
        Value::Object(map) => Some(Value::Object(
            map.iter()
                .filter_map(|(key, value)| {
                    render_value(value, vars).map(|value| (key.clone(), value))
                })
                .collect(),
        )),
        other => Some(other.clone()),
    }
}

struct ToolsUnknown;

enum Failure {
    Event(Event),
    Lost(Event),
    Unsent(Event),
}

impl Shared {
    fn grace(&self) -> Duration {
        Duration::from_millis(self.process.cancel_grace_ms)
    }

    fn id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    async fn request(
        &self,
        agent: &mut AgentProcess,
        channel: &RpcChannel,
        method: &str,
        params: Value,
        deadline: tokio::time::Instant,
    ) -> Result<Value, Failure> {
        let id = self.id();
        let line = json!({ "id": id, "method": method, "params": params }).to_string();
        if let Err(error) = agent.write_line(&line).await {
            return Err(Failure::Unsent(Event::failed(
                FailureKind::Crash,
                format!("cannot write {method}: {error}"),
            )));
        }
        loop {
            let line = tokio::select! {
                () = tokio::time::sleep_until(deadline) => {
                    return Err(Failure::Lost(Event::failed(FailureKind::Timeout, format!("{method} timed out"))));
                }
                line = agent.lines.next_line() => line,
            };
            let Ok(Some(line)) = line else {
                return Err(Failure::Lost(Event::failed(
                    FailureKind::Crash,
                    format!("agent process ended during {method}"),
                )));
            };
            match protocol::parse(&line) {
                Incoming::Response {
                    id: response,
                    result,
                } if response == id => {
                    return result.map_err(|message| {
                        Failure::Event(Event::failed(process::classify(&message), message))
                    });
                }
                Incoming::ServerRequest { id, method, params } => {
                    let (reply, _) = protocol::approval(&method, &params, &id, &channel.policy);
                    let _ = agent.write_line(&reply).await;
                }
                _ => {}
            }
        }
    }

    async fn server_tools(
        &self,
        channel: &RpcChannel,
        server: &RpcServer,
    ) -> Result<Option<Vec<String>>, ToolsUnknown> {
        Ok(match &server.tools {
            ServerTools::All => None,
            ServerTools::Exact(names) => Some(names.clone()),
            ServerTools::Discover => Some(self.discover(channel, server).await?),
        })
    }

    async fn discover(
        &self,
        channel: &RpcChannel,
        server: &RpcServer,
    ) -> Result<Vec<String>, ToolsUnknown> {
        match self
            .catalog
            .tools(&server.name, &server.definition, &self.process.secret_env)
            .await
        {
            Ok(names) => Ok(policy::allowed_discovered(
                &channel.policy,
                &server.name,
                &names,
            )),
            Err(error) => {
                eprintln!(
                    "{}",
                    json!({ "event": "mcp_tools_unavailable", "server": server.name, "error": error })
                );
                Err(ToolsUnknown)
            }
        }
    }

    async fn args(&self, channel: &RpcChannel) -> (Vec<String>, bool) {
        let mut args = channel.args.clone();
        let mut complete = true;
        for server in &channel.servers {
            let tools = self
                .server_tools(channel, server)
                .await
                .unwrap_or_else(|ToolsUnknown| {
                    complete = false;
                    Some(Vec::new())
                });
            let mut vars = server.vars.clone();
            vars.insert("server_tools", policy::server_tools_value(tools.as_deref()));
            args.extend(process::expand(&self.mcp_server_args, &vars));
        }
        (args, complete)
    }

    async fn prompt_vars(&self, channel: &RpcChannel) -> BTreeMap<&'static str, String> {
        let mut vars = channel.vars.clone();
        let Some(hints) = &self.hints else {
            return vars;
        };
        let servers = channel
            .servers
            .iter()
            .map(|server| (server.name.as_str(), &server.definition));
        let text = hints
            .text(
                &self.catalog,
                servers,
                &channel.policy,
                &self.process.secret_env,
            )
            .await;
        if let Some(prompt) = vars.get_mut(SYSTEM_PROMPT_VAR).filter(|_| !text.is_empty()) {
            prompt.push('\n');
            prompt.push_str(&text);
        }
        vars
    }

    async fn replace_prompt(
        &self,
        agent: &mut AgentProcess,
        channel: &RpcChannel,
        thread: &str,
        prompt: &str,
        deadline: tokio::time::Instant,
    ) -> Result<bool, Failure> {
        let params = json!({
            "threadId": thread,
            "items": [{
                "type": "message",
                "role": "developer",
                "content": [{ "type": "input_text", "text": format!("{REPLACED_PROMPT_NOTE}\n\n{prompt}") }],
            }],
        });
        match self
            .request(agent, channel, "thread/inject_items", params, deadline)
            .await
        {
            Ok(_) => Ok(true),
            Err(Failure::Event(event)) => {
                eprintln!(
                    "{}",
                    json!({ "event": "prompt_not_replaced", "error": event_text(event) })
                );
                Ok(false)
            }
            Err(lost) => Err(lost),
        }
    }

    async fn open(
        &self,
        channel: &RpcChannel,
        guard: &mut TurnGuard,
        deadline: tokio::time::Instant,
    ) -> Result<AgentProcess, Event> {
        let vars = self.prompt_vars(channel).await;
        let (args, complete) = self.args(channel).await;
        let command = process::command(&self.process, &args, &self.state_dir);
        let mut agent = AgentProcess::spawn(command).map_err(|error| {
            Event::failed(
                FailureKind::Crash,
                format!("cannot start agent process: {error}"),
            )
        })?;
        agent.reusable = complete;
        let outcome = self
            .handshake(&mut agent, channel, &vars, guard, deadline)
            .await;
        match outcome {
            Ok(()) => Ok(agent),
            Err(Failure::Event(event)) => {
                agent.stop(self.grace()).await;
                Err(event)
            }
            Err(Failure::Lost(event) | Failure::Unsent(event)) => {
                let stderr = agent.stderr.clone();
                agent.stop(self.grace()).await;
                let tail = stderr.final_text(self.grace()).await;
                Err(match event {
                    Event::Failed { kind, message } if !tail.is_empty() => Event::failed(
                        match process::classify(&tail) {
                            FailureKind::Agent => kind,
                            other => other,
                        },
                        format!("{message}: {tail}"),
                    ),
                    other => other,
                })
            }
        }
    }

    async fn handshake(
        &self,
        agent: &mut AgentProcess,
        channel: &RpcChannel,
        vars: &BTreeMap<&'static str, String>,
        guard: &mut TurnGuard,
        deadline: tokio::time::Instant,
    ) -> Result<(), Failure> {
        let client = json!({
            "clientInfo": { "name": "agent-host", "title": "agent-host", "version": env!("CARGO_PKG_VERSION") },
            "capabilities": {},
        });
        self.request(agent, channel, "initialize", client, deadline)
            .await?;
        let _ = agent
            .write_line(&json!({ "method": "initialized" }).to_string())
            .await;
        let mut params = render_params(&self.thread_params, vars);
        let resumed = guard.handle.established && guard.handle.native_id.is_some();
        let method = match (&guard.handle.native_id, guard.handle.established) {
            (Some(thread), true) => {
                params.insert("threadId".into(), Value::String(thread.clone()));
                "thread/resume"
            }
            _ => "thread/start",
        };
        let result = self
            .request(agent, channel, method, Value::Object(params), deadline)
            .await?;
        let thread = protocol::thread_id(&result).ok_or_else(|| {
            Failure::Event(Event::failed(
                FailureKind::Protocol,
                format!("{method} returned no thread id"),
            ))
        })?;
        let outdated = resumed && guard.handle.prompt.as_ref() != Some(&channel.fingerprint);
        let prompt = vars
            .get(SYSTEM_PROMPT_VAR)
            .map(String::as_str)
            .unwrap_or_default();
        let current = !outdated
            || self
                .replace_prompt(agent, channel, &thread, prompt, deadline)
                .await?;
        guard.established(Some(thread));
        if current {
            guard.prompted(Some(channel.fingerprint.clone()));
        }
        Ok(())
    }

    fn turn_params(
        &self,
        channel: &RpcChannel,
        id: &SessionId,
        thread: &str,
        input: &TurnInput,
    ) -> Value {
        let mut params = render_params(&self.turn_params, &channel.vars);
        params.extend(render_params(&channel.turn_params, &channel.vars));
        params.insert("threadId".into(), Value::String(thread.to_owned()));
        if let Some(model) = self.model_override(id) {
            params.insert("model".into(), Value::String(model));
        }
        params.insert(
            "input".into(),
            json!([{ "type": "text", "text": input.render() }]),
        );
        Value::Object(params)
    }

    async fn start_turn(
        &self,
        agent: &mut AgentProcess,
        channel: &RpcChannel,
        params: Value,
        cancel: &tokio_util::sync::CancellationToken,
        deadline: tokio::time::Instant,
    ) -> Result<String, Failure> {
        let started = self.request(agent, channel, "turn/start", params, deadline);
        tokio::pin!(started);
        let result = tokio::select! {
            result = &mut started => result?,
            () = cancel.cancelled() => tokio::time::timeout(self.grace(), started)
                .await
                .map_err(|_| Failure::Lost(cancelled()))??,
        };
        Ok(result["turn"]["id"].as_str().unwrap_or_default().to_owned())
    }

    async fn turn(
        &self,
        channel: &RpcChannel,
        guard: &mut TurnGuard,
        input: &TurnInput,
        sender: &TurnSender,
    ) -> Event {
        let id = guard.handle.id.clone();
        let deadline =
            tokio::time::Instant::now() + Duration::from_millis(self.process.turn_timeout_ms);
        let cancel = guard.cancel.clone();
        let mut pooled = self.pool.take(&id).await;
        let (mut agent, thread, turn_id) = loop {
            let reused = pooled.is_some();
            let mut agent = if let Some(agent) = pooled.take() {
                agent
            } else {
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return cancelled(),
                    opened = self.open(channel, guard, deadline) => match opened {
                        Ok(agent) => agent,
                        Err(event) => return event,
                    },
                }
            };
            if cancel.is_cancelled() {
                self.release(channel, id, agent).await;
                return cancelled();
            }
            let thread = guard.handle.native_id.clone().unwrap_or_default();
            let params = self.turn_params(channel, &id, &thread, input);
            match self
                .start_turn(&mut agent, channel, params, &cancel, deadline)
                .await
            {
                Ok(turn_id) => break (agent, thread, turn_id),
                Err(Failure::Event(event)) => {
                    self.release(channel, id, agent).await;
                    return event;
                }
                Err(Failure::Unsent(_)) if reused => agent.stop(self.grace()).await,
                Err(Failure::Lost(event) | Failure::Unsent(event)) => {
                    agent.stop(self.grace()).await;
                    return event;
                }
            }
        };
        let mut tracker = TurnTracker::for_model(self.known_model(&id));
        let mut interrupt_deadline: Option<tokio::time::Instant> = None;
        loop {
            let line = tokio::select! {
                () = guard.cancel.cancelled(), if interrupt_deadline.is_none() => {
                    let interrupt = json!({ "id": self.id(), "method": "turn/interrupt", "params": { "threadId": thread, "turnId": turn_id } });
                    let _ = agent.write_line(&interrupt.to_string()).await;
                    interrupt_deadline = Some(tokio::time::Instant::now() + self.grace());
                    continue;
                }
                () = sleep_until_some(interrupt_deadline) => {
                    agent.stop(self.grace()).await;
                    return cancelled();
                }
                () = tokio::time::sleep_until(deadline) => {
                    agent.stop(self.grace()).await;
                    return Event::failed(FailureKind::Timeout, "turn timed out");
                }
                line = agent.lines.next_line() => line,
            };
            let Ok(Some(line)) = line else {
                return agent.exit_failure(self.grace()).await;
            };
            let incoming = protocol::parse(&line);
            if let Incoming::Notification { params, .. } = &incoming
                && !(protocol::belongs_to(params, &thread) && protocol::of_turn(params, &turn_id))
            {
                continue;
            }
            if let Incoming::ServerRequest {
                id: request,
                method,
                params,
            } = &incoming
            {
                let (reply, denied) = protocol::approval(method, params, request, &channel.policy);
                let _ = agent.write_line(&reply).await;
                if let Some(name) = denied {
                    let _ = sender.send(Event::ToolDenied { name }).await;
                }
                continue;
            }
            for event in tracker.feed(&incoming) {
                if event.is_terminal() {
                    let event = match event {
                        Event::Failed { .. } if interrupt_deadline.is_some() => cancelled(),
                        other => other,
                    };
                    self.release(channel, id, agent).await;
                    return event;
                }
                let _ = sender.send(event).await;
            }
        }
    }

    fn model_override(&self, id: &SessionId) -> Option<String> {
        self.models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    fn known_model(&self, id: &SessionId) -> Option<String> {
        self.model_override(id)
            .or_else(|| self.process.model.clone().filter(|model| !model.is_empty()))
    }

    fn current_model(&self, id: &SessionId) -> String {
        self.model_override(id)
            .or_else(|| self.process.model.clone().filter(|model| !model.is_empty()))
            .unwrap_or_else(|| DEFAULT_MODEL_TEXT.to_owned())
    }

    async fn command(
        &self,
        channel: &RpcChannel,
        guard: &mut TurnGuard,
        name: &str,
        args: &str,
    ) -> Result<String, String> {
        let id = guard.handle.id.clone();
        let deadline =
            tokio::time::Instant::now() + Duration::from_millis(self.process.turn_timeout_ms);
        let mut pooled = self.pool.take(&id).await;
        loop {
            let reused = pooled.is_some();
            let mut agent = match pooled.take() {
                Some(agent) => agent,
                None => self
                    .open(channel, guard, deadline)
                    .await
                    .map_err(event_text)?,
            };
            let thread = guard.handle.native_id.clone().unwrap_or_default();
            let outcome = match name {
                "compact" => self.compact(&mut agent, channel, &thread, deadline).await,
                "model" => self.model(&mut agent, channel, &id, args, deadline).await,
                _ => self.status(&mut agent, channel, &id, deadline).await,
            };
            match outcome {
                Ok(text) => {
                    self.release(channel, id, agent).await;
                    return Ok(text);
                }
                Err(Failure::Event(event)) => {
                    self.release(channel, id, agent).await;
                    return Err(event_text(event));
                }
                Err(Failure::Unsent(_)) if reused => agent.stop(self.grace()).await,
                Err(Failure::Lost(event) | Failure::Unsent(event)) => {
                    agent.stop(self.grace()).await;
                    return Err(event_text(event));
                }
            }
        }
    }

    async fn compact(
        &self,
        agent: &mut AgentProcess,
        channel: &RpcChannel,
        thread: &str,
        deadline: tokio::time::Instant,
    ) -> Result<String, Failure> {
        self.request(
            agent,
            channel,
            "thread/compact/start",
            json!({ "threadId": thread }),
            deadline,
        )
        .await?;
        loop {
            let line = tokio::select! {
                () = tokio::time::sleep_until(deadline) => {
                    return Err(Failure::Lost(Event::failed(FailureKind::Timeout, "compaction timed out")));
                }
                line = agent.lines.next_line() => line,
            };
            let Ok(Some(line)) = line else {
                return Err(Failure::Lost(Event::failed(
                    FailureKind::Crash,
                    "agent process ended during compaction",
                )));
            };
            match protocol::parse(&line) {
                Incoming::Notification { method, params }
                    if protocol::belongs_to(&params, thread)
                        && protocol::ends_compaction(&method, &params) =>
                {
                    return Ok(COMPACTED_TEXT.to_owned());
                }
                Incoming::ServerRequest { id, method, params } => {
                    let (reply, _) = protocol::approval(&method, &params, &id, &channel.policy);
                    let _ = agent.write_line(&reply).await;
                }
                _ => {}
            }
        }
    }

    async fn model(
        &self,
        agent: &mut AgentProcess,
        channel: &RpcChannel,
        id: &SessionId,
        args: &str,
        deadline: tokio::time::Instant,
    ) -> Result<String, Failure> {
        let listed = self
            .request(agent, channel, "model/list", json!({}), deadline)
            .await?;
        let models = protocol::model_ids(&listed);
        let wanted = args.trim();
        if wanted.is_empty() {
            let current = self.current_model(id);
            let lines: Vec<String> = models
                .iter()
                .map(|(model, label)| {
                    let mark = if *model == current { "• " } else { "  " };
                    format!("{mark}{model} ({label})")
                })
                .collect();
            return Ok(format!("{MODELS_TEXT}\n{}", lines.join("\n")));
        }
        if !models.iter().any(|(model, _)| model == wanted) {
            return Err(Failure::Event(Event::failed(
                FailureKind::Agent,
                format!("unknown model {wanted}"),
            )));
        }
        self.models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.clone(), wanted.to_owned());
        Ok(format!("{MODEL_SET_TEXT} {wanted}"))
    }

    async fn status(
        &self,
        agent: &mut AgentProcess,
        channel: &RpcChannel,
        id: &SessionId,
        deadline: tokio::time::Instant,
    ) -> Result<String, Failure> {
        let limits = self
            .request(
                agent,
                channel,
                "account/rateLimits/read",
                Value::Null,
                deadline,
            )
            .await?;
        let lines = protocol::limit_lines(&limits["rateLimits"], std::time::SystemTime::now());
        let limits = if lines.is_empty() {
            NO_LIMITS_TEXT.to_owned()
        } else {
            lines.join("\n")
        };
        Ok(format!("{MODEL_TEXT} {}\n{limits}", self.current_model(id)))
    }

    async fn release(&self, channel: &RpcChannel, id: SessionId, agent: AgentProcess) {
        match channel.mode {
            ProcessMode::Warm if agent.reusable => self.pool.put(id, agent).await,
            ProcessMode::Warm | ProcessMode::Cold => agent.stop(self.grace()).await,
        }
    }
}

fn cancelled() -> Event {
    Event::failed(FailureKind::Cancelled, "turn cancelled")
}

fn event_text(event: Event) -> String {
    match event {
        Event::Failed { message, .. } => message,
        _ => String::new(),
    }
}

async fn sleep_until_some(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

impl Runner for CliRpcRunner {
    fn kind(&self) -> &'static str {
        "cli-rpc"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume: true,
            streaming: true,
            warm_process: true,
            mcp: true,
            tool_allowlist: true,
            cancel: true,
            caller_session_id: false,
            commands: true,
        }
    }

    fn commands(&self, channel: &str) -> Vec<RunnerCommand> {
        self.commands.get(channel).cloned().unwrap_or_default()
    }

    fn command(
        &self,
        id: SessionId,
        name: String,
        args: String,
    ) -> BoxFuture<'_, Result<String, RunnerError>> {
        Box::pin(async move {
            let mut guard = self.sessions.begin_turn(&id)?;
            let channel_name = guard.handle.channel.clone();
            if !self
                .commands(&channel_name)
                .iter()
                .any(|command| command.name == name)
            {
                return Err(RunnerError::UnknownCommand(name));
            }
            let channel = &self.shared.channels[&channel_name];
            self.shared
                .command(channel, &mut guard, &name, &args)
                .await
                .map_err(RunnerError::Command)
        })
    }

    fn prompt_fingerprint(&self, channel: &str) -> Option<String> {
        self.shared
            .channels
            .get(channel)
            .map(|channel| channel.fingerprint.clone())
    }

    fn compact(&self, id: SessionId) -> BoxFuture<'_, Result<(), RunnerError>> {
        Box::pin(async move {
            let mut guard = self.sessions.begin_turn(&id)?;
            let channel = &self.shared.channels[&guard.handle.channel.clone()];
            self.shared
                .command(channel, &mut guard, crate::runner::COMPACT_COMMAND, "")
                .await
                .map(drop)
                .map_err(RunnerError::Command)
        })
    }

    fn start(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionHandle, RunnerError>> {
        Box::pin(async move {
            if !self.shared.channels.contains_key(&spec.channel) {
                return Err(RunnerError::UnknownChannel(spec.channel));
            }
            self.sessions.start(&spec)
        })
    }

    fn resume(&self, handle: SessionHandle) -> BoxFuture<'_, Result<SessionHandle, RunnerError>> {
        Box::pin(async move {
            if !self.shared.channels.contains_key(&handle.channel) {
                return Err(RunnerError::UnknownChannel(handle.channel));
            }
            Ok(self.sessions.resume(handle))
        })
    }

    fn session(&self, id: &SessionId) -> Option<SessionHandle> {
        self.sessions.get(id)
    }

    fn turn(
        &self,
        id: SessionId,
        input: TurnInput,
    ) -> BoxFuture<'_, Result<TurnStream, RunnerError>> {
        Box::pin(async move {
            let wait =
                Duration::from_millis(self.shared.process.turn_timeout_ms) + self.shared.grace();
            let mut guard = self.sessions.queue_turn(&id, wait).await?;
            if !self.shared.channels.contains_key(&guard.handle.channel) {
                return Err(RunnerError::UnknownChannel(guard.handle.channel.clone()));
            }
            let shared = Arc::clone(&self.shared);
            let (sender, stream) = TurnStream::channel();
            tokio::spawn(async move {
                let channel = &shared.channels[&guard.handle.channel];
                let event = shared.turn(channel, &mut guard, &input, &sender).await;
                drop(guard);
                let _ = sender.send(event).await;
            });
            Ok(stream)
        })
    }

    fn cancel(&self, id: SessionId) -> BoxFuture<'_, Result<bool, RunnerError>> {
        Box::pin(async move { self.sessions.cancel(&id) })
    }

    fn forget(&self, id: SessionId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.sessions.forget(&id);
            self.shared.pool.discard(&id).await;
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.sessions.cancel_all();
            self.shared.pool.stop_all().await;
        })
    }
}
