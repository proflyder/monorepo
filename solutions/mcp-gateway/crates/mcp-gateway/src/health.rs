use std::process::ExitCode;

use crate::config::Config;

pub fn run_healthcheck() -> ExitCode {
    home_probe::exit_code(check())
}

fn check() -> Result<(), String> {
    let config = Config::load().map_err(|error| format!("configuration: {error}"))?;
    let url = home_probe::loopback_url(&config.http_addr)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("runtime: {error}"))?;
    runtime.block_on(home_probe::probe(
        &format!("{url}/healthz"),
        home_probe::TIMEOUT,
    ))
}
