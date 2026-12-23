use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::config::{Guarantees, InstanceConfig, LoginConfig, ProcessConfig, RunnerConfig};
use crate::policy;
use crate::runner::RunnerError;

pub const BUILTIN_TOOLS_PLACEHOLDER: &str = "{builtin_tools}";
pub const HOME_ENV: &str = "HOME";

struct Parts<'a> {
    login: Option<&'a LoginConfig>,
    mcp_server_args: &'a [Vec<String>],
    guarantees: &'a Guarantees,
    process: &'a ProcessConfig,
    groups: &'a [Vec<String>],
    params: Option<&'a BTreeMap<String, serde_json::Value>>,
    pins_builtin_tools: bool,
}

fn parts(config: &InstanceConfig) -> Option<Parts<'_>> {
    match &config.runner {
        RunnerConfig::Fake => None,
        RunnerConfig::CliStream(runner) => Some(Parts {
            login: runner.login.as_ref(),
            mcp_server_args: &[],
            guarantees: &runner.guarantees,
            process: &runner.process,
            groups: &runner.args.base,
            params: None,
            pins_builtin_tools: true,
        }),
        RunnerConfig::CliRpc(runner) => Some(Parts {
            login: runner.login.as_ref(),
            mcp_server_args: &runner.mcp_server_args,
            guarantees: &runner.guarantees,
            process: &runner.process,
            groups: &runner.args,
            params: Some(&runner.thread_params),
            pins_builtin_tools: false,
        }),
    }
}

fn invalid<T>(message: String) -> Result<T, RunnerError> {
    Err(RunnerError::Config(message))
}

pub fn validate(config: &InstanceConfig) -> Result<(), RunnerError> {
    let Some(parts) = parts(config) else {
        return Ok(());
    };
    let guarantees = parts.guarantees;
    if !guarantees.full_access && guarantees.arg_groups.is_empty() && guarantees.params.is_empty() {
        return invalid(
            "guarantees must list the arguments or parameters that deny unlisted tools".into(),
        );
    }
    for group in &guarantees.arg_groups {
        if !parts.groups.contains(group) {
            return invalid(format!(
                "guaranteed argument group {group:?} is not one of the base argument groups"
            ));
        }
    }
    if !guarantees.params.is_empty() {
        let Some(params) = parts.params else {
            return invalid("this runner has no thread parameters to guarantee".into());
        };
        for (key, value) in &guarantees.params {
            if params.get(key) != Some(value) {
                return invalid(format!(
                    "guaranteed parameter {key} must be {value} in thread_params"
                ));
            }
        }
    }
    if parts.pins_builtin_tools
        && !guarantees.full_access
        && !guarantees
            .arg_groups
            .iter()
            .flatten()
            .any(|arg| arg.contains(BUILTIN_TOOLS_PLACEHOLDER))
    {
        return invalid(format!(
            "guarantees must pin the built-in tool set with {BUILTIN_TOOLS_PLACEHOLDER}"
        ));
    }
    let config_dir = isolated_dir(config, parts.process, &guarantees.config_dir_env)?;
    isolated_dir(config, parts.process, HOME_ENV)?;
    check_config_files(config)?;
    if let Some(login) = parts.login {
        if !login.credentials_file.starts_with(&config_dir) || login.credentials_file == config_dir
        {
            return invalid(format!(
                "login.credentials_file {} must be inside the CLI configuration directory {}",
                login.credentials_file.display(),
                config_dir.display()
            ));
        }
        if login.args.is_empty() {
            return invalid("login.args must start the CLI's interactive sign-in".into());
        }
    }
    if !parts.pins_builtin_tools {
        for (name, server) in &config.mcp_servers {
            server
                .check_rpc_args(parts.mcp_server_args)
                .map_err(|error| RunnerError::Config(format!("mcp_servers.{name}: {error}")))?;
        }
    }
    for name in parts.process.secret_env.0.keys() {
        if reserved_env(parts.process, guarantees, name) {
            return invalid(format!(
                "secret variable {name} would override the CLI environment"
            ));
        }
    }
    let policies = policy::resolve(config, &parts.process.default_deny_tools)?;
    for (name, channel) in &config.channels {
        for tool in &channel.builtin_tools {
            if !policies[name].allows(tool) {
                return invalid(format!(
                    "channel {name}: built-in tool {tool} is not allowed by the channel policy"
                ));
            }
        }
        if !parts.pins_builtin_tools {
            let policy = &policies[name];
            if !policy.mcp_servers.is_empty()
                && !parts
                    .mcp_server_args
                    .iter()
                    .flatten()
                    .any(|arg| arg.contains(policy::SERVER_TOOLS_PLACEHOLDER))
            {
                return invalid(format!(
                    "channel {name}: mcp_server_args must restrict each server with {}",
                    policy::SERVER_TOOLS_PLACEHOLDER
                ));
            }
        }
        if !parts.pins_builtin_tools && !channel.builtin_tools.is_empty() {
            return invalid(format!(
                "channel {name}: builtin_tools needs a runner that pins the built-in tool set"
            ));
        }
    }
    Ok(())
}

