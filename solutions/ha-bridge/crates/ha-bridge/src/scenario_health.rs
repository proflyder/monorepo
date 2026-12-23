use std::process::ExitCode;
use std::time::Duration;

use crate::scenario_config::ScenarioConfig;

const TIMEOUT: Duration = Duration::from_secs(5);

pub async fn run_healthcheck(local: bool) -> ExitCode {
    let config = match ScenarioConfig::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("healthcheck: configuration: {error}");
            return ExitCode::FAILURE;
        }
    };
    if local {
        if !config.execute {
            return ExitCode::SUCCESS;
        }
        return crate::lifecycle::local_check(crate::scenario_app::NAME, config.max_backoff);
    }
    crate::health::probe(
        &config.scheduler_url,
        &config.scheduler_token,
        config.scheduler_ca_file.as_deref(),
        TIMEOUT,
    )
    .await
}
