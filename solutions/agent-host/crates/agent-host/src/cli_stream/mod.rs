mod parse;
pub mod session_files;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

pub use parse::StreamParser;

use crate::config::{
    CliStreamArgs, CliStreamConfig, InstanceConfig, McpServer, ProcessConfig, ProcessMode,
};
use crate::policy::{self, ChannelPolicy};
use crate::process::{self, AgentProcess, Pumped, WarmPool};
use crate::runner::{
    BoxFuture, Capabilities, Event, FailureKind, Runner, RunnerCommand, RunnerError, SessionHandle,
    SessionId, SessionSpec, TurnInput, TurnSender, TurnStream, channel_commands, command_as_turn,
};
use crate::sessions::{SessionTable, TurnGuard};

struct ChannelSetup {
    mode: ProcessMode,
    account_connectors: bool,
    vars: BTreeMap<&'static str, String>,
}

struct Shared {
    process: ProcessConfig,
    args: CliStreamArgs,
    connector_args: Vec<Vec<String>>,
    state_dir: PathBuf,
    channels: BTreeMap<String, ChannelSetup>,
    warm: Arc<WarmPool>,
}

pub const STREAM_COMMANDS: [(&str, &str); 3] = [
    ("compact", "Сжать контекст текущего чата"),
    ("context", "Заполнение контекста"),
    ("usage", "Расход и лимиты"),
];

pub struct CliStreamRunner {
    commands: BTreeMap<String, Vec<RunnerCommand>>,
    shared: Arc<Shared>,
    sessions: Arc<SessionTable>,
}

impl CliStreamRunner {
    pub fn new(
        config: &InstanceConfig,
        runner: &CliStreamConfig,
    ) -> Result<Arc<Self>, RunnerError> {
        crate::isolation::prepare(config)?;
        let policies = policy::resolve(config, &runner.process.default_deny_tools)?;
        let prompts = prepare_prompts(config)?;
        if let Some(link) = &runner.skills_link {
            expose_skills(config, link)?;
        }
        let mcp_dir = config.state_dir.join("mcp");
        std::fs::create_dir_all(&mcp_dir)?;
        let mut channels = BTreeMap::new();
        for (name, channel) in &config.channels {
            let policy = &policies[name];
            let mcp_config = mcp_dir.join(format!("{name}.json"));
            write_mcp_config(&mcp_config, &config.mcp_servers, policy)?;
            let mut vars = BTreeMap::new();
            vars.insert("instance", config.instance.clone());
            vars.insert("channel", name.clone());
            vars.insert("system_prompt_file", path_string(&prompts[name]));
            vars.insert("persona_file", path_string(&config.persona_file));
            vars.insert("mcp_config", path_string(&mcp_config));
            vars.insert("allowed_tools", policy.allow.join(","));
            vars.insert("denied_tools", policy.deny.join(","));
            vars.insert("state_dir", path_string(&config.state_dir));
            channel.insert_model_vars(runner.process.model.as_ref(), &mut vars);
            vars.insert("builtin_tools", channel.builtin_tools.join(","));
            channels.insert(
                name.clone(),
                ChannelSetup {
                    mode: channel.process,
                    account_connectors: channel.account_connectors,
                    vars,
                },
            );
        }
        let warm = WarmPool::new(
            Duration::from_millis(runner.process.idle_timeout_ms),
            Duration::from_millis(runner.process.cancel_grace_ms),
        );
        Ok(Arc::new(Self {
            commands: channel_commands(config, &STREAM_COMMANDS),
            shared: Arc::new(Shared {
                process: runner.process.clone(),
                args: runner.args.clone(),
                connector_args: connector_base(config, &runner.args.base),
                state_dir: config.state_dir.clone(),
                channels,
                warm,
            }),
            sessions: Arc::default(),
        }))
    }

    pub async fn warm_processes(&self) -> usize {
        self.shared.warm.count().await
    }
}

pub const SUGGESTIONS_RULE: &str = "You may end a reply with up to 3 short follow-ups the owner is likely to tap, on the last line as [[suggest: Short Russian phrase | Another phrase => /command args]]. Each label is a human phrase of at most 40 characters, never a raw command; a tap sends the label, or the text after => when given. Skip the line when no follow-up is obvious.";

