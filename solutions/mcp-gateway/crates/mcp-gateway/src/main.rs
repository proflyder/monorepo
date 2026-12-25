use std::process::ExitCode;

use tokio::runtime::Builder;

fn main() -> ExitCode {
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("-healthcheck" | "--healthcheck")
    ) {
        return mcp_gateway::health::run_healthcheck();
    }
    let enrols = std::env::args().nth(1).as_deref() == Some("hub-enrol");
    let runtime = match Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("mcp-gateway runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        let finished = if enrols {
            mcp_gateway::app::enrol_at_hub().await
        } else {
            mcp_gateway::app::run().await
        };
        match finished {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("mcp-gateway stopped: {error:#}");
                ExitCode::FAILURE
            }
        }
    })
}