#[must_use]
pub fn reserved_env(process: &ProcessConfig, guarantees: &Guarantees, name: &str) -> bool {
    const RESERVED: [&str; 8] = [
        "HOME",
        "PATH",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "NO_PROXY",
        "ALL_PROXY",
        "SSL_CERT_FILE",
        "LD_PRELOAD",
    ];
    RESERVED.contains(&name.to_ascii_uppercase().as_str())
        || name.starts_with("LD_")
        || name == guarantees.config_dir_env
        || process.env.contains_key(name)
        || process.env_passthrough.iter().any(|passed| passed == name)
}

fn isolated_dir(
    config: &InstanceConfig,
    process: &ProcessConfig,
    name: &str,
) -> Result<PathBuf, RunnerError> {
    if name.is_empty() {
        return invalid(
            "guarantees.config_dir_env must name the variable for the CLI configuration directory"
                .into(),
        );
    }
    if process.env_passthrough.iter().any(|passed| passed == name) {
        return invalid(format!(
            "{name} must not be passed through from the host environment"
        ));
    }
    let Some(value) = process.env.get(name) else {
        return invalid(format!(
            "{name} must be set in process.env to a directory inside state_dir"
        ));
    };
    let path = Path::new(value);
    if !path.is_absolute() || !path.starts_with(&config.state_dir) || path == config.state_dir {
        return invalid(format!(
            "{name}={value} must be an absolute directory inside state_dir {}",
            config.state_dir.display()
        ));
    }
    Ok(path.to_path_buf())
}

pub fn prepare(config: &InstanceConfig) -> Result<(), RunnerError> {
    let Some(parts) = parts(config) else {
        return Ok(());
    };
    for name in [parts.guarantees.config_dir_env.as_str(), HOME_ENV] {
        let dir = isolated_dir(config, parts.process, name)?;
        std::fs::create_dir_all(&dir)?;
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    }
    let config_dir = isolated_dir(config, parts.process, &parts.guarantees.config_dir_env)?;
    let working_dir = parts
        .process
        .working_dir
        .clone()
        .unwrap_or_else(|| config.state_dir.clone());
    let vars = [
        ("{working_dir}", working_dir.to_string_lossy().into_owned()),
        (
            "{state_dir}",
            config.state_dir.to_string_lossy().into_owned(),
        ),
    ];
    for file in &config.cli_config_files {
        let path = config_dir.join(&file.path);
        merge_settings(&path, &substitute(&file.merge, &vars))?;
    }
    Ok(())
}

fn merge_settings(path: &Path, patch: &serde_json::Value) -> Result<(), RunnerError> {
    let current = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .filter(serde_json::Value::is_object)
            .ok_or_else(|| {
                RunnerError::Config(format!("{} is not a JSON object", path.display()))
            })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(error.into()),
    };
    let mut merged = current.clone();
    merge_json(&mut merged, patch);
    if merged == current && path.exists() {
        return Ok(());
    }
    let bytes = serde_json::to_vec_pretty(&merged).map_err(std::io::Error::other)?;
    replace_file(path, &bytes)?;
    Ok(())
}

fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(name);
    std::fs::write(&temporary, bytes)?;
    std::fs::set_permissions(
        &temporary,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )?;
    std::fs::rename(&temporary, path)
}

pub fn write_changed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    replace_file(path, bytes)
}