pub fn prepare_prompts(config: &InstanceConfig) -> Result<BTreeMap<String, PathBuf>, RunnerError> {
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .map_err(|error| RunnerError::Config(format!("{}: {error}", path.display())))
    };
    let mut persona = read(&config.persona_file)?.trim_end().to_owned();
    for context in &config.context_files {
        persona.push_str("\n\n");
        persona.push_str(read(context)?.trim_end());
    }
    let dir = config.state_dir.join("prompts");
    std::fs::create_dir_all(&dir)?;
    let mut prompts = BTreeMap::new();
    for (name, channel) in &config.channels {
        let mut text = persona.trim_end().to_owned();
        for prompt in channel
            .prompt_file
            .iter()
            .chain(&channel.extra_prompt_files)
        {
            text.push_str("\n\n");
            text.push_str(read(prompt)?.trim_end());
        }
        for skill in inline_skills(config, name) {
            text.push_str("\n\n");
            text.push_str(&skill);
        }
        if config.serves_chat(name) {
            text.push_str("\n\n");
            text.push_str(SUGGESTIONS_RULE);
        }
        text.push('\n');
        let path = dir.join(format!("{name}.md"));
        crate::isolation::write_changed(&path, text.as_bytes())?;
        prompts.insert(name.clone(), path);
    }
    Ok(prompts)
}

fn inline_skills(config: &InstanceConfig, channel: &str) -> Vec<String> {
    let Some(dir) = config.skills.dir.as_ref().filter(|_| config.skills.inline) else {
        return Vec::new();
    };
    config
        .channel_skills(channel)
        .iter()
        .filter_map(|name| {
            let text = std::fs::read_to_string(dir.join(name).join("SKILL.md")).ok()?;
            let (description, body) = split_skill(&text);
            Some(format!("# Skill {name}: {description}\n\n{}", body.trim()))
        })
        .collect()
}

fn split_skill(text: &str) -> (&str, &str) {
    let Some((front, body)) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
    else {
        return ("", text);
    };
    let description = front
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .unwrap_or_default();
    (description.trim(), body)
}

const NO_SKILLS_DIR: &str = "no-skills";
const READ_ONLY_DIR: u32 = 0o555;

pub fn expose_skills(config: &InstanceConfig, link: &Path) -> Result<(), RunnerError> {
    use std::os::unix::fs::PermissionsExt;
    if !config.skills.inline {
        return config
            .skills
            .dir
            .as_ref()
            .map_or(Ok(()), |dir| link_skills(dir, link));
    }
    let empty = config.state_dir.join(NO_SKILLS_DIR);
    std::fs::create_dir_all(&empty)?;
    std::fs::set_permissions(&empty, std::fs::Permissions::from_mode(READ_ONLY_DIR))?;
    link_skills(&empty, link)
}

pub fn link_skills(dir: &Path, link: &Path) -> Result<(), RunnerError> {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::symlink_metadata(link) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::remove_file(link)?,
        Ok(_) => {
            return Err(RunnerError::Config(format!(
                "skills_link {} exists and is not a symlink",
                link.display()
            )));
        }
        Err(_) => {}
    }
    std::os::unix::fs::symlink(dir, link)?;
    Ok(())
}

pub fn write_mcp_config(
    path: &Path,
    servers: &BTreeMap<String, McpServer>,
    policy: &ChannelPolicy,
) -> Result<(), RunnerError> {
    let mut entries = serde_json::Map::new();
    for name in &policy.mcp_servers {
        let server = &servers[name];
        let mut entry = json!({ "type": "http", "url": server.url });
        let mut headers = serde_json::Map::new();
        if let Some(env) = &server.token_env {
            headers.insert(
                "Authorization".to_owned(),
                json!(format!("Bearer ${{{env}}}")),
            );
        }
        for (name, value) in &server.headers {
            headers.insert(name.clone(), json!(value));
        }
        if !headers.is_empty() {
            entry["headers"] = serde_json::Value::Object(headers);
        }
        entries.insert(name.clone(), entry);
    }
    let text = serde_json::to_string_pretty(&json!({ "mcpServers": entries }))
        .map_err(|error| RunnerError::Config(error.to_string()))?;
    crate::isolation::write_changed(path, text.as_bytes())?;
    Ok(())
}

