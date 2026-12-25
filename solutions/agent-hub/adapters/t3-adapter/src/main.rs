use std::process::ExitCode;

use clap::Parser as _;
use t3_adapter::config::Config;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match t3_adapter::app::run(Config::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("t3-adapter stopped: {error:#}");
            ExitCode::FAILURE
        }
    }
}
