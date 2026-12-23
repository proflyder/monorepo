use std::process::ExitCode;

fn is_healthcheck() -> bool {
    std::env::args()
        .nth(1)
        .is_some_and(|argument| matches!(argument.as_str(), "-healthcheck" | "--healthcheck"))
}

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    if is_healthcheck() {
        let listen = wakegrant::config::Config::load().map(|config| config.listen.to_string());
        return Ok(home_http::healthcheck(listen).await);
    }
    wakegrant::app::run().await?;
    Ok(ExitCode::SUCCESS)
}