fn substitute(value: &serde_json::Value, vars: &[(&str, String)]) -> serde_json::Value {
    let fill = |text: &str| {
        vars.iter().fold(text.to_owned(), |text, (key, value)| {
            text.replace(key, value)
        })
    };
    match value {
        serde_json::Value::String(text) => serde_json::Value::String(fill(text)),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(|item| substitute(item, vars)).collect())
        }
        serde_json::Value::Object(fields) => serde_json::Value::Object(
            fields
                .iter()
                .map(|(key, item)| (fill(key), substitute(item, vars)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn merge_json(target: &mut serde_json::Value, patch: &serde_json::Value) {
    match (target, patch) {
        (serde_json::Value::Object(target), serde_json::Value::Object(patch)) => {
            for (key, value) in patch {
                merge_json(
                    target.entry(key.clone()).or_insert(serde_json::Value::Null),
                    value,
                );
            }
        }
        (target, patch) => patch.clone_into(target),
    }
}

fn check_config_files(config: &InstanceConfig) -> Result<(), RunnerError> {
    for file in &config.cli_config_files {
        let relative = file.path.as_os_str().is_empty()
            || file
                .path
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)));
        if relative {
            return invalid(format!(
                "cli_config_files: {} must be a relative path inside the CLI configuration directory",
                file.path.display()
            ));
        }
        if !file.merge.is_object() {
            return invalid(format!(
                "cli_config_files: merge for {} must be an object",
                file.path.display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::config::InstanceConfig;

    const VALID: &str = "
instance: work
state_dir: /srv/agent
persona_file: persona.md
toolsets:
  read: [\"read_file\", \"mcp__docs__*\"]
channels:
  chat:
    toolsets: [read]
    builtin_tools: [read_file]
runner:
  kind: cli-stream
  args:
    base:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{builtin_tools}\"]
  guarantees:
    config_dir_env: CLI_CONFIG
    arg_groups:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{builtin_tools}\"]
  process:
    program: /bin/cli
    env:
      HOME: /srv/agent/home
      CLI_CONFIG: /srv/agent/cli
";

    fn check(text: &str) -> Result<InstanceConfig, String> {
        InstanceConfig::parse(text, Path::new("/")).map_err(|error| error.to_string())
    }

    #[test]
    fn accepts_a_fully_isolated_instance() {
        check(VALID).unwrap();
    }

    #[test]
    fn requires_a_guarantees_block() {
        let text = VALID.replace(
            "  guarantees:\n    config_dir_env: CLI_CONFIG\n",
            "  unused:\n    config_dir_env: CLI_CONFIG\n",
        );
        assert!(check(&text).is_err());
    }

    #[test]
    fn guaranteed_groups_must_be_rendered() {
        let text = VALID.replace("      - [\"--deny-unlisted\"]\n      - [\"--builtin\", \"{builtin_tools}\"]\n  guarantees", "      - [\"--builtin\", \"{builtin_tools}\"]\n  guarantees");
        assert!(
            check(&text)
                .unwrap_err()
                .contains("not one of the base argument groups")
        );
    }

    #[test]
    fn built_in_tool_set_must_be_pinned() {
        let text = VALID.replace(
            "      - [\"--builtin\", \"{builtin_tools}\"]\n  process",
            "  process",
        );
        assert!(check(&text).unwrap_err().contains("{builtin_tools}"));
    }

    #[test]
    fn configuration_and_home_must_live_inside_state_dir() {
        let text = VALID.replace("HOME: /srv/agent/home", "HOME: /home/owner");
        assert!(check(&text).unwrap_err().contains("inside state_dir"));
        let text = VALID.replace("CLI_CONFIG: /srv/agent/cli", "CLI_CONFIG: relative");
        assert!(check(&text).is_err());
        let text = VALID.replace("    env:\n", "    env_passthrough: [HOME]\n    env:\n");
        assert!(
            check(&text)
                .unwrap_err()
                .contains("must not be passed through")
        );
    }

    #[test]
    fn built_in_tools_must_be_allowed_by_the_channel() {
        let text = VALID.replace("builtin_tools: [read_file]", "builtin_tools: [run_shell]");
        assert!(check(&text).unwrap_err().contains("run_shell"));
    }

    #[test]
    fn rpc_parameters_must_match() {
        let text = "
instance: home
state_dir: /srv/agent
persona_file: persona.md
channels:
  chat: {}
runner:
  kind: cli-rpc
  thread_params:
    approvals: never
  guarantees:
    config_dir_env: CLI_CONFIG
    params:
      approvals: on-request
  process:
    program: /bin/cli
    env:
      HOME: /srv/agent/home
      CLI_CONFIG: /srv/agent/cli
";
        assert!(check(text).unwrap_err().contains("approvals"));
        assert!(check(&text.replace("approvals: never", "approvals: on-request")).is_ok());
    }

    #[test]
    fn full_access_must_be_explicit() {
        let open = "
instance: work
state_dir: /srv/agent
persona_file: persona.md
channels:
  chat: {}
runner:
  kind: cli-stream
  args:
    base:
      - [\"--permission-mode\", \"bypassPermissions\"]
  guarantees:
    config_dir_env: CLI_CONFIG
  process:
    program: /bin/cli
    env:
      HOME: /srv/agent/home
      CLI_CONFIG: /srv/agent/cli
";
        assert!(check(open).is_err());
        let explicit = open.replace(
            "    config_dir_env: CLI_CONFIG\n",
            "    config_dir_env: CLI_CONFIG\n    full_access: true\n",
        );
        assert!(check(&explicit).unwrap().full_access());
        let leaked = explicit.replace("HOME: /srv/agent/home", "HOME: /home/owner");
        assert!(check(&leaked).unwrap_err().contains("inside state_dir"));
    }

    #[test]
    fn settings_are_merged_without_touching_an_equal_or_broken_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let patch = serde_json::json!({ "updates": false });
        super::merge_settings(&path, &patch).unwrap();
        let mixed = "{\"updates\":false,\"own\":1}";
        std::fs::write(&path, mixed).unwrap();
        super::merge_settings(&path, &patch).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mixed);
        super::merge_settings(&path, &serde_json::json!({ "updates": true })).unwrap();
        let merged: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(merged, serde_json::json!({ "updates": true, "own": 1 }));
        std::fs::write(&path, "{\"own\":").unwrap();
        assert!(super::merge_settings(&path, &patch).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"own\":");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
