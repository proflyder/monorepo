use std::process::ExitCode;

fn is_healthcheck() -> bool {
    std::env::args()
        .nth(1)
        .is_some_and(|argument| matches!(argument.as_str(), "-healthcheck" | "--healthcheck"))
}

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    if is_healthcheck() {
        return Ok(home_probe::exit_code(healthcheck().await));
    }
    wakegrant::app::run().await?;
    Ok(ExitCode::SUCCESS)
}

async fn healthcheck() -> Result<(), String> {
    let config =
        wakegrant::config::Config::load().map_err(|error| format!("configuration: {error}"))?;
    let url = home_probe::loopback_url(&config.listen.to_string())?;
    home_probe::probe(&format!("{url}/healthz"), home_probe::TIMEOUT).await
}
