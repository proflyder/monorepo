use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::config::{InstanceConfig, RunnerConfig, workspace_dir};
use crate::process;
use crate::runner::RunnerError;

pub const DEFAULT_TERM: &str = "xterm-256color";
pub const PASSED_TERMINAL_ENV: [&str; 3] = ["TERM", "COLORTERM", "LANG"];

const STREAM_VARIABLES: [&str; 1] = ["mcp_config"];
const VARIABLES: [&str; 9] = [
    "instance",
    "channel",
    "state_dir",
    "model",
    "reasoning",
    "allowed_tools",
    "denied_tools",
    "builtin_tools",
    "system_prompt_file",
];

pub fn check_args(config: &InstanceConfig) -> Result<(), RunnerError> {
    let stream = matches!(config.runner, RunnerConfig::CliStream(_));
    let unknown = config
        .interactive()
        .into_iter()
        .flat_map(|interactive| interactive.args.iter().flatten())
        .flat_map(|arg| process::variables(arg))
        .find(|name| {
            !VARIABLES.contains(&name.as_str())
                && !(stream && STREAM_VARIABLES.contains(&name.as_str()))
        });
    unknown.map_or(Ok(()), |name| {
        Err(RunnerError::Config(format!(
            "cli.args: unknown variable {{{name}}}"
        )))
    })
}

pub fn channel(config: &InstanceConfig, requested: Option<&str>) -> Result<String, RunnerError> {
    let chosen = requested
        .map(str::to_owned)
        .or_else(|| config.api.as_ref().map(|api| api.sessions_channel.clone()))
        .or_else(|| config.channels.keys().next().cloned())
        .ok_or_else(|| RunnerError::Config("this instance has no channels".into()))?;
    if !config.channels.contains_key(&chosen) {
        return Err(RunnerError::UnknownChannel(chosen));
    }
    Ok(chosen)
}

#[must_use]
pub fn working_dir(config: &InstanceConfig) -> PathBuf {
    let workspace = workspace_dir(&config.state_dir);
    if config.workspace.is_some() && workspace.join(".git").exists() {
        return workspace;
    }
    config
        .process()
        .and_then(|process| process.working_dir.clone())
        .unwrap_or_else(|| config.state_dir.clone())
}

pub async fn command(
    config: &InstanceConfig,
    requested_channel: Option<&str>,
    term: Option<&str>,
) -> Result<tokio::process::Command, RunnerError> {
    let Some(process_config) = config.process() else {
        return Err(RunnerError::Config("this instance runs no CLI".into()));
    };
    crate::isolation::prepare(config)?;
    let channel = channel(config, requested_channel)?;
    let policies = crate::policy::resolve(config, &process_config.default_deny_tools)?;
    let policy = &policies[&channel];
    let mut vars: BTreeMap<&str, String> = BTreeMap::new();
    vars.insert("instance", config.instance.clone());
    vars.insert("channel", channel.clone());
    vars.insert("state_dir", config.state_dir.to_string_lossy().into_owned());
    if let Some(selected) = config.channels.get(&channel) {
        selected.insert_model_vars(process_config.model.as_ref(), &mut vars);
    }
    if matches!(config.runner, RunnerConfig::CliStream(_)) {
        let dir = config.state_dir.join("mcp");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("cli-{channel}.json"));
        crate::cli_stream::write_mcp_config(&path, &config.mcp_servers, policy)?;
        vars.insert("mcp_config", path.to_string_lossy().into_owned());
    }
    vars.insert("allowed_tools", policy.allow.join(","));
    vars.insert("denied_tools", policy.deny.join(","));
    if let Some(selected) = config.channels.get(&channel) {
        vars.insert("builtin_tools", selected.builtin_tools.join(","));
    }
    let prompts = crate::cli_stream::prepare_prompts(config)?;
    vars.insert(
        "system_prompt_file",
        prompts[&channel].to_string_lossy().into_owned(),
    );
    let groups = config
        .interactive()
        .map(|interactive| interactive.args.clone())
        .unwrap_or_default();
    let mut args = process::expand(&groups, &vars);
    if let RunnerConfig::CliRpc(runner) = &config.runner {
        args.extend(
            crate::cli_rpc::interactive_server_args(config, runner, &channel, policy).await?,
        );
    }
    let dir = working_dir(config);
    let mut command = process::interactive_command(process_config, &args, &dir);
    command.current_dir(&dir);
    for name in PASSED_TERMINAL_ENV {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    match term.filter(|value| !value.is_empty()) {
        Some(value) => {
            command.env("TERM", value);
        }
        None if std::env::var_os("TERM").is_none() => {
            command.env("TERM", DEFAULT_TERM);
        }
        None => {}
    }
    Ok(command)
}
