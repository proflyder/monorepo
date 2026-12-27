use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::{BbDefaults, InstanceConfig, McpServer, RunnerConfig};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    #[serde(default)]
    pub persona_file: Option<PathBuf>,
    #[serde(default)]
    pub context_files: Vec<PathBuf>,
    #[serde(default)]
    pub mcp_servers: BTreeMap<String, McpServer>,
    #[serde(default)]
    pub toolsets: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub channels: BTreeMap<String, OverlayChannel>,
    #[serde(default)]
    pub skills: OverlaySkills,
    #[serde(default)]
    pub egress_hosts: Vec<String>,
    #[serde(default)]
    pub bb: Option<BbDefaults>,
    #[serde(default)]
    pub agents: OverlayAgents,
    #[serde(default)]
    pub watches: Vec<crate::watch::WatchConfig>,
    #[serde(default)]
    pub write_tools: crate::writes::WriteTools,
    #[serde(default)]
    pub tracks: Option<crate::tracks::OverlayTracks>,
    #[serde(skip)]
    pub ignored_fields: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayAgents {
    #[serde(default)]
    pub target: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayChannel {
    #[serde(default)]
    pub prompt_file: Option<PathBuf>,
    #[serde(default)]
    pub toolsets: Vec<String>,
    #[serde(default)]
    pub allow_tools: Vec<String>,
    #[serde(default)]
    pub deny_tools: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlaySkills {
    #[serde(default)]
    pub dir: Option<PathBuf>,
    #[serde(default)]
    pub enabled: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayState {
    Disabled,
    Absent,
    Applied,
    Invalid(String),
}

impl OverlayState {
    #[must_use]
    pub fn status(&self) -> Value {
        match self {
            Self::Disabled => json!({ "state": "disabled" }),
            Self::Absent => json!({ "state": "absent" }),
            Self::Applied => json!({ "state": "applied" }),
            Self::Invalid(error) => json!({ "state": "invalid", "error": error }),
        }
    }
}

pub struct Outcome {
    pub config: InstanceConfig,
    pub state: OverlayState,
    pub fingerprint: u64,
}

pub fn read(root: &Path, relative: &Path) -> Result<Option<(Overlay, String)>, String> {
    let path = inside(root, relative)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", relative.display())),
    };
    let invalid = |error: String| format!("{}: {error}", relative.display());
    let tree: Value = serde_saphyr::from_str(&text).map_err(|error| invalid(error.to_string()))?;
    let parsed =
        crate::lenient::parse_where::<Overlay>(tree, tolerated_in_overlay).map_err(invalid)?;
    let mut overlay = parsed.value;
    overlay.ignored_fields = parsed.ignored;
    Ok(Some((overlay, text)))
}

fn tolerated_in_overlay(parent: &[String]) -> bool {
    match parent.first().map(String::as_str) {
        Some("watches") => parent.len() >= 2,
        Some("write_tools" | "tracks") => true,
        _ => false,
    }
}

pub fn inside(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!(
            "{} must be a relative path inside the workspace",
            relative.display()
        ));
    }
    let path = root.join(relative);
    if let (Ok(real_root), Ok(real)) = (root.canonicalize(), path.canonicalize())
        && !real.starts_with(&real_root)
    {
        return Err(format!("{} leaves the workspace", relative.display()));
    }
    Ok(path)
}

fn existing_file(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    let path = inside(root, relative)?;
    if !path.is_file() {
        return Err(format!(
            "{} is not a file in the workspace",
            relative.display()
        ));
    }
    Ok(path)
}

fn check_host(host: &str) -> Result<(), String> {
    let bare = host.strip_prefix("*.").unwrap_or(host);
    let valid = !bare.is_empty()
        && bare.contains('.')
        && bare.split('.').all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    if valid {
        Ok(())
    } else {
        Err(format!("egress host {host:?} is not a host name"))
    }
}

