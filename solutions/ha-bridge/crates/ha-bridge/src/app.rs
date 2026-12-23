use std::sync::Arc;

use anyhow::Context as _;
use home_runtime::Supervisor;
use home_telemetry::TelemetryBuilder;
use home_worker::{Heartbeat, LeaseRequest, SchedulerQueue, Worker, WorkerConfig};
use tracing::{info, warn};

use crate::bridge::{Bridge, HaClient};
use crate::clients::{self, presence};
use crate::config::Config;
use crate::ledger::Ledger;
use crate::lifecycle;

pub const NAME: &str = "ha-bridge";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub async fn run() -> anyhow::Result<()> {
    let offset = home_telemetry::local_offset();
    let config = Config::load().context("configuration")?;
    TelemetryBuilder::new()
        .with_local_offset(offset)
        .with_json()
        .init()
        .context("telemetry")?;

    let config = Arc::new(config);
    if config.execute {
        execute(Arc::clone(&config)).await
    } else {
        describe(&config).await
    }
}

async fn execute(config: Arc<Config>) -> anyhow::Result<()> {
    log_configuration(&config);
    info!(version = VERSION, queue = %config.queue, "executor starting");

    let scheduler = clients::scheduler(
        &config.scheduler_url,
        &config.scheduler_token,
        config.scheduler_timeout,
        config.scheduler_ca_file.as_deref(),
    )
    .context("scheduler client")?;
    let ha = clients::home_assistant(
        &config.ha_url,
        &config.ha_token,
        config.ha_timeout,
        config.ha_ca_file.as_deref(),
    )?;
    let ledger = open_ledger(&config)?;

    let bridge = Bridge::new(Arc::clone(&config), ha, Arc::new(ledger));
    let worker = Worker::new(
        SchedulerQueue::new(scheduler),
        bridge,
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

    let supervisor = Supervisor::new();
    let cancel = supervisor.token();
    let worker_cancel = cancel.clone();
    let ended = lifecycle::spawn_worker(&supervisor, "executor", async move {
        worker.run(worker_cancel).await;
    });

    let result = lifecycle::until_shutdown(&ended).await;
    lifecycle::stop(&supervisor).await;
    info!("ha-bridge stopped");
    result
}

async fn describe(config: &Config) -> anyhow::Result<()> {
    log_configuration(config);
    info!("dry-run: no events will be leased, executed or acknowledged");

    let client = clients::scheduler(
        &config.scheduler_url,
        &config.scheduler_token,
        config.scheduler_timeout,
        config.scheduler_ca_file.as_deref(),
    )
    .context("scheduler client")?;
    let status = client.get_status().await.context("read scheduler status")?;
    info!(
        version = %status.version,
        schema_version = status.schema_version,
        pending_events = status.pending_events,
        leased_events = status.leased_events,
        enabled_schedules = status.enabled_schedules,
        running_timers = status.running_timers,
        scenario_execution_supported = status.scenario_execution_supported,
        "scheduler status"
    );
    for queue in &status.queues {
        info!(
            name = %queue.name,
            pending = queue.pending,
            leased = queue.leased,
            "scheduler queue"
        );
    }
    for consumer in &status.consumers {
        info!(
            consumer_id = %consumer.consumer_id,
            alive = consumer.alive,
            last_seen_unix = consumer.last_seen_unix,
            last_ack_unix = consumer.last_ack_unix,
            "scheduler consumer"
        );
    }

    if config.ha_token.expose().is_empty() {
        warn!("HA token not configured; skipping Home Assistant reachability probe");
    } else {
        let ha = clients::home_assistant(
            &config.ha_url,
            &config.ha_token,
            config.ha_timeout,
            config.ha_ca_file.as_deref(),
        )?;
        ha.ping().await.context("home assistant reachability")?;
        info!(
            alarm_script = %config.alarm_script,
            announce_script = %config.announce_script,
            stop_script = %config.stop_script,
            "home assistant reachable"
        );
    }

    info!("dry-run finished: no scheduler events were leased or acknowledged");
    Ok(())
}

fn open_ledger(config: &Config) -> anyhow::Result<Ledger> {
    config.ledger_path.as_ref().map_or_else(
        || {
            warn!("BRIDGE_LEDGER_PATH is unset; duplicate suppression lasts only for this process");
            Ok(Ledger::memory())
        },
        |path| Ledger::open(path).context("open receipt ledger"),
    )
}

fn log_configuration(config: &Config) {
    let ledger = config.ledger_path.as_ref().map_or_else(
        || "memory only".to_owned(),
        |path| format!("file ({})", path.display()),
    );
    info!(
        mode = if config.execute { "execute" } else { "dry-run" },
        consumer_id = %config.consumer_id,
        queue = %config.queue,
        scheduler_endpoint = %config.scheduler_url,
        ha_url = %config.ha_url,
        batch_size = config.batch_size,
        lease_seconds = config.lease_seconds,
        poll_interval = ?config.poll_interval,
        max_backoff = ?config.max_backoff,
        alarm_script = %config.alarm_script,
        announce_script = %config.announce_script,
        stop_script = %config.stop_script,
        ledger = %ledger,
        scheduler_token = presence(&config.scheduler_token),
        ha_token = presence(&config.ha_token),
        "ha-bridge configuration"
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
