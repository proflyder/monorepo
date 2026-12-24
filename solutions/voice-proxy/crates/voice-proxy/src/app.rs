use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use home_runtime::{Supervisor, shutdown_signal};
use home_telemetry::{LevelFilter, TelemetryBuilder};
use home_worker::{LeaseRequest, Worker, WorkerConfig};
use tokio::net::TcpListener;

use crate::api::{Options as ProxyOptions, Proxy};
use crate::config::{Config, LogLevel};
use crate::domain::clock::{Clock, SystemClock};
use crate::relay::{DEFAULT_TIMEOUT, Upstream};
use crate::services::{
    AnnouncementHandler, AnnouncementQueue, CommandRepair, Gateway, HaAccess, HaAnnouncer,
    HaCommandAgent, PendingResultHandler, Producer, ProfileReader, Results, ResultsOptions,
    SchedulerAccess, SchedulerQueue, Station, VoiceRouter, lease_request, result_lease_request,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
const ANNOUNCEMENT_POLL: Duration = Duration::from_secs(3);
const RESULT_POLL: Duration = Duration::from_secs(15);
const WORKER_RETRY_MIN: Duration = Duration::from_secs(2);
const WORKER_RETRY_MAX: Duration = Duration::from_secs(60);

pub async fn run() -> anyhow::Result<()> {
    let config = Config::load().context("configuration")?;
    TelemetryBuilder::new()
        .with_max_level(level_filter(config.log_level))
        .with_json()
        .init()
        .context("telemetry")?;

    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let supervisor = Supervisor::new();

    let ha_access = Arc::new(HaAccess::new(
        &config.ha_url,
        config.ha_timeout,
        config.ha_token.provider(),
    ));
    let profile_reader = Arc::new(ProfileReader::new(
        Arc::clone(&ha_access),
        &config.profile_entity,
        config.profile_cache,
        Arc::clone(&clock),
    ));
    let announcer = Arc::new(HaAnnouncer::new(
        Arc::clone(&ha_access),
        &config.announce_script,
        &config.satellite,
    ));

    let scheduler = (!config.scheduler_url.is_empty()).then(|| {
        Arc::new(SchedulerAccess::new(
            &config.scheduler_url,
            config.gateway_timeout,
            config.scheduler_token.provider(),
        ))
    });
    let producer = scheduler.as_ref().map(|access| {
        Arc::new(Producer::new(
            Arc::clone(access),
            config.queue_enabled(),
            Arc::clone(&clock),
        ))
    });

    let mut voice_router = None;
    let mut announcements = None;
    let mut pending_results = None;
    if config.routing_enabled() {
        let gateway = Arc::new(
            Gateway::new(
                &config.gateway_url,
                config.gateway_token.provider(),
                config.gateway_timeout,
            )
            .context("gateway client")?,
        );
        let results = Arc::new(Results::new(
            Arc::clone(&gateway),
            Arc::clone(&announcer),
            producer.clone(),
            ResultsOptions {
                max_chars: config.announce_max_chars,
                timeout: config.result_timeout,
                wait: config.result_wait,
                retry: config.result_retry,
                ttl_seconds: config.announce_ttl,
            },
            supervisor.clone(),
            Arc::clone(&clock),
        ));
        if config.queue_enabled_and_routed()
            && let Some(access) = &scheduler
        {
            let station = Arc::new(Station::new(
                Arc::clone(&profile_reader),
                &config.satellite,
                &config.media_player,
            ));
            let queue = SchedulerQueue::new(Arc::clone(access));
            announcements = Some(Worker::new(
                AnnouncementQueue::new(queue.clone(), Arc::clone(&station)),
                AnnouncementHandler::new(
                    Arc::clone(&announcer),
                    station,
                    config.announce_ttl,
                    Arc::clone(&clock),
                ),
                worker_config(lease_request(&config.queue_consumer), ANNOUNCEMENT_POLL),
            ));
            pending_results = Some(Worker::new(
                queue,
                PendingResultHandler::new(Arc::clone(&results)),
                worker_config(result_lease_request(&config.queue_consumer), RESULT_POLL),
            ));
        }
        voice_router = Some(Arc::new(VoiceRouter::new(
            Arc::clone(&profile_reader),
            Arc::clone(&config.routes),
            Arc::clone(&gateway),
            Some(results),
        )));
    }

    let upstream = Upstream::new(&config.upstream, DEFAULT_TIMEOUT).context("upstream client")?;
    let proxy = Arc::new(Proxy::new(ProxyOptions {
        upstream,
        targets: crate::relay::targets(&config.routes).context("assistant routes")?,
        reasoning_effort: config.reasoning_effort.clone(),
        max_body: crate::relay::MAX_BODY,
        cancel_phrases: crate::domain::cancel::DEFAULT_CANCEL_PHRASES
            .iter()
            .map(|phrase| (*phrase).to_owned())
            .collect(),
        repair: command_repair(&config, &ha_access),
        router: voice_router,
        clock: Arc::clone(&clock),
    }));

    let listener = TcpListener::bind(config.listen().context("listen address")?)
        .await
        .context("bind listen address")?;
    let address = listener.local_addr().context("listen address")?;
    tracing::info!(
        service = "voice-proxy",
        version = VERSION,
        listen = %address,
        upstream = %config.default_upstream(),
        routing = config.routing_enabled(),
        queue = config.queue_enabled(),
        command_repair = config.repair_enabled(),
        "voice-proxy listening"
    );
    if config.routing_enabled() {
        tracing::info!(profile_entity = %config.profile_entity, "voice routing enabled");
    }
    if announcements.is_some() {
        tracing::info!(consumer = %config.queue_consumer, "queue consumer enabled");
    }

    let cancel = supervisor.token();
    if let Some(worker) = announcements {
        let cancel = cancel.clone();
        supervisor.spawn("announcements", async move { worker.run(cancel).await });
    }
    if let Some(worker) = pending_results {
        let cancel = cancel.clone();
        supervisor.spawn("pending-results", async move { worker.run(cancel).await });
    }

    let server = home_http::serve(listener, proxy.router(), cancel.clone());
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => {
            result.context("serve")?;
        }
        () = shutdown_signal() => {
            cancel.cancel();
            server.await.context("serve")?;
        }
    }
    let unfinished = supervisor.shutdown(SHUTDOWN_TIMEOUT).await;
    if !unfinished.is_empty() {
        tracing::warn!(
            ?unfinished,
            "tasks did not stop before the shutdown timeout"
        );
    }
    tracing::info!(event = "stopped", "voice-proxy stopped");
    Ok(())
}

fn command_repair(config: &Config, access: &HaAccess) -> Option<Arc<CommandRepair>> {
    let table = config.repair.clone().filter(|_| config.ha_configured())?;
    let agent = HaCommandAgent::new(access, config.recognize_timeout, config.command_timeout);
    Some(Arc::new(CommandRepair::new(table, Arc::new(agent))))
}

fn worker_config(lease: LeaseRequest, poll_interval: Duration) -> WorkerConfig {
    WorkerConfig {
        lease,
        poll_interval,
        retry_min: WORKER_RETRY_MIN,
        retry_max: WORKER_RETRY_MAX,
    }
}

fn level_filter(level: LogLevel) -> LevelFilter {
    match level {
        LogLevel::Debug => LevelFilter::DEBUG,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Error => LevelFilter::ERROR,
    }
}
