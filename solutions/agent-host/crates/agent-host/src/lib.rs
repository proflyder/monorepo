pub mod api;
pub mod cli_rpc;
pub mod cli_stream;
pub mod config;
pub mod contract;
pub mod fake;
pub mod host;
pub mod isolation;
pub mod policy;
pub mod process;
pub mod runner;
pub mod sessions;
pub mod store;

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

pub async fn serve(
    config: InstanceConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let api = config
        .api
        .clone()
        .ok_or_else(|| anyhow::anyhow!("instance config has no api block"))?;
    let key = std::env::var(&api.key_env).unwrap_or_default();
    if key.trim().is_empty() {
        anyhow::bail!("{} must hold the API bearer key", api.key_env);
    }
    let database = api
        .database
        .clone()
        .unwrap_or_else(|| config.state_dir.join("host.sqlite"));
    let store = Arc::new(store::Store::open(&database)?);
    let runner = build_runner(&config)?;
    let listener = tokio::net::TcpListener::bind(&api.listen).await?;
    let config = Arc::new(config);
    let host = host::Host::new(Arc::clone(&config), Arc::clone(&runner), store);
    let state = api::ApiState::new(host, api, key.trim().to_owned());
    axum::serve(listener, api::router(state))
        .with_graceful_shutdown(shutdown)
        .await?;
    runner.shutdown().await;
    Ok(())
}