#[must_use]
pub fn connector_base(config: &InstanceConfig, base: &[Vec<String>]) -> Vec<Vec<String>> {
    let Some(connectors) = config.account_connectors.as_ref() else {
        return base.to_vec();
    };
    let replacements = &connectors.replace_arg_groups;
    base.iter()
        .filter(|group| !connectors.drop_arg_groups.contains(group))
        .filter_map(|group| {
            match replacements
                .iter()
                .find(|replacement| replacement.from == *group)
            {
                Some(replacement) if replacement.to.is_empty() => None,
                Some(replacement) => Some(replacement.to.clone()),
                None => Some(group.clone()),
            }
        })
        .collect()
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Shared {
    fn args(&self, setup: &ChannelSetup, handle: &SessionHandle, mode: ProcessMode) -> Vec<String> {
        let mut vars = setup.vars.clone();
        vars.insert("session_id", handle.id.to_string());
        let session = if handle.established {
            &self.args.resume_session
        } else {
            &self.args.new_session
        };
        let tail = match mode {
            ProcessMode::Cold => &self.args.cold,
            ProcessMode::Warm => &self.args.warm,
        };
        let base = if setup.account_connectors {
            &self.connector_args
        } else {
            &self.args.base
        };
        let mut args = process::expand(base, &vars);
        args.extend(process::expand(session, &vars));
        args.extend(process::expand(tail, &vars));
        args
    }

    fn spawn(
        &self,
        setup: &ChannelSetup,
        handle: &SessionHandle,
        mode: ProcessMode,
    ) -> Result<AgentProcess, Event> {
        let args = self.args(setup, handle, mode);
        AgentProcess::spawn(process::command(&self.process, &args, &self.state_dir)).map_err(
            |error| {
                Event::failed(
                    FailureKind::Crash,
                    format!("cannot start agent process: {error}"),
                )
            },
        )
    }

    fn grace(&self) -> Duration {
        Duration::from_millis(self.process.cancel_grace_ms)
    }

    fn queue_wait(&self) -> Duration {
        Duration::from_millis(self.process.turn_timeout_ms) + self.grace()
    }

    async fn await_exit(&self, mut agent: AgentProcess) {
        let grace = self.grace();
        if tokio::time::timeout(grace, agent.child.wait())
            .await
            .is_err()
        {
            agent.stop(grace).await;
        }
    }

    fn deadline(&self) -> tokio::time::Instant {
        tokio::time::Instant::now() + Duration::from_millis(self.process.turn_timeout_ms)
    }

    async fn cold(
        &self,
        setup: &ChannelSetup,
        guard: &mut TurnGuard,
        input: &TurnInput,
        sender: &TurnSender,
        exiting: &mut Option<AgentProcess>,
    ) -> Event {
        if let Some(idle) = self.warm.take(&guard.handle.id).await {
            idle.stop(self.grace()).await;
        }
        let mut agent = match self.spawn(setup, &guard.handle, ProcessMode::Cold) {
            Ok(agent) => agent,
            Err(event) => return event,
        };
        let prompt = input.render();
        let written = agent.send_and_close(&prompt).await;
        if let Err(error) = written {
            agent.stop(self.grace()).await;
            return Event::failed(FailureKind::Crash, format!("cannot send prompt: {error}"));
        }
        let mut parser = StreamParser::default();
        let deadline = self.deadline();
        let pumped = process::pump(&mut agent, &guard.cancel, deadline, sender, |line| {
            parser.feed(line)
        })
        .await;
        if parser.initialized {
            guard.established(parser.native_session.clone());
        }
        match pumped {
            Pumped::Terminal(event) => {
                *exiting = Some(agent);
                event
            }
            Pumped::Eof => agent.exit_failure(self.grace()).await,
            Pumped::Cancelled => {
                agent.stop(self.grace()).await;
                Event::failed(FailureKind::Cancelled, "turn cancelled")
            }
            Pumped::TimedOut => {
                agent.stop(self.grace()).await;
                Event::failed(FailureKind::Timeout, "turn timed out")
            }
        }
    }

    async fn warm(
        &self,
        setup: &ChannelSetup,
        guard: &mut TurnGuard,
        input: &TurnInput,
        sender: &TurnSender,
    ) -> Event {
        let id = guard.handle.id.clone();
        let message = json!({
            "type": "user",
            "message": { "role": "user", "content": [{ "type": "text", "text": input.render() }] },
        })
        .to_string();
        let mut agent = match self.warm.take(&id).await {
            Some(mut agent) => {
                if agent.write_line(&message).await.is_ok() {
                    agent
                } else {
                    agent.stop(self.grace()).await;
                    match self.fresh_warm(setup, guard, &message).await {
                        Ok(agent) => agent,
                        Err(event) => return event,
                    }
                }
            }
            None => match self.fresh_warm(setup, guard, &message).await {
                Ok(agent) => agent,
                Err(event) => return event,
            },
        };
        let mut parser = StreamParser::default();
        let deadline = self.deadline();
        let pumped = process::pump(&mut agent, &guard.cancel, deadline, sender, |line| {
            parser.feed(line)
        })
        .await;
        if parser.initialized {
            guard.established(parser.native_session.clone());
        }
        match pumped {
            Pumped::Terminal(event) => {
                self.warm.put(id, agent).await;
                event
            }
            Pumped::Eof => agent.exit_failure(self.grace()).await,
            Pumped::Cancelled => {
                agent.stop(self.grace()).await;
                Event::failed(FailureKind::Cancelled, "turn cancelled")
            }
            Pumped::TimedOut => {
                agent.stop(self.grace()).await;
                Event::failed(FailureKind::Timeout, "turn timed out")
            }
        }
    }

    async fn fresh_warm(
        &self,
        setup: &ChannelSetup,
        guard: &TurnGuard,
        message: &str,
    ) -> Result<AgentProcess, Event> {
        let mut agent = self.spawn(setup, &guard.handle, ProcessMode::Warm)?;
        if let Err(error) = agent.write_line(message).await {
            agent.stop(self.grace()).await;
            return Err(Event::failed(
                FailureKind::Crash,
                format!("cannot send prompt: {error}"),
            ));
        }
        Ok(agent)
    }
}

impl Runner for CliStreamRunner {
    fn kind(&self) -> &'static str {
        "cli-stream"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume: true,
            streaming: true,
            warm_process: true,
            mcp: true,
            tool_allowlist: true,
            cancel: true,
            caller_session_id: true,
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
            let channel = self
                .sessions
                .get(&id)
                .ok_or_else(|| RunnerError::UnknownSession(id.clone()))?
                .channel;
            if !self
                .commands(&channel)
                .iter()
                .any(|command| command.name == name)
            {
                return Err(RunnerError::UnknownCommand(name));
            }
            command_as_turn(self, id, &name, &args).await
        })
    }

    fn compact(&self, id: SessionId) -> BoxFuture<'_, Result<(), RunnerError>> {
        Box::pin(async move {
            command_as_turn(self, id, crate::runner::COMPACT_COMMAND, "")
                .await
                .map(drop)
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
            let mut guard = self
                .sessions
                .queue_turn(&id, self.shared.queue_wait())
                .await?;
            let channel = input
                .channel
                .clone()
                .filter(|channel| self.shared.channels.contains_key(channel))
                .unwrap_or_else(|| guard.handle.channel.clone());
            if !self.shared.channels.contains_key(&channel) {
                return Err(RunnerError::UnknownChannel(channel));
            }
            let shared = Arc::clone(&self.shared);
            let (sender, stream) = TurnStream::channel();
            tokio::spawn(async move {
                let setup = &shared.channels[&channel];
                let mut exiting = None;
                let event = match setup.mode {
                    ProcessMode::Cold => {
                        shared
                            .cold(setup, &mut guard, &input, &sender, &mut exiting)
                            .await
                    }
                    ProcessMode::Warm => shared.warm(setup, &mut guard, &input, &sender).await,
                };
                let _ = sender.send(event).await;
                if let Some(agent) = exiting {
                    shared.await_exit(agent).await;
                }
                drop(guard);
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
            self.shared.warm.discard(&id).await;
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.sessions.cancel_all();
            self.shared.warm.stop_all().await;
        })
    }

    fn recycle(&self) -> BoxFuture<'_, usize> {
        Box::pin(async move {
            let warm = self.shared.warm.count().await;
            self.shared.warm.stop_all().await;
            warm
        })
    }
}
