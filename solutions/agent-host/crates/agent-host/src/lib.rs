pub mod cli_rpc;
pub mod cli_stream;
pub mod config;
pub mod contract;
pub mod fake;
pub mod policy;
pub mod process;
pub mod runner;
pub mod sessions;

use std::sync::Arc;

pub use config::InstanceConfig;
pub use runner::{
    Capabilities, Event, FailureKind, QuotedMessage, Runner, RunnerError, SessionHandle, SessionId,
    SessionSpec, TurnInput, TurnStream, Usage,
};

pub fn build_runner(config: &InstanceConfig) -> Result<Arc<dyn Runner>, RunnerError> {
    match &config.runner {
        config::RunnerConfig::Fake => Ok(fake::FakeRunner::new(config.instance.clone())),
        config::RunnerConfig::CliStream(runner) => {
            Ok(cli_stream::CliStreamRunner::new(config, runner)?)
        }
        config::RunnerConfig::CliRpc(runner) => Ok(cli_rpc::CliRpcRunner::new(config, runner)?),
    }
}
