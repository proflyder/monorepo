use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use home_proto::{ScenarioClient, ScenarioError, SchedulerClient, SchedulerError};
use home_secret::Token;

pub fn home_assistant(
    url: &str,
    token: &Token,
    timeout: Duration,
    ca_file: Option<&Path>,
) -> anyhow::Result<Arc<home_ha::Client>> {
    let client = ca_file.map_or_else(
        || home_ha::Client::new(url, token.clone(), timeout),
        |path| home_ha::Client::new_with_ca_file(url, token.clone(), timeout, path),
    );
    Ok(Arc::new(client.context("Home Assistant client")?))
}

pub fn scheduler(
    url: &str,
    token: &Token,
    timeout: Duration,
    ca_file: Option<&Path>,
) -> Result<SchedulerClient, SchedulerError> {
    ca_file.map_or_else(
        || SchedulerClient::new(url, token.clone(), timeout),
        |path| SchedulerClient::new_with_ca_file(url, token.clone(), timeout, path),
    )
}

pub fn scenarios(
    url: &str,
    token: &Token,
    timeout: Duration,
    ca_file: Option<&Path>,
) -> Result<ScenarioClient, ScenarioError> {
    ca_file.map_or_else(
        || ScenarioClient::new(url, token.clone(), timeout),
        |path| ScenarioClient::new_with_ca_file(url, token.clone(), timeout, path),
    )
}

#[must_use]
pub fn presence(token: &Token) -> &'static str {
    if token.expose().is_empty() {
        "unset"
    } else {
        "set"
    }
}
