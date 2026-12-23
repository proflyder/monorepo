use std::process::ExitCode;

use crate::config::Config;

pub async fn run_healthcheck() -> ExitCode {
    home_probe::exit_code(check().await)
}

async fn check() -> Result<(), String> {
    let config = Config::load().map_err(|error| format!("configuration: {error}"))?;
    let url = home_probe::loopback_url(&config.http_addr)?;
    home_probe::probe(&format!("{url}/readyz"), home_probe::TIMEOUT).await
}
