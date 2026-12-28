use crate::config::InstanceConfig;
use crate::{agents, runtime, tracks, watch};

#[derive(Clone, Default)]
pub struct BuiltinTokens {
    pub agents: Option<String>,
    pub tracks: Option<String>,
    pub watches: Option<String>,
}

pub struct Base {
    pub config: InstanceConfig,
    pub tokens: BuiltinTokens,
    pub skipped_secrets: Vec<String>,
}

pub fn load_secrets(config: &mut InstanceConfig) -> Result<Vec<String>, String> {
    let Some(dir) = config.mcp_env_dir.clone() else {
        return Ok(Vec::new());
    };
    let files = runtime::read_secret_dir(&dir)
        .map_err(|error| format!("mcp_env_dir {}: {error}", dir.display()))?;
    Ok(runtime::add_secret_env(config, files))
}

fn token(wanted: bool, known: Option<String>) -> Option<String> {
    wanted.then(|| known.unwrap_or_else(agents::new_token))
}

impl Base {
    pub fn load(mut config: InstanceConfig, known: BuiltinTokens) -> Result<Self, String> {
        let skipped_secrets = load_secrets(&mut config)?;
        let agent_tools = token(config.agents.is_some(), known.agents);
        if let Some(token) = &agent_tools {
            agents::register(&mut config, token);
        }
        let tracks = token(config.tracks.is_some(), known.tracks);
        if let Some(token) = &tracks {
            tracks::register(&mut config, token);
        }
        let watches = token(watch::mcp::enabled(&config), known.watches);
        if let Some(token) = &watches {
            watch::mcp::register(&mut config, token);
        }
        config.validate().map_err(|error| error.to_string())?;
        Ok(Self {
            config,
            tokens: BuiltinTokens {
                agents: agent_tools,
                tracks,
                watches,
            },
            skipped_secrets,
        })
    }
}
