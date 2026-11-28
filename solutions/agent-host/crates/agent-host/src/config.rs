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
    pub bb_profile: Option<String>,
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
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skills {
    #[serde(default)]
    pub dir: Option<PathBuf>,
    #[serde(default)]
    pub enabled: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServer {
    pub url: String,
    #[serde(default)]
    pub token_env: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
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
    pub reply_budget_ms: Option<u64>,
    #[serde(default)]
    pub quote_context: bool,
    #[serde(default)]
    pub builtin_tools: Vec<String>,
    #[serde(default)]
    pub turn_params: BTreeMap<String, serde_json::Value>,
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
        Self::parse(&text, base)
    }

    pub fn parse(text: &str, base: &Path) -> Result<Self, RunnerError> {
        let mut config: Self =
            serde_saphyr::from_str(text).map_err(|error| RunnerError::Config(error.to_string()))?;
        config.resolve_paths(base);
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

    pub fn validate(&self) -> Result<(), RunnerError> {
        let invalid = |message: String| Err(RunnerError::Config(message));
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
            if channel.reply_budget_ms.is_some() && channel.process != ProcessMode::Warm {
                return invalid(format!(
                    "channel {name}: reply_budget_ms needs process: warm"
                ));
            }
        }
        if let Some(telegram) = &self.telegram
            && !self.channels.contains_key(&telegram.channel)
        {
            return invalid(format!("telegram: unknown channel {}", telegram.channel));
        }
        if let Some(egress) = &self.egress {
            let loopback = egress
                .listen
                .parse::<std::net::SocketAddr>()
                .is_ok_and(|address| address.ip().is_loopback());
            if !loopback {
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
        if let Some(api) = &self.api {
            for channel in [&api.completions_channel, &api.sessions_channel] {
                if !self.channels.contains_key(channel) {
                    return invalid(format!("api: unknown channel {channel}"));
                }
            }
        }
        self.check_arguments()?;
        crate::isolation::validate(self)
    }

    fn check_arguments(&self) -> Result<(), RunnerError> {
        if let Some(process) = self.process() {
            let mut strings: Vec<&str> = Vec::new();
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
    pub const fn process(&self) -> Option<&ProcessConfig> {
        match &self.runner {
            RunnerConfig::Fake => None,
            RunnerConfig::CliStream(runner) => Some(&runner.process),
            RunnerConfig::CliRpc(runner) => Some(&runner.process),
        }
    }

    pub fn channel(&self, name: &str) -> Result<&Channel, RunnerError> {
        self.channels
            .get(name)
            .ok_or_else(|| RunnerError::UnknownChannel(name.to_owned()))
    }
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
    fn reply_budget_requires_a_warm_process() {
        let text = MINIMAL.replace("chat: {}", "voice: { reply_budget_ms: 4000 }");
        assert!(InstanceConfig::parse(&text, Path::new("/")).is_err());
        let text = MINIMAL.replace(
            "chat: {}",
            "voice: { reply_budget_ms: 4000, process: warm }",
        );
        assert!(InstanceConfig::parse(&text, Path::new("/")).is_ok());
    }

    #[test]
    fn rejects_unknown_toolsets_and_servers() {
        let text = MINIMAL.replace("chat: {}", "chat: { toolsets: [music] }");
        assert!(InstanceConfig::parse(&text, Path::new("/")).is_err());
        let text = MINIMAL.replace("chat: {}", "chat: { mcp_servers: [home] }");
        assert!(InstanceConfig::parse(&text, Path::new("/")).is_err());
    }
}