pub fn merge(
    base: &InstanceConfig,
    root: &Path,
    overlay: &Overlay,
) -> Result<InstanceConfig, String> {
    let mut config = base.clone();
    let mut referenced = Vec::new();
    if let Some(persona) = &overlay.persona_file {
        referenced.push(existing_file(root, persona)?);
    }
    for context in &overlay.context_files {
        referenced.push(existing_file(root, context)?);
    }
    config.context_files.extend(referenced);
    for (name, server) in &overlay.mcp_servers {
        if config.mcp_servers.contains_key(name) {
            return Err(format!(
                "mcp_servers.{name} is already defined by the instance"
            ));
        }
        server
            .check()
            .map_err(|error| format!("mcp_servers.{name}: {error}"))?;
        let secrets = config.process().map(|process| &process.secret_env.0);
        for env in server.referenced_env() {
            if !secrets.is_some_and(|secrets| secrets.contains_key(env)) {
                return Err(format!(
                    "mcp_servers.{name} references {env}, which the instance secret does not provide"
                ));
            }
        }
        config.mcp_servers.insert(name.clone(), server.clone());
    }
    for (name, patterns) in &overlay.toolsets {
        if config.toolsets.contains_key(name) {
            return Err(format!(
                "toolsets.{name} is already defined by the instance"
            ));
        }
        config.toolsets.insert(name.clone(), patterns.clone());
    }
    if let Some(dir) = &overlay.skills.dir {
        if config.skills.dir.is_some() {
            return Err("skills.dir is already set by the instance".into());
        }
        let path = inside(root, dir)?;
        if !path.is_dir() {
            return Err(format!("skills.dir {} is not a directory", dir.display()));
        }
        config.skills.dir = Some(path);
    }
    config
        .skills
        .enabled
        .extend(overlay.skills.enabled.iter().cloned());
    for (name, extra) in &overlay.channels {
        let Some(channel) = config.channels.get_mut(name) else {
            return Err(format!("channels.{name} is not a channel of the instance"));
        };
        if let Some(prompt) = &extra.prompt_file {
            channel
                .extra_prompt_files
                .push(existing_file(root, prompt)?);
        }
        channel.toolsets.extend(extra.toolsets.iter().cloned());
        channel
            .allow_tools
            .extend(extra.allow_tools.iter().cloned());
        channel.deny_tools.extend(extra.deny_tools.iter().cloned());
        if let Some(servers) = &mut channel.mcp_servers {
            servers.extend(extra.mcp_servers.iter().cloned());
        } else if !extra.mcp_servers.is_empty() {
            for server in &extra.mcp_servers {
                if !config.mcp_servers.contains_key(server) {
                    return Err(format!("channels.{name}: unknown MCP server {server}"));
                }
            }
        }
        if let Some(skills) = &mut channel.skills {
            skills.extend(extra.skills.iter().cloned());
        } else if !extra.skills.is_empty() {
            channel.skills = Some(extra.skills.clone());
        }
    }
    if !overlay.egress_hosts.is_empty() {
        let Some(egress) = &mut config.egress else {
            return Err("egress_hosts needs an egress block in the instance".into());
        };
        for host in &overlay.egress_hosts {
            check_host(host)?;
            if !egress.allow_hosts.contains(host) {
                egress.allow_hosts.push(host.clone());
            }
        }
    }
    if let Some(defaults) = &overlay.bb {
        let Some(bb) = &mut config.bb else {
            return Err("bb needs a bb block in the instance".into());
        };
        let merged = &mut bb.defaults;
        for (target, value) in [
            (&mut merged.project, &defaults.project),
            (&mut merged.provider, &defaults.provider),
            (&mut merged.model, &defaults.model),
            (&mut merged.reasoning_level, &defaults.reasoning_level),
            (&mut merged.machine, &defaults.machine),
        ] {
            if value.is_some() {
                target.clone_from(value);
            }
        }
    }
    if overlay.agents.target.is_some() {
        config.agents.target.clone_from(&overlay.agents.target);
    }
    config.watches.extend(overlay.watches.iter().cloned());
    config.write_tools.merge(&overlay.write_tools);
    if let Some(extra) = &overlay.tracks {
        let Some(tracks) = &mut config.tracks else {
            return Err("tracks needs a tracks block in the instance".into());
        };
        tracks.merge(extra);
    }
    for field in &overlay.ignored_fields {
        eprintln!(
            "{}",
            json!({ "event": "overlay_field_ignored", "field": field })
        );
        config.ignored_fields.push(format!("overlay.{field}"));
    }
    crate::watch::install_channels(&mut config)?;
    crate::tracks::install_channels(&mut config)?;
    config.validate().map_err(|error| error.to_string())?;
    if let Some(problem) = config.lock_problem() {
        return Err(problem);
    }
    Ok(config)
}

pub fn use_workspace_dir(config: &mut InstanceConfig, root: &Path) {
    let process = match &mut config.runner {
        RunnerConfig::Fake => return,
        RunnerConfig::CliStream(runner) => &mut runner.process,
        RunnerConfig::CliRpc(runner) => &mut runner.process,
    };
    if process.working_dir.is_none() {
        process.working_dir = Some(root.to_path_buf());
    }
}

#[must_use]
pub fn fingerprint(root: &Path, relative: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    let Ok(Some((overlay, text))) = read(root, relative) else {
        if let Ok(path) = inside(root, relative) {
            std::fs::read(path).ok().hash(&mut hasher);
        }
        return hasher.finish();
    };
    text.hash(&mut hasher);
    let files = overlay
        .persona_file
        .iter()
        .chain(&overlay.context_files)
        .chain(
            overlay
                .channels
                .values()
                .filter_map(|channel| channel.prompt_file.as_ref()),
        );
    for file in files {
        file.hash(&mut hasher);
        inside(root, file)
            .ok()
            .and_then(|path| std::fs::read(path).ok())
            .hash(&mut hasher);
    }
    hasher.finish()
}

#[must_use]
pub fn apply(base: &InstanceConfig, root: Option<&Path>, relative: &Path) -> Outcome {
    let Some(root) = root else {
        return Outcome {
            config: base.clone(),
            state: OverlayState::Disabled,
            fingerprint: 0,
        };
    };
    let mut base = base.clone();
    use_workspace_dir(&mut base, root);
    let fingerprint = fingerprint(root, relative);
    let merged = read(root, relative).and_then(|overlay| match overlay {
        None => Ok(None),
        Some((overlay, _)) => merge(&base, root, &overlay).map(Some),
    });
    let (config, state) = match merged {
        Ok(Some(config)) => (config, OverlayState::Applied),
        Ok(None) => (base, OverlayState::Absent),
        Err(error) => (base, OverlayState::Invalid(error)),
    };
    Outcome {
        config,
        state,
        fingerprint,
    }
}
