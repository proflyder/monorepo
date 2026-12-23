use std::sync::Arc;

use anyhow::Context as _;
use home_runtime::Supervisor;
use home_telemetry::TelemetryBuilder;
use home_worker::{Heartbeat, LeaseRequest, SchedulerQueue, Worker, WorkerConfig};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::clients::{self, presence};
use crate::discovery::Provider;
use crate::lifecycle;
use crate::scenario::executor::{Executor, ScenarioSource};
use crate::scenario::ledger::ScenarioLedger;
use crate::scenario_config::ScenarioConfig;

pub const NAME: &str = "ha-scenario";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub async fn run() -> anyhow::Result<()> {
    let offset = home_telemetry::local_offset();
    let config = ScenarioConfig::load().context("configuration")?;
    TelemetryBuilder::new()
        .with_local_offset(offset)
        .with_json()
        .init()
        .context("telemetry")?;

    let config = Arc::new(config);
    log_configuration(&config);

    let ha = clients::home_assistant(
        &config.ha_url,
        &config.ha_token,
        config.ha_timeout,
        config.ha_ca_file.as_deref(),
    )?;
    let catalog = Arc::new(Provider::new(
        Arc::clone(&ha),
        config.rules(),
        Vec::new(),
        config.catalog_ttl,
    ));
    let scenarios: Arc<dyn ScenarioSource> = Arc::new(
        clients::scenarios(
            &config.scheduler_url,
            &config.scheduler_token,
            config.scheduler_timeout,
            config.scheduler_ca_file.as_deref(),
        )
        .context("scenario client")?,
    );
    let ledger = Arc::new(match &config.ledger_path {
        Some(path) => ScenarioLedger::open(path).context("open scenario ledger")?,
        None => ScenarioLedger::memory(),
    });
    let executor = Arc::new(Executor::new(
        Arc::clone(&config),
        scenarios,
        catalog,
        Arc::clone(&ha),
        ledger,
    ));

    let supervisor = Supervisor::new();
    let cancel = supervisor.token();

    let ended = if config.execute {
        let scheduler = clients::scheduler(
            &config.scheduler_url,
            &config.scheduler_token,
            config.scheduler_timeout,
            config.scheduler_ca_file.as_deref(),
        )
        .context("scheduler client")?;
        let worker = Worker::new(
            SchedulerQueue::new(scheduler),
            Arc::clone(&executor),
            WorkerConfig {
                lease: LeaseRequest {
                    consumer_id: config.consumer_id.clone(),
                    queue: config.queue.clone(),
                    lease_seconds: config.lease_seconds,
                    limit: config.batch_size,
                },
                poll_interval: config.poll_interval,
                retry_min: config.poll_interval,
                retry_max: config.max_backoff,
            },
        )
        .with_heartbeat(Heartbeat::new(lifecycle::heartbeat_path(NAME)));
        let worker_cancel = cancel.clone();
        info!(queue = %config.queue, "scenario executor starting");
        lifecycle::spawn_worker(&supervisor, "scenario-executor", async move {
            worker.run(worker_cancel).await;
        })
    } else {
        warn!("SCENARIO_EXECUTE is not true: scenario events are not executed");
        CancellationToken::new()
    };

    let result = lifecycle::until_shutdown(&ended).await;
    cancel.cancel();
    executor.cancel_all();
    lifecycle::stop(&supervisor).await;
    info!("ha-scenario stopped");
    result
}

fn log_configuration(config: &ScenarioConfig) {
    info!(
        mode = if config.execute { "execute" } else { "shadow" },
        consumer_id = %config.consumer_id,
        queue = %config.queue,
        scheduler_endpoint = %config.scheduler_url,
        ha_url = %config.ha_url,
        timezone = %config.timezone,
        catalog_ttl = ?config.catalog_ttl,
        poll_interval = ?config.poll_interval,
        max_backoff = ?config.max_backoff,
        batch_size = config.batch_size,
        lease_seconds = config.lease_seconds,
        ledger = config
            .ledger_path
            .as_ref()
            .map_or("in-memory".to_owned(), |path| path.display().to_string()),
        scheduler_token = presence(&config.scheduler_token),
        ha_token = presence(&config.ha_token),
        "ha-scenario configuration"
    );
}

#[cfg(test)]
mod tests {
    use super::VERSION;

    #[test]
    fn version_is_reported() {
        assert!(!VERSION.is_empty());
    }
}
