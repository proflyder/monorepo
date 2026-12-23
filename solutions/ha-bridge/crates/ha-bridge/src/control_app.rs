use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use home_app_auth::AccessClient;
use home_runtime::Supervisor;
use home_telemetry::TelemetryBuilder;
use home_worker::{Heartbeat, LeaseRequest, SchedulerQueue, Worker, WorkerConfig};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::catalog_api;
use crate::clients::{self, presence};
use crate::control::Control;
use crate::control_config::ControlConfig;
use crate::discovery::{CatalogSource, Provider};
use crate::lifecycle;
use crate::player;

pub const NAME: &str = "ha-control";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub async fn run() -> anyhow::Result<()> {
    let offset = home_telemetry::local_offset();
    let config = ControlConfig::load().context("configuration")?;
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
    let provider = Arc::new(Provider::new(
        Arc::clone(&ha),
        config.rules(),
        config.toggles(),
        config.cache_ttl,
    ));
    let source: Arc<dyn CatalogSource> = provider;
    let access = AccessClient::new(
        home_app_auth::snapshot_url(&config.scheduler_url),
        config.scheduler_token.expose(),
    )
    .map_err(anyhow::Error::msg)?;
    let router = home_http::with_timeout(
        catalog_api::router(Arc::clone(&source), access.clone())
            .merge(player::router(
                Arc::clone(&ha) as Arc<dyn player::PlayerBackend>,
                access.clone(),
                config.player_entity.clone(),
            ))
            .merge(player::motion_router(
                access.clone(),
                config.motion_address.clone(),
            ))
            .merge(catalog_api::health_router({
                let execute = config.execute;
                let max_backoff = config.max_backoff;
                move || !execute || lifecycle::worker_is_alive(NAME, max_backoff)
            })),
        REQUEST_TIMEOUT,
    );

    let listener = TcpListener::bind(&config.listen)
        .await
        .with_context(|| format!("bind {}", config.listen))?;
    let address = listener.local_addr().context("listen address")?;
    info!(
        version = VERSION,
        addr = %address,
        scenario_label = %config.scenario_label,
        profile_label = %config.profile_label,
        exclude = ?config.exclude,
        execute = config.execute,
        "catalog listening"
    );

    let supervisor = Supervisor::new();
    let cancel = supervisor.token();
    {
        let client = access.clone();
        let refresh_cancel = cancel.clone();
        supervisor.spawn("access-refresh", async move {
            client.run(refresh_cancel).await;
        });
    }

    let ended = if config.execute {
        let scheduler = clients::scheduler(
            &config.scheduler_url,
            &config.scheduler_token,
            config.scheduler_timeout,
            config.scheduler_ca_file.as_deref(),
        )
        .context("scheduler client")?;
        let heartbeat = Heartbeat::new(lifecycle::heartbeat_path(NAME));
        heartbeat.beat();
        let control = Control::new(Arc::clone(&config), Arc::clone(&source), Arc::clone(&ha));
        let worker = Worker::new(
            SchedulerQueue::new(scheduler),
            control,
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
        .with_heartbeat(heartbeat);
        let worker_cancel = cancel.clone();
        info!(queue = %config.queue, "control executor starting");
        lifecycle::spawn_worker(&supervisor, "control-executor", async move {
            worker.run(worker_cancel).await;
        })
    } else {
        warn!("CONTROL_EXECUTE is not true: serving the catalog only; commands are not executed");
        CancellationToken::new()
    };

    let server = home_http::serve(listener, router, cancel.clone());
    tokio::pin!(server);
    let (stopped, served) = tokio::select! {
        served = &mut server => (Ok(()), served),
        stopped = lifecycle::until_shutdown(&ended) => {
            cancel.cancel();
            (stopped, server.await)
        }
    };

    cancel.cancel();
    lifecycle::stop(&supervisor).await;
    served.context("serve catalog")?;
    info!("ha-control stopped");
    stopped
}

fn log_configuration(config: &ControlConfig) {
    info!(
        mode = if config.execute { "execute" } else { "catalog-only" },
        consumer_id = %config.consumer_id,
        queue = %config.queue,
        listen = %config.listen,
        scheduler_endpoint = %config.scheduler_url,
        ha_url = %config.ha_url,
        cache_ttl = ?config.cache_ttl,
        poll_interval = ?config.poll_interval,
        max_backoff = ?config.max_backoff,
        batch_size = config.batch_size,
        lease_seconds = config.lease_seconds,
        scheduler_token = presence(&config.scheduler_token),
        ha_token = presence(&config.ha_token),
        "ha-control configuration"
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
