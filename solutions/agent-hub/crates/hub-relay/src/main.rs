use std::process::ExitCode;

use clap::Parser as _;
use hub_relay::config::Cli;

#[tokio::main]
async fn main() -> ExitCode {
    match hub_relay::app::run(Cli::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hub-relay: {error:#}");
            ExitCode::FAILURE
        }
    }
}
