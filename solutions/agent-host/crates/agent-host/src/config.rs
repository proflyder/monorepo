use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::runner::RunnerError;

const DEFAULT_TURN_TIMEOUT_MS: u64 = 300_000;
const DEFAULT_IDLE_TIMEOUT_MS: u64 = 600_000;
const DEFAULT_CANCEL_GRACE_MS: u64 = 3_000;
const DEFAULT_FORBIDDEN_ARG_PATTERNS: [&str; 4] = [
    "dangerously",
    "skip-permissions",
    "skip_permissions",
    "bypass",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceConfig {
    pub instance: String,
    pub state_dir: PathBuf,
    pub persona_file: PathBuf,
    #[serde(default)]
    pub context_files: Vec<PathBuf>,
    #[serde(default)]
    pub skills: Skills,
    #[serde(default)]
    pub mcp_servers: BTreeMap<String, McpServer>,
    #[serde(default)]
    pub toolsets: BTreeMap<String, Vec<String>>,
    pub channels: BTreeMap<String, Channel>,
    pub runner: RunnerConfig,
    #[serde(default)]
    pub api: Option<ApiConfig>,
    #[serde(default)]
    pub telegram: Option<TelegramConfig>,
    #[serde(default)]
    pub egress: Option<EgressConfig>,
    #[serde(default)]
    pub workspace: Option<WorkspaceConfig>,
    #[serde(default)]
    pub mcp_env_dir: Option<PathBuf>,
    #[serde(default)]
    pub bb: Option<BbConfig>,
    #[serde(default)]
    pub chat: ChatConfig,
    #[serde(default)]
    pub cli: Option<InteractiveConfig>,
    #[serde(default)]
    pub watches: Vec<crate::watch::WatchConfig>,
    #[serde(default)]
    pub account_connectors: Option<AccountConnectors>,
    #[serde(default)]
    pub cli_config_files: Vec<CliConfigFile>,
    #[serde(default)]
    pub write_tools: crate::writes::WriteTools,
    #[serde(default)]
    pub tracks: Option<crate::tracks::TracksConfig>,
    #[serde(default)]
    pub compaction: crate::compaction::CompactionConfig,
    #[serde(default)]
    pub commands: Vec<crate::local_commands::LocalCommand>,
    #[serde(default)]
    pub bb_spawn: BbSpawnConfig,
    #[serde(default)]
    pub agents: AgentsConfig,
    #[serde(default)]
    pub tool_hints: Option<crate::tool_hints::ToolHintsConfig>,
    #[serde(skip)]
    pub ignored_fields: Vec<String>,
    #[serde(skip)]
    pub source: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountConnectors {
    pub replace_arg_groups: Vec<ArgReplacement>,
    #[serde(default)]
    pub drop_arg_groups: Vec<Vec<String>>,
    #[serde(default)]
    pub deny_builtin_tools: Vec<String>,
    #[serde(default)]
    pub allow_tools: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ArgReplacement {
    pub from: Vec<String>,
    #[serde(default)]
    pub to: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliConfigFile {
    pub path: PathBuf,
    pub merge: serde_json::Value,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatConfig {
    #[serde(default)]
    pub database: Option<PathBuf>,
    #[serde(default)]
    pub media_dir: Option<PathBuf>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub stt_addrs: Vec<String>,
    #[serde(default)]
    pub speaker: Option<SpeakerConfig>,
    #[serde(default)]
    pub alerts: Option<AlertsConfig>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertsConfig {
    pub title: String,
    #[serde(default)]
    pub telegram_chat: Option<crate::watch::ChatRef>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeakerConfig {
    pub title: String,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default = "default_voice_context_turns")]
    pub context_turns: usize,
}

const fn default_voice_context_turns() -> usize {
    6
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    pub url_env: String,
    #[serde(default)]
    pub token_env: Option<String>,
    #[serde(default = "default_workspace_branch")]
    pub branch: String,
    #[serde(default)]
    pub branch_env: Option<String>,
    #[serde(default = "default_refresh_interval")]
    pub refresh_interval_s: u64,
    #[serde(default = "default_max_age")]
    pub max_age_s: u64,
    #[serde(default = "default_overlay_path")]
    pub overlay: PathBuf,
    #[serde(default = "default_git_program")]
    pub git: PathBuf,
    #[serde(default = "default_git_username")]
    pub username: String,
    #[serde(default = "default_git_timeout")]
    pub git_timeout_s: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BbDefaults {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_level: Option<String>,
    #[serde(default)]
    pub machine: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Bb,
    Hub,
}

impl Backend {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bb => "bb",
            Self::Hub => "hub",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentsConfig {
    #[serde(default)]
    pub backend: Backend,
    #[serde(default)]
    pub hub_state_dir: Option<PathBuf>,
    #[serde(default)]
    pub relay: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BbSpawnConfig {
    #[serde(default)]
    pub targets_file: Option<PathBuf>,
    #[serde(default)]
    pub prompt_rules: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BbConfig {
    pub listen: String,
    pub address_env: String,
    #[serde(default = "default_bb_user")]
    pub user: String,
    pub key_file: PathBuf,
    pub known_hosts_file: PathBuf,
    #[serde(default = "default_bb_timeout")]
    pub timeout_s: u64,
    #[serde(default)]
    pub defaults: BbDefaults,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub thread_url: Option<String>,
    #[serde(default = "default_child_reasoning")]
    pub child_reasoning_level: String,
    #[serde(default = "default_monitor_interval")]
    pub monitor_interval_s: u64,
    #[serde(default)]
    pub worker_compaction: WorkerCompaction,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerCompaction {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_worker_context_percent")]
    pub context_percent: u8,
}

impl Default for WorkerCompaction {
    fn default() -> Self {
        Self {
            enabled: true,
            context_percent: default_worker_context_percent(),
        }
    }
}

const fn default_true() -> bool {
    true
}

const fn default_worker_context_percent() -> u8 {
    70
}

fn default_child_reasoning() -> String {
    "low".to_owned()
}

const fn default_monitor_interval() -> u64 {
    60
}

pub const AGENTS_SERVER: &str = "agents";
pub const AGENTS_TOKEN_ENV: &str = "AGENT_HOST_AGENTS_MCP_TOKEN";
const MAX_RELAY_ADDRESS_CHARS: usize = 255;
pub const WORKSPACE_DIR: &str = "workspace";

fn is_host_and_port(address: &str) -> bool {
    address.rsplit_once(':').is_some_and(|(host, port)| {
        !host.is_empty()
            && address.len() <= MAX_RELAY_ADDRESS_CHARS
            && host.bytes().all(|byte| byte.is_ascii_graphic())
            && !host.contains('/')
            && port.parse::<u16>().is_ok_and(|port| port > 0)
    })
}

fn default_workspace_branch() -> String {
    "main".to_owned()
}

const fn default_refresh_interval() -> u64 {
    600
}

const fn default_max_age() -> u64 {
    900
}

fn default_overlay_path() -> PathBuf {
    PathBuf::from(".agent-host/instance.yaml")
}

fn default_git_program() -> PathBuf {
    PathBuf::from("git")
}

fn default_git_username() -> String {
    "git".to_owned()
}

const fn default_git_timeout() -> u64 {
    120
}

fn default_bb_user() -> String {
    "bb".to_owned()
}

const fn default_bb_timeout() -> u64 {
    20
}

#[derive(Clone, Default)]
pub struct SecretEnv(pub BTreeMap<String, String>);

impl std::fmt::Debug for SecretEnv {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_set().entries(self.0.keys()).finish()
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegramConfig {
    pub token_env: String,
    pub owner_id_env: String,
    pub channel: String,
    #[serde(default = "default_telegram_api")]
    pub api_url: String,
    #[serde(default = "default_poll_timeout")]
    pub poll_timeout_s: u64,
    #[serde(default = "default_edit_interval")]
    pub edit_interval_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressConfig {
    pub listen: String,
    pub allow_hosts: Vec<String>,
    #[serde(default = "default_egress_ports")]
    pub allow_ports: Vec<u16>,
}

fn is_command_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

impl Channel {
    #[must_use]
    pub fn allows_command(&self, name: &str) -> bool {
        let listed = |names: &[String]| names.iter().any(|entry| entry == name);
        self.allow_commands.as_deref().is_none_or(listed) && !listed(&self.deny_commands)
    }

    pub fn insert_model_vars(
        &self,
        process_model: Option<&String>,
        vars: &mut BTreeMap<&'static str, String>,
    ) {
        let model = self
            .model
            .as_ref()
            .or(process_model)
            .cloned()
            .unwrap_or_default();
        vars.insert("model", model);
        vars.insert("reasoning", self.reasoning.clone().unwrap_or_default());
    }
}

impl InstanceConfig {
    #[must_use]
    pub fn missing_skills(&self) -> Vec<String> {
        let shipped = |name: &String| {
            self.skills
                .dir
                .as_ref()
                .is_some_and(|dir| dir.join(name).join("SKILL.md").is_file())
        };
        self.skills
            .enabled
            .iter()
            .filter(|name| !shipped(name))
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn serves_chat(&self, channel: &str) -> bool {
        let app = self
            .chat
            .channel
            .as_deref()
            .or_else(|| self.api.as_ref().map(|api| api.sessions_channel.as_str()));
        let telegram = self
            .telegram
            .as_ref()
            .map(|telegram| telegram.channel.as_str());
        app == Some(channel) || telegram == Some(channel)
    }

    #[must_use]
    pub fn channel_skills(&self, channel: &str) -> &[String] {
        self.channels
            .get(channel)
            .and_then(|channel| channel.skills.as_ref())
            .unwrap_or(&self.skills.enabled)
    }

    #[must_use]
    pub fn skill_commands(&self, channel: &str) -> Vec<(String, String)> {
        let allowed = self.channel_skills(channel);
        self.skills
            .commands
            .iter()
            .filter(|(skill, _)| allowed.contains(skill))
            .map(|(skill, description)| (skill.clone(), description.clone()))
            .collect()
    }
}

fn default_telegram_api() -> String {
    "https://api.telegram.org".to_owned()
}

const fn default_poll_timeout() -> u64 {
    50
}

const fn default_edit_interval() -> u64 {
    1500
}

fn default_egress_ports() -> Vec<u16> {
    vec![443]
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiConfig {
    pub listen: String,
    pub key_env: String,
    #[serde(default = "default_model_id")]
    pub model_id: String,
    pub completions_channel: String,
    pub sessions_channel: String,
    #[serde(default)]
    pub database: Option<PathBuf>,
}

fn default_model_id() -> String {
    "agent".to_owned()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guarantees {
    #[serde(default)]
    pub arg_groups: Vec<Vec<String>>,
    #[serde(default)]
    pub params: BTreeMap<String, serde_json::Value>,
    pub config_dir_env: String,
    #[serde(default)]
    pub full_access: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skills {
    #[serde(default)]
    pub dir: Option<PathBuf>,
    #[serde(default)]
    pub enabled: Vec<String>,
    #[serde(default)]
    pub inline: bool,
    #[serde(default)]
    pub commands: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServer {
    pub url: String,
    #[serde(default)]
    pub token_env: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(skip)]
    pub builtin: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub login: Option<InteractiveConfig>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProcessMode {
    #[default]
    Cold,
    Warm,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    #[serde(default)]
    pub prompt_file: Option<PathBuf>,
    #[serde(default)]
    pub toolsets: Vec<String>,
    #[serde(default)]
    pub allow_tools: Vec<String>,
    #[serde(default)]
    pub deny_tools: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Option<Vec<String>>,
    #[serde(default)]
    pub skills: Option<Vec<String>>,
    #[serde(default)]
    pub process: ProcessMode,
    #[serde(default)]
    pub quote_context: bool,
    #[serde(default)]
    pub builtin_tools: Vec<String>,
    #[serde(default)]
    pub allow_commands: Option<Vec<String>>,
    #[serde(default)]
    pub deny_commands: Vec<String>,
    #[serde(default)]
    pub turn_params: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(skip)]
    pub extra_prompt_files: Vec<PathBuf>,
    #[serde(skip)]
    pub account_connectors: bool,
    #[serde(skip)]
    pub synthesized: bool,
    #[serde(skip)]
    pub write_scopes: Vec<String>,
    #[serde(skip)]
    pub required_connectors: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RunnerConfig {
    Fake,
    CliStream(CliStreamConfig),
    CliRpc(CliRpcConfig),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessConfig {
    pub program: PathBuf,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub working_dir: Option<PathBuf>,
    #[serde(default)]
    pub env_passthrough: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "default_turn_timeout")]
    pub turn_timeout_ms: u64,
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout_ms: u64,
    #[serde(default = "default_cancel_grace")]
    pub cancel_grace_ms: u64,
    #[serde(default)]
    pub default_deny_tools: Vec<String>,
    #[serde(default = "default_forbidden_patterns")]
    pub forbidden_arg_patterns: Vec<String>,
    #[serde(default)]
    pub feature_helpers: Option<FeatureHelpers>,
    #[serde(skip)]
    pub secret_env: SecretEnv,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureHelpers {
    pub list_args: Vec<String>,
    pub helpers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliStreamArgs {
    #[serde(default)]
    pub base: Vec<Vec<String>>,
    #[serde(default)]
    pub new_session: Vec<Vec<String>>,
    #[serde(default)]
    pub resume_session: Vec<Vec<String>>,
    #[serde(default)]
    pub cold: Vec<Vec<String>>,
    #[serde(default)]
    pub warm: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliStreamConfig {
    pub process: ProcessConfig,
    pub args: CliStreamArgs,
    pub guarantees: Guarantees,
    #[serde(default)]
    pub skills_link: Option<PathBuf>,
    #[serde(default)]
    pub login: Option<LoginConfig>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InteractiveConfig {
    #[serde(default)]
    pub args: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginConfig {
    pub args: Vec<Vec<String>>,
    pub credentials_file: PathBuf,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliRpcConfig {
    pub process: ProcessConfig,
    #[serde(default)]
    pub args: Vec<Vec<String>>,
    #[serde(default)]
    pub mcp_server_args: Vec<Vec<String>>,
    #[serde(default)]
    pub thread_params: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub turn_params: BTreeMap<String, serde_json::Value>,
    pub guarantees: Guarantees,
    #[serde(default)]
    pub skills_link: Option<PathBuf>,
    #[serde(default)]
    pub login: Option<LoginConfig>,
}

const fn default_turn_timeout() -> u64 {
    DEFAULT_TURN_TIMEOUT_MS
}

const fn default_idle_timeout() -> u64 {
    DEFAULT_IDLE_TIMEOUT_MS
}

const fn default_cancel_grace() -> u64 {
    DEFAULT_CANCEL_GRACE_MS
}

fn default_forbidden_patterns() -> Vec<String> {
    DEFAULT_FORBIDDEN_ARG_PATTERNS
        .iter()
        .map(|pattern| (*pattern).to_owned())
        .collect()
}

impl InstanceConfig {
    pub fn load(path: &Path) -> Result<Self, RunnerError> {
        let text = std::fs::read_to_string(path)?;
        let absolute = std::path::absolute(path)?;
        let base = absolute.parent().unwrap_or_else(|| Path::new("/"));
        let mut config = Self::parse(&text, base)?;
        config.source = Some(absolute);
        Ok(config)
    }

    pub fn parse(text: &str, base: &Path) -> Result<Self, RunnerError> {
        let tree: serde_json::Value =
            serde_saphyr::from_str(text).map_err(|error| RunnerError::Config(error.to_string()))?;
        let parsed = crate::lenient::parse::<Self>(tree).map_err(RunnerError::Config)?;
        let mut config = parsed.value;
        for field in &parsed.ignored {
            eprintln!(
                "{}",
                serde_json::json!({ "event": "config_field_ignored", "field": field })
            );
        }
        config.ignored_fields = parsed.ignored;
        config.resolve_paths(base);
        crate::watch::install_channels(&mut config).map_err(RunnerError::Config)?;
        crate::tracks::install_channels(&mut config).map_err(RunnerError::Config)?;
        config.validate()?;
        Ok(config)
    }

    fn resolve_paths(&mut self, base: &Path) {
        let join = |path: &mut PathBuf| {
            if path.is_relative() {
                *path = base.join(&*path);
            }
        };
        join(&mut self.state_dir);
        join(&mut self.persona_file);
        self.context_files.iter_mut().for_each(join);
        if let Some(database) = self.api.as_mut().and_then(|api| api.database.as_mut()) {
            join(database);
        }
        if let Some(dir) = &mut self.skills.dir {
            join(dir);
        }
        if let Some(dir) = &mut self.agents.hub_state_dir {
            join(dir);
        }
        if let Some(file) = &mut self.bb_spawn.targets_file {
            join(file);
        }
        for channel in self.channels.values_mut() {
            if let Some(prompt) = &mut channel.prompt_file {
                join(prompt);
            }
        }
        let process = match &mut self.runner {
            RunnerConfig::Fake => None,
            RunnerConfig::CliStream(runner) => {
                if let Some(link) = &mut runner.skills_link {
                    join(link);
                }
                Some(&mut runner.process)
            }
            RunnerConfig::CliRpc(runner) => {
                if let Some(link) = &mut runner.skills_link {
                    join(link);
                }
                Some(&mut runner.process)
            }
        };
        if let Some(process) = process {
            if process.program.components().count() > 1 {
                join(&mut process.program);
            }
            if let Some(dir) = &mut process.working_dir {
                join(dir);
            }
        }
    }

    #[must_use]
    pub fn lock_problem(&self) -> Option<String> {
        let locked = self.bb.as_ref().filter(|bb| bb.locked)?;
        let (project, field) = match self.agents.backend {
            Backend::Bb => (&locked.defaults.project, "bb.defaults.project"),
            Backend::Hub => (&self.agents.target, "agents.target"),
        };
        project
            .is_none()
            .then(|| format!("bb.locked needs {field}"))
    }

    pub fn validate(&self) -> Result<(), RunnerError> {
        let invalid = |message: String| Err(RunnerError::Config(message));
        self.compaction.validate().map_err(RunnerError::Config)?;
        if self.instance.is_empty()
            || !self
                .instance
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return invalid(format!(
                "instance name {:?} must be [a-z0-9-]+",
                self.instance
            ));
        }
        if self.channels.is_empty() {
            return invalid("at least one channel is required".into());
        }
        for (name, channel) in &self.channels {
            for toolset in &channel.toolsets {
                if !self.toolsets.contains_key(toolset) {
                    return invalid(format!("channel {name}: unknown toolset {toolset}"));
                }
            }
            for server in channel.mcp_servers.iter().flatten() {
                if !self.mcp_servers.contains_key(server) {
                    return invalid(format!("channel {name}: unknown MCP server {server}"));
                }
            }
            for skill in channel.skills.iter().flatten() {
                if !self.skills.enabled.contains(skill) {
                    return invalid(format!("channel {name}: skill {skill} is not enabled"));
                }
            }
        }
        for (skill, description) in &self.skills.commands {
            if !self.skills.enabled.contains(skill) {
                return invalid(format!("skills.commands: skill {skill} is not enabled"));
            }
            if !is_command_name(skill) || description.trim().is_empty() {
                return invalid(format!("skills.commands: {skill} is not a valid command"));
            }
        }
        if let Some(telegram) = &self.telegram
            && !self.channels.contains_key(&telegram.channel)
        {
            return invalid(format!("telegram: unknown channel {}", telegram.channel));
        }
        for (field, channel) in [
            ("chat.channel", self.chat.channel.as_ref()),
            (
                "chat.speaker.channel",
                self.chat
                    .speaker
                    .as_ref()
                    .and_then(|speaker| speaker.channel.as_ref()),
            ),
        ] {
            if let Some(channel) = channel
                && !self.channels.contains_key(channel)
            {
                return invalid(format!("{field}: unknown channel {channel}"));
            }
        }
        if let Some(speaker) = &self.chat.speaker
            && (speaker.title.trim().is_empty() || speaker.context_turns == 0)
        {
            return invalid("chat.speaker needs a title and context_turns above zero".into());
        }
        if let Some(alerts) = &self.chat.alerts
            && alerts.title.trim().is_empty()
        {
            return invalid("chat.alerts needs a title".into());
        }
        if let Some(target) = self
            .chat
            .alerts
            .as_ref()
            .and_then(|alerts| alerts.telegram_chat.as_ref())
            && !target.is_valid()
        {
            return invalid(
                "chat.alerts.telegram_chat must be a numeric chat id or @username".into(),
            );
        }
        if let Some(egress) = &self.egress {
            if !is_loopback(&egress.listen) {
                return invalid("egress.listen must be a loopback address".into());
            }
            if egress.allow_hosts.is_empty() || egress.allow_ports.is_empty() {
                return invalid("egress needs allow_hosts and allow_ports".into());
            }
            if let Some(process) = self.process() {
                let expected = format!("http://{}", egress.listen);
                for name in ["HTTPS_PROXY", "HTTP_PROXY"] {
                    if process.env.get(name) != Some(&expected) {
                        return invalid(format!("egress: process.env.{name} must be {expected}"));
                    }
                }
            }
        }
        for (name, server) in &self.mcp_servers {
            server
                .check()
                .map_err(|error| RunnerError::Config(format!("mcp_servers.{name}: {error}")))?;
        }
        if let Some(workspace) = &self.workspace {
            workspace.check().map_err(RunnerError::Config)?;
        }
        if self.agents.backend == Backend::Hub
            && (self.agents.hub_state_dir.is_none() || self.bb.is_none())
        {
            return invalid("agents.backend hub needs agents.hub_state_dir and a bb block".into());
        }
        if self
            .agents
            .relay
            .as_deref()
            .is_some_and(|relay| !is_host_and_port(relay))
        {
            return invalid("agents.relay must be host:port".into());
        }
        if self
            .agents
            .target
            .as_deref()
            .is_some_and(|target| target.trim().is_empty())
        {
            return invalid("agents.target must not be empty".into());
        }
        if let Some(bb) = &self.bb {
            if !is_loopback(&bb.listen) {
                return invalid("bb.listen must be a loopback address".into());
            }
            if bb.address_env.is_empty() {
                return invalid("bb.address_env must name the SSH address variable".into());
            }
            if bb.monitor_interval_s == 0 {
                return invalid("bb.monitor_interval_s must be positive".into());
            }
            if !(1..=100).contains(&bb.worker_compaction.context_percent) {
                return invalid("bb.worker_compaction.context_percent must be 1-100".into());
            }
            if self.workspace.is_none()
                && let Some(problem) = self.lock_problem()
            {
                return invalid(problem);
            }
            if bb
                .thread_url
                .as_deref()
                .is_some_and(|url| !url.contains("{id}") || !crate::markup::is_link_url(url))
            {
                return invalid("bb.thread_url must be an http(s) URL with {id}".into());
            }
            if self
                .mcp_servers
                .get(AGENTS_SERVER)
                .is_some_and(|server| !server.builtin)
            {
                return invalid(format!(
                    "mcp_servers.{AGENTS_SERVER} is reserved for the built-in agent tools"
                ));
            }
        }
        if let Some(api) = &self.api {
            for channel in [&api.completions_channel, &api.sessions_channel] {
                if !self.channels.contains_key(channel) {
                    return invalid(format!("api: unknown channel {channel}"));
                }
            }
        }
        crate::watch::validate(self).map_err(RunnerError::Config)?;
        if let Some(hints) = &self.tool_hints {
            hints.check().map_err(RunnerError::Config)?;
            if !matches!(self.runner, RunnerConfig::CliRpc(_)) {
                return invalid("tool_hints works only with the cli-rpc runner".into());
            }
        }
        self.write_tools.check().map_err(RunnerError::Config)?;
        crate::tracks::validate(self).map_err(RunnerError::Config)?;
        crate::local_commands::validate(self).map_err(RunnerError::Config)?;
        crate::cli::check_args(self)?;
        self.check_arguments()?;
        crate::isolation::validate(self)
    }

    fn check_arguments(&self) -> Result<(), RunnerError> {
        if let Some(process) = self.process().filter(|_| !self.full_access()) {
            let mut strings: Vec<&str> = Vec::new();
            for group in self.interactive().into_iter().chain(
                self.mcp_servers
                    .values()
                    .filter_map(|server| server.login.as_ref()),
            ) {
                strings.extend(group.args.iter().flatten().map(String::as_str));
            }
            if let Some(login) = self.login() {
                strings.extend(login.args.iter().flatten().map(String::as_str));
            }
            for replacement in self
                .account_connectors
                .iter()
                .flat_map(|connectors| &connectors.replace_arg_groups)
            {
                strings.extend(replacement.to.iter().map(String::as_str));
            }
            let merges: Vec<String> = self
                .cli_config_files
                .iter()
                .map(|file| file.merge.to_string())
                .collect();
            strings.extend(merges.iter().map(String::as_str));
            strings.extend(
                self.channels
                    .values()
                    .flat_map(|channel| [&channel.model, &channel.reasoning])
                    .flatten()
                    .map(String::as_str),
            );
            match &self.runner {
                RunnerConfig::CliStream(runner) => {
                    let args = &runner.args;
                    for group in [
                        &args.base,
                        &args.new_session,
                        &args.resume_session,
                        &args.cold,
                        &args.warm,
                    ] {
                        strings.extend(group.iter().flatten().map(String::as_str));
                    }
                }
                RunnerConfig::CliRpc(runner) => {
                    strings.extend(runner.args.iter().flatten().map(String::as_str));
                    strings.extend(runner.mcp_server_args.iter().flatten().map(String::as_str));
                    let channel_params: Vec<_> = self
                        .channels
                        .values()
                        .map(|channel| &channel.turn_params)
                        .collect();
                    let params = serde_json::to_string(&runner.thread_params).unwrap_or_default()
                        + &serde_json::to_string(&runner.turn_params).unwrap_or_default()
                        + &serde_json::to_string(&channel_params).unwrap_or_default();
                    return check_forbidden(process, strings.into_iter().chain([params.as_str()]));
                }
                RunnerConfig::Fake => {}
            }
            return check_forbidden(process, strings.into_iter());
        }
        Ok(())
    }

    #[must_use]
    pub const fn login(&self) -> Option<&LoginConfig> {
        match &self.runner {
            RunnerConfig::Fake => None,
            RunnerConfig::CliStream(runner) => runner.login.as_ref(),
            RunnerConfig::CliRpc(runner) => runner.login.as_ref(),
        }
    }

    #[must_use]
    pub const fn interactive(&self) -> Option<&InteractiveConfig> {
        match &self.runner {
            RunnerConfig::Fake => None,
            RunnerConfig::CliStream(_) | RunnerConfig::CliRpc(_) => self.cli.as_ref(),
        }
    }

    #[must_use]
    pub const fn process(&self) -> Option<&ProcessConfig> {
        match &self.runner {
            RunnerConfig::Fake => None,
            RunnerConfig::CliStream(runner) => Some(&runner.process),
            RunnerConfig::CliRpc(runner) => Some(&runner.process),
        }
    }

    pub const fn process_mut(&mut self) -> Option<&mut ProcessConfig> {
        match &mut self.runner {
            RunnerConfig::Fake => None,
            RunnerConfig::CliStream(runner) => Some(&mut runner.process),
            RunnerConfig::CliRpc(runner) => Some(&mut runner.process),
        }
    }

    #[must_use]
    pub const fn full_access(&self) -> bool {
        match &self.runner {
            RunnerConfig::Fake => false,
            RunnerConfig::CliStream(runner) => runner.guarantees.full_access,
            RunnerConfig::CliRpc(runner) => runner.guarantees.full_access,
        }
    }

    pub const fn process_and_guarantees_mut(
        &mut self,
    ) -> Option<(&mut ProcessConfig, &mut Guarantees)> {
        match &mut self.runner {
            RunnerConfig::Fake => None,
            RunnerConfig::CliStream(runner) => Some((&mut runner.process, &mut runner.guarantees)),
            RunnerConfig::CliRpc(runner) => Some((&mut runner.process, &mut runner.guarantees)),
        }
    }
}

pub fn is_loopback(listen: &str) -> bool {
    listen
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|address| address.ip().is_loopback())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderValue<'a> {
    Literal(&'a str),
    Env(&'a str),
    BearerEnv(&'a str),
}

#[must_use]
pub fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_uppercase() || first == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn env_reference(value: &str) -> Option<&str> {
    value
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
        .filter(|name| is_env_name(name))
}

pub fn header_value(value: &str) -> Result<HeaderValue<'_>, String> {
    if let Some(name) = env_reference(value) {
        return Ok(HeaderValue::Env(name));
    }
    if let Some(name) = value.strip_prefix("Bearer ").and_then(env_reference) {
        return Ok(HeaderValue::BearerEnv(name));
    }
    if value.contains('$') {
        return Err("a header value is a literal, ${NAME} or Bearer ${NAME}".into());
    }
    if value.chars().any(char::is_control) {
        return Err("a header value must not contain control characters".into());
    }
    Ok(HeaderValue::Literal(value))
}

fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn check_url(url: &str, schemes: &[&str]) -> Result<(), String> {
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("expected an absolute URL".into());
    };
    if !schemes.contains(&scheme) {
        return Err(format!("URL scheme must be one of {}", schemes.join(", ")));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() && scheme != "file" {
        return Err("URL has no host".into());
    }
    if authority.contains('@') {
        return Err("credentials must not be part of the URL".into());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("URL must not contain whitespace".into());
    }
    Ok(())
}

impl McpServer {
    pub fn check(&self) -> Result<(), String> {
        check_url(&self.url, &["http", "https"])?;
        if let Some(name) = &self.token_env
            && !is_env_name(name)
        {
            return Err(format!("token_env {name:?} is not a variable name"));
        }
        for (name, value) in &self.headers {
            if !is_header_name(name) {
                return Err(format!("header name {name:?} is invalid"));
            }
            header_value(value).map_err(|error| format!("header {name}: {error}"))?;
            if name.eq_ignore_ascii_case("authorization") && self.token_env.is_some() {
                return Err("token_env and an Authorization header are exclusive".into());
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn referenced_env(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.token_env.iter().map(String::as_str).collect();
        for value in self.headers.values() {
            if let Ok(HeaderValue::Env(name) | HeaderValue::BearerEnv(name)) = header_value(value) {
                names.push(name);
            }
        }
        names
    }

    #[must_use]
    pub fn bearer_env(&self) -> Option<&str> {
        self.token_env.as_deref().or_else(|| {
            self.headers.iter().find_map(|(name, value)| {
                match (
                    name.eq_ignore_ascii_case("authorization"),
                    header_value(value),
                ) {
                    (true, Ok(HeaderValue::BearerEnv(env))) => Some(env),
                    _ => None,
                }
            })
        })
    }

    #[must_use]
    pub fn env_headers(&self) -> BTreeMap<&str, &str> {
        self.headers
            .iter()
            .filter_map(|(name, value)| match header_value(value) {
                Ok(HeaderValue::Env(env)) => Some((name.as_str(), env)),
                _ => None,
            })
            .collect()
    }

    #[must_use]
    pub fn literal_headers(&self) -> BTreeMap<&str, &str> {
        self.headers
            .iter()
            .filter_map(|(name, value)| match header_value(value) {
                Ok(HeaderValue::Literal(literal)) => Some((name.as_str(), literal)),
                _ => None,
            })
            .collect()
    }

    pub fn check_rpc_args(&self, args: &[Vec<String>]) -> Result<(), String> {
        let rendered = args.iter().flatten().any(|arg| arg.contains("{token_env}"));
        let has = |placeholder: &str| args.iter().flatten().any(|arg| arg.contains(placeholder));
        for (name, value) in &self.headers {
            let authorization = name.eq_ignore_ascii_case("authorization");
            match header_value(value)? {
                HeaderValue::BearerEnv(_) if !authorization => {
                    return Err(format!(
                        "header {name}: this runner supports Bearer ${{NAME}} only in Authorization"
                    ));
                }
                HeaderValue::BearerEnv(_) if !rendered => {
                    return Err("mcp_server_args must render {token_env}".into());
                }
                HeaderValue::Env(_) if !has("{env_http_headers}") => {
                    return Err("mcp_server_args must render {env_http_headers}".into());
                }
                HeaderValue::Literal(_) if !has("{http_headers}") => {
                    return Err("mcp_server_args must render {http_headers}".into());
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl WorkspaceConfig {
    pub fn check(&self) -> Result<(), String> {
        if !is_env_name(&self.url_env) {
            return Err("workspace.url_env must name a variable".into());
        }
        if let Some(token) = &self.token_env
            && !is_env_name(token)
        {
            return Err("workspace.token_env must name a variable".into());
        }
        if let Some(name) = &self.branch_env
            && !is_env_name(name)
        {
            return Err("workspace.branch_env must name a variable".into());
        }
        check_branch("workspace.branch", &self.branch)?;
        self.resolved_branch()?;
        if self.overlay.is_absolute()
            || self
                .overlay
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err("workspace.overlay must be a relative path inside the workspace".into());
        }
        if self.refresh_interval_s < 30 || self.max_age_s == 0 || self.git_timeout_s == 0 {
            return Err(
                "workspace.refresh_interval_s must be at least 30, max_age_s and git_timeout_s positive"
                    .into(),
            );
        }
        if self.username.is_empty() || self.username.chars().any(char::is_control) {
            return Err("workspace.username is invalid".into());
        }
        Ok(())
    }
}

impl WorkspaceConfig {
    pub fn resolved_branch(&self) -> Result<String, String> {
        self.resolve_branch(|name| std::env::var(name).ok())
    }

    pub fn resolve_branch(
        &self,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<String, String> {
        let from_env = self
            .branch_env
            .as_deref()
            .and_then(|name| lookup(name).map(|value| (name, value)))
            .map(|(name, value)| (name, value.trim().to_owned()))
            .filter(|(_, value)| !value.is_empty());
        match from_env {
            Some((name, value)) => {
                check_branch(name, &value)?;
                Ok(value)
            }
            None => Ok(self.branch.clone()),
        }
    }
}

fn check_branch(source: &str, branch: &str) -> Result<(), String> {
    let branch_ok = !branch.is_empty()
        && !branch.starts_with(['-', '/'])
        && !branch.contains("..")
        && branch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
    if branch_ok {
        Ok(())
    } else {
        Err(format!("{source} {branch:?} is invalid"))
    }
}

#[must_use]
pub fn workspace_dir(state_dir: &Path) -> PathBuf {
    state_dir.join(WORKSPACE_DIR)
}

fn check_forbidden<'a>(
    process: &ProcessConfig,
    strings: impl Iterator<Item = &'a str>,
) -> Result<(), RunnerError> {
    if process.forbidden_arg_patterns.is_empty() {
        return Err(RunnerError::Config(
            "forbidden_arg_patterns must not be empty".into(),
        ));
    }
    for value in strings {
        let lower = value.to_lowercase();
        if let Some(pattern) = process
            .forbidden_arg_patterns
            .iter()
            .find(|pattern| lower.contains(&pattern.to_lowercase()))
        {
            return Err(RunnerError::Config(format!(
                "argument {value:?} matches forbidden pattern {pattern:?}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "
instance: work
state_dir: state
persona_file: persona.md
channels:
  chat: {}
runner:
  kind: fake
";

    #[test]
    fn relative_paths_resolve_against_the_config_directory() {
        let config = InstanceConfig::parse(MINIMAL, Path::new("/etc/agent")).unwrap();
        assert_eq!(config.state_dir, Path::new("/etc/agent/state"));
        assert_eq!(config.persona_file, Path::new("/etc/agent/persona.md"));
    }

    fn workspace(text: &str) -> WorkspaceConfig {
        serde_saphyr::from_str(text).unwrap()
    }

    #[test]
    fn workspace_branch_comes_from_the_named_variable() {
        let config = workspace("url_env: WS_URL\nbranch_env: WS_BRANCH\n");
        let branch =
            config.resolve_branch(|name| (name == "WS_BRANCH").then(|| " feature/x \n".into()));
        assert_eq!(branch.unwrap(), "feature/x");
    }

    #[test]
    fn workspace_branch_falls_back_when_the_variable_is_unset_or_blank() {
        let config = workspace("url_env: WS_URL\nbranch: release\nbranch_env: WS_BRANCH\n");
        assert_eq!(config.resolve_branch(|_| None).unwrap(), "release");
        assert_eq!(
            config.resolve_branch(|_| Some("  ".into())).unwrap(),
            "release"
        );
        let default = workspace("url_env: WS_URL\nbranch_env: WS_BRANCH\n");
        assert_eq!(default.resolve_branch(|_| None).unwrap(), "main");
    }

    #[test]
    fn workspace_branch_from_the_variable_is_validated() {
        let config = workspace("url_env: WS_URL\nbranch_env: WS_BRANCH\n");
        for bad in ["-x", "/x", "a..b", "a b", "a;b"] {
            let error = config.resolve_branch(|_| Some(bad.into())).unwrap_err();
            assert!(error.contains("WS_BRANCH"), "{error}");
        }
    }

    #[test]
    fn workspace_branch_env_must_name_a_variable() {
        let error = workspace("url_env: WS_URL\nbranch_env: \"not a var\"\n")
            .check()
            .unwrap_err();
        assert!(error.contains("branch_env"), "{error}");
        let error = workspace("url_env: WS_URL\nbranch: a..b\n")
            .check()
            .unwrap_err();
        assert!(error.contains("workspace.branch"), "{error}");
    }

    #[test]
    fn rejects_invalid_instance_names() {
        let text = MINIMAL.replace("instance: work", "instance: Work_1");
        assert!(InstanceConfig::parse(&text, Path::new("/")).is_err());
    }

    #[test]
    fn rejects_permission_skipping_arguments() {
        let text = "
instance: work
state_dir: state
persona_file: persona.md
channels:
  chat: {}
runner:
  kind: cli-stream
  process:
    program: agent-cli
  args:
    base: [[\"--Dangerously-Skip-Everything\"]]
  guarantees: { config_dir_env: CFG }
";
        let error = InstanceConfig::parse(text, Path::new("/")).unwrap_err();
        assert!(error.to_string().contains("forbidden"), "{error}");
    }

    #[test]
    fn rejects_permission_bypass_in_rpc_params() {
        let text = "
instance: home
state_dir: state
persona_file: persona.md
channels:
  chat: {}
runner:
  kind: cli-rpc
  process:
    program: agent-cli
  thread_params:
    sandbox: bypass-everything
  guarantees: { config_dir_env: CFG }
";
        assert!(InstanceConfig::parse(text, Path::new("/")).is_err());
    }

    #[test]
    fn rejects_unknown_toolsets_and_servers() {
        let text = MINIMAL.replace("chat: {}", "chat: { toolsets: [music] }");
        assert!(InstanceConfig::parse(&text, Path::new("/")).is_err());
        let text = MINIMAL.replace("chat: {}", "chat: { mcp_servers: [home] }");
        assert!(InstanceConfig::parse(&text, Path::new("/")).is_err());
    }
}
