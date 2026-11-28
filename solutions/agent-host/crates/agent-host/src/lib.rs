pub mod api;
pub mod cli_rpc;
pub mod cli_stream;
pub mod config;
pub mod contract;
pub mod egress;
pub mod fake;
pub mod host;
pub mod isolation;
pub mod login;
pub mod mcp_catalog;
pub mod policy;
pub mod process;
pub mod runner;
pub mod sessions;
pub mod smoke;
pub mod store;
pub mod telegram;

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

fn env_value(name: &str) -> anyhow::Result<String> {
    let value = std::env::var(name).unwrap_or_default();
    let value = value.trim();
    if value.is_empty() {
        anyhow::bail!("{name} is not set");
    }
    Ok(value.to_owned())
}

pub async fn serve(
    config: InstanceConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let api = config
        .api
        .clone()
        .ok_or_else(|| anyhow::anyhow!("instance config has no api block"))?;
    let key = env_value(&api.key_env)?;
    let database = api
        .database
        .clone()
        .unwrap_or_else(|| config.state_dir.join("host.sqlite"));
    let store = Arc::new(store::Store::open(&database)?);
    let stop = tokio_util::sync::CancellationToken::new();
    let mut proxy = None;
    if let Some(egress_config) = config.egress.clone() {
        let (listener, address) = egress::bind(&egress_config).await?;
        proxy = Some(format!("http://{address}"));
        tokio::spawn(egress::serve(
            listener,
            Arc::new(egress_config),
            stop.clone(),
        ));
    }
    let runner = build_runner(&config)?;
    let listener = tokio::net::TcpListener::bind(&api.listen).await?;
    let config = Arc::new(config);
    let host = Arc::new(host::Host::new(
        Arc::clone(&config),
        Arc::clone(&runner),
        store,
    ));
    if let Some(telegram) = config.telegram.clone() {
        let token = env_value(&telegram.token_env)?;
        let owner: i64 = env_value(&telegram.owner_id_env)?.parse().map_err(|_| {
            anyhow::anyhow!(
                "{} must hold exactly one numeric user id",
                telegram.owner_id_env
            )
        })?;
        let poll_timeout = std::time::Duration::from_secs(telegram.poll_timeout_s);
        let client = telegram::TelegramClient::new(
            &telegram.api_url,
            &token,
            proxy.as_deref(),
            poll_timeout,
        )?;
        let quote_context = config
            .channels
            .get(&telegram.channel)
            .is_some_and(|channel| channel.quote_context);
        let bot = telegram::TelegramBot::new(
            client,
            Arc::clone(&host),
            telegram::BotOptions {
                owner,
                channel: telegram.channel.clone(),
                quote_context,
                poll_timeout,
                edit_interval: std::time::Duration::from_millis(telegram.edit_interval_ms),
            },
        );
        tokio::spawn(bot.run(stop.clone()));
    }
    let state = api::ApiState::shared(host, api, key);
    let stopping = stop.clone();
    axum::serve(listener, api::router(state))
        .with_graceful_shutdown(async move {
            shutdown.await;
            stopping.cancel();
        })
        .await?;
    stop.cancel();
    runner.shutdown().await;
    Ok(())
}
