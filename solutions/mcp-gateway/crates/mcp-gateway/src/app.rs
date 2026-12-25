use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use home_app_auth::AccessClient;
use home_runtime::{Supervisor, shutdown_signal};
use home_telemetry::TelemetryBuilder;
use tokio::net::TcpListener;

use agent_work::AgentWork;
use agent_work_hub::{HubState, HubWork};

use crate::bb::{self, BbApi, BbResolver, Dispatcher};
use crate::checks;
use crate::config::Config;
use crate::domain::catalog::Catalog;
use crate::domain::clock::SystemClock;
use crate::domain::state::{AgentMode, KeyedStore, PendingStore};
use crate::metrics::Metrics;
use crate::server;
use crate::server::AccessBinding;
use crate::ssh::{Options as SshOptions, SshRunner};
use crate::tools::bb::{BbActGroup, BbReadGroup};
use crate::tools::infra_fix::FixGroup;
use crate::tools::infra_read::ReadGroup;
use crate::tools::infra_report::ReportGroup;
use crate::tools::phone::PhoneGroup;
use crate::tools::{
    AlertLister, Deps, LogQuerier, PromQuerier, Registry, ReportSender, TimerScheduler,
};
use crate::voice;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn enrol_at_hub() -> anyhow::Result<()> {
    let directory = std::env::var("MCP_HUB_STATE_DIR")
        .unwrap_or_else(|_| crate::config::DEFAULT_HUB_STATE_DIR.to_owned());
    let state = HubState::open(std::path::Path::new(&directory))?;
    let mut input = std::io::BufReader::new(std::io::stdin());
    agent_work_hub::enrol(&state, &mut input, &mut std::io::stdout()).await?;
    Ok(())
}

pub async fn run() -> anyhow::Result<()> {
    let config = Config::load()
        .map_err(anyhow::Error::msg)
        .context("configuration")?;
    TelemetryBuilder::new()
        .with_json()
        .init()
        .context("telemetry")?;

    let catalog = if config.catalog_file.is_empty() {
        None
    } else {
        let data = std::fs::read_to_string(&config.catalog_file)
            .with_context(|| format!("read catalog {}", config.catalog_file))?;
        Some(Arc::new(
            Catalog::parse(&data).context("parse infra catalog")?,
        ))
    };

    let metrics = Arc::new(Metrics::new());
    let clock = Arc::new(SystemClock);
    let prom: Option<Arc<dyn PromQuerier>> = match non_empty(&config.prometheus_url) {
        Some(url) => Some(Arc::new(
            home_clients::prometheus::Client::new(url, config.query_timeout)
                .map_err(|error| anyhow::anyhow!("prometheus client: {error}"))?,
        )),
        None => None,
    };
    let alerts: Option<Arc<dyn AlertLister>> = match non_empty(&config.alertmanager_url) {
        Some(url) => Some(Arc::new(
            home_clients::alertmanager::Client::new(url, config.query_timeout)
                .map_err(|error| anyhow::anyhow!("alertmanager client: {error}"))?,
        )),
        None => None,
    };
    let loki: Option<Arc<dyn LogQuerier>> = match non_empty(&config.loki_url) {
        Some(url) => Some(Arc::new(
            home_clients::loki::Client::new(url, config.query_timeout)
                .map_err(|error| anyhow::anyhow!("loki client: {error}"))?,
        )),
        None => None,
    };
    let report: Option<Arc<dyn ReportSender>> = if config.telegram_token.is_empty() {
        None
    } else {
        let token = home_secret::Token::new(config.telegram_token.clone());
        Some(Arc::new(
            home_telegram::Sender::new(
                &config.telegram_api_url,
                token,
                &config.telegram_chat_id,
                config.query_timeout,
            )
            .map_err(|error| anyhow::anyhow!("telegram sender: {error}"))?,
        ))
    };

    let scheduler: Option<Arc<dyn crate::scheduler::SchedulerApi>> =
        if config.groups.iter().any(|name| name == "time") {
            Some(Arc::new(
                crate::scheduler::Client::new(
                    &config.scheduler_url,
                    config.scheduler_token.clone(),
                    &config.timezone,
                    config.query_timeout,
                )
                .map_err(anyhow::Error::msg)?,
            ))
        } else {
            None
        };

    let push: Option<Arc<dyn crate::push::PushApi>> =
        if config.groups.iter().any(|name| name == "phone") {
            Some(Arc::new(
                crate::push::Client::new(
                    &config.push_url,
                    config.push_token.clone(),
                    config.query_timeout,
                )
                .map_err(anyhow::Error::msg)?,
            ))
        } else {
            None
        };

    let currency: Option<Arc<dyn crate::currency::CurrencyApi>> =
        if config.groups.iter().any(|name| name == "currency") {
            Some(Arc::new(
                crate::currency::Client::new(
                    &config.currency_url,
                    config.currency_token.clone(),
                    config.query_timeout,
                )
                .map_err(anyhow::Error::msg)?,
            ))
        } else {
            None
        };

    let bb_targets = if config.bb_targets_file.is_empty() {
        None
    } else {
        Some(Arc::new(
            BbResolver::load(&config.bb_targets_file).map_err(anyhow::Error::msg)?,
        ))
    };
    let bb: Option<Arc<dyn BbApi>> = if config.bb_address.is_empty() {
        None
    } else {
        let runner = SshRunner::new(SshOptions {
            address: config.bb_address.clone(),
            user: config.bb_user.clone(),
            key_file: std::path::PathBuf::from(&config.bb_key_file),
            known_hosts_file: std::path::PathBuf::from(&config.bb_known_hosts_file),
            timeout: Some(config.bb_timeout),
        });
        Some(Arc::new(Dispatcher::new(
            Arc::new(runner),
            config.bb_timeout,
        )))
    };

    let hub_work: Option<Arc<dyn AgentWork>> = match &config.hub_state_dir {
        Some(directory) => {
            let state = HubState::open(directory).context("agent hub state")?;
            let work = HubWork::open(&state, bb::hub_speech).context("agent hub")?;
            Some(Arc::new(work))
        }
        None => None,
    };

    let deps = Arc::new(Deps {
        catalog,
        prom,
        alerts,
        loki,
        kube: Some(Arc::new(crate::kubernetes::Client::new(
            crate::kubernetes::Options {
                base_url: non_empty(&config.kube_api_url),
                token_file: non_empty_path(&config.kube_token_file),
                ca_file: non_empty_path(&config.kube_ca_file),
                timeout: Some(config.query_timeout),
                ..crate::kubernetes::Options::default()
            },
        )?)),
        report,
        checks: Some(Arc::new(
            checks::Runner::new(&config.ha_url, &config.ha_token)
                .map_err(|error| anyhow::anyhow!("checks runner: {error}"))?,
        )),
        pending: Arc::new(PendingStore::new(config.pending_ttl, clock.clone())),
        timers: Arc::new(TimerScheduler),
        metrics: Arc::clone(&metrics),
        clock: clock.clone(),
        location: config.location.clone(),
        timezone_name: config.timezone.clone(),
        scheduler,
        push,
        cooldown: config.cooldown,
        self_restart_delay: config.self_restart_delay,
        query_timeout: config.query_timeout,
        status_timeout: config.status_timeout,
        report_timeout: config.report_timeout,
        log_byte_cap: Arc::new(std::sync::atomic::AtomicUsize::new(config.log_byte_cap)),
        bb,
        bb_targets,
        bb_pending: Arc::new(KeyedStore::<bb::SpawnAction>::new(
            config.pending_ttl,
            clock,
        )),
        bb_mode: Arc::new(AgentMode::new()),
        hub_work,
        currency,
    });

    let voice = if config.voice_token.is_empty() {
        None
    } else {
        let work = deps
            .agent_work()
            .expect("the voice route configuration requires the bb bridge");
        Some(voice::router(voice::Options {
            work,
            routes: config.voice_routes.clone(),
            mode: Arc::clone(&deps.bb_mode),
            metrics: Arc::clone(&metrics),
            clock: Arc::clone(&deps.clock),
            limiter: Arc::new(voice::TokenBucket::production()),
            poll_interval: Duration::from_secs(1),
            max_wait: voice::DEFAULT_MAX_WAIT,
        }))
    };

    let registry = Registry::new(vec![
        Arc::new(ReadGroup::new(Arc::clone(&deps))),
        Arc::new(FixGroup::new(Arc::clone(&deps))),
        Arc::new(ReportGroup::new(Arc::clone(&deps))),
        Arc::new(BbReadGroup::new(Arc::clone(&deps))),
        Arc::new(BbActGroup::new(Arc::clone(&deps))),
        Arc::new(crate::tools::time::TimeGroup::new(Arc::clone(&deps))),
        Arc::new(PhoneGroup::new(Arc::clone(&deps))),
        Arc::new(crate::tools::currency::CurrencyGroup::new(Arc::clone(
            &deps,
        ))),
    ]);
    let groups = registry
        .select(&config.groups)
        .map_err(anyhow::Error::msg)
        .context("select tool groups")?;

    let access = if config.app_api {
        let client = AccessClient::new(
            home_app_auth::snapshot_url(&config.scheduler_url),
            config.scheduler_token.clone(),
        )
        .map_err(anyhow::Error::msg)?;
        Some(AccessBinding { client })
    } else {
        None
    };
    let weather = if config.hud_weather {
        Some(Arc::new(crate::system::weather::Forecasts::new(Arc::new(
            crate::system::weather::HttpWeather::new().map_err(anyhow::Error::msg)?,
        ))))
    } else {
        None
    };
    let system = config.app_api.then(|| {
        Arc::new(crate::system::Dashboard::new(crate::system::Sources {
            prom: deps.prom.clone(),
            alerts: deps.alerts.clone(),
            push: deps.push.clone(),
            reach: Some(Arc::new(crate::system::hud::TcpReach)),
            probes: config.hud_probes.clone(),
            weather,
        }))
    });

    let built = match (&config.assistants, config.app_api) {
        (Some(directory), true) => Some(build_assistants(directory, &config, &deps)?),
        _ => None,
    };
    let (assistants, chat_alerts, background) = built.map_or((None, None, Vec::new()), |built| {
        (
            Some(Arc::new(built.assistants)),
            built.chat_alerts,
            built.background,
        )
    });

    let router = server::router(server::Options {
        auth_token: config.auth_token.clone(),
        voice_token: (!config.voice_token.is_empty()).then(|| config.voice_token.clone()),
        voice,
        access: access.clone(),
        system,
        chat_alerts,
        assistants,
        groups,
        deps: Arc::clone(&deps),
        metrics: Arc::clone(&metrics),
        version: VERSION.to_owned(),
        ready: true,
    });

    let listen = listen_address(&config.http_addr)?;
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("bind {}", config.http_addr))?;
    tracing::info!(
        service = "mcp-gateway",
        version = VERSION,
        addr = %config.http_addr,
        groups = %config.groups.join(","),
        "mcp-gateway listening"
    );

    let supervisor = Supervisor::new();
    let cancel = supervisor.token();
    for (name, job) in background {
        supervisor.spawn(name, job(cancel.clone()));
    }
    if let Some(binding) = access {
        let client = binding.client;
        let refresh_cancel = cancel.clone();
        supervisor.spawn("access-refresh", async move {
            client.run(refresh_cancel).await;
        });
    }
    let server = home_http::serve(listener, router, cancel.clone());
    tokio::pin!(server);
    let serve_result = tokio::select! {
        result = &mut server => result,
        () = shutdown_signal() => {
            cancel.cancel();
            server.await
        }
    };
    cancel.cancel();
    let unfinished = supervisor.shutdown(SHUTDOWN_TIMEOUT).await;
    if !unfinished.is_empty() {
        tracing::warn!(
            ?unfinished,
            "tasks did not stop before the shutdown timeout"
        );
    }
    serve_result.context("serve")?;
    tracing::info!(event = "stopped", "mcp-gateway stopped");
    Ok(())
}

fn non_empty(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.trim().to_owned())
}

fn non_empty_path(value: &str) -> Option<std::path::PathBuf> {
    non_empty(value).map(std::path::PathBuf::from)
}

fn listen_address(raw: &str) -> anyhow::Result<String> {
    let (host, port) = raw
        .rsplit_once(':')
        .ok_or_else(|| anyhow::anyhow!("invalid MCP_HTTP_ADDR: {raw:?}"))?;
    let host = match host {
        "" | "0.0.0.0" => "0.0.0.0",
        "[::]" | "::" => "[::]",
        other => other,
    };
    Ok(format!("{host}:{port}"))
}

fn start_panel(
    deps: &Arc<Deps>,
    upstream: &crate::assistants::Upstream,
    agents: bool,
) -> anyhow::Result<Arc<crate::panel::Panel>> {
    let relay = crate::panel::history::RelayClient::new(&upstream.url, upstream.token.clone())
        .map_err(anyhow::Error::msg)?;
    let relay = Arc::new(relay);
    Ok(Arc::new(crate::panel::Panel::new(crate::panel::Sources {
        bb: deps.bb.clone().filter(|_| agents),
        history: Some(Arc::clone(&relay) as Arc<dyn crate::panel::history::HistoryApi>),
        catalog: Some(relay as Arc<dyn crate::panel::catalog::CatalogApi>),
        mode: Arc::clone(&deps.bb_mode),
    })))
}

fn instance_database(config: &Config, id: &str) -> std::path::PathBuf {
    let default = std::path::Path::new(&config.chat_db);
    default.with_file_name(format!("chat-{id}.sqlite"))
}

pub type Background = Box<
    dyn FnOnce(tokio_util::sync::CancellationToken) -> crate::tools::BoxFuture<'static, ()> + Send,
>;

pub struct Built {
    pub assistants: crate::assistants::Assistants,
    pub chat_alerts: Option<server::ChatAlerts>,
    pub background: Vec<(&'static str, Background)>,
}

fn build_assistants(
    directory: &crate::assistants::Directory,
    config: &Config,
    deps: &Arc<Deps>,
) -> anyhow::Result<Built> {
    for id in &directory.skipped {
        tracing::warn!(
            instance = id.as_str(),
            "assistant instance skipped: token file is unreadable"
        );
    }
    let mut background = Vec::new();
    let list = directory
        .entries
        .iter()
        .map(|entry| {
            background.extend(shared_chat_jobs(directory, config, deps, entry)?);
            assistant_of(deps, entry)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(Built {
        assistants: crate::assistants::Assistants::new(directory.default.clone(), list),
        chat_alerts: chat_alerts_of(directory, config)?,
        background,
    })
}

fn assistant_of(
    deps: &Arc<Deps>,
    entry: &crate::assistants::Entry,
) -> anyhow::Result<crate::assistants::Assistant> {
    let proxy =
        crate::shared_chat::proxy::ChatProxy::new(&entry.upstream).map_err(anyhow::Error::msg)?;
    Ok(crate::assistants::Assistant {
        id: entry.id.clone(),
        title: entry.title.clone(),
        chat: Some(crate::shared_chat::proxy::router(Arc::new(proxy))),
        panel: Some(crate::panel::router(start_panel(
            deps,
            &entry.upstream,
            entry.agents,
        )?)),
    })
}

fn chat_alerts_of(
    directory: &crate::assistants::Directory,
    config: &Config,
) -> anyhow::Result<Option<server::ChatAlerts>> {
    let default = directory
        .entries
        .iter()
        .find(|entry| entry.id == directory.default);
    let (Some(entry), false) = (default, config.chat_alerts_token.is_empty()) else {
        return Ok(None);
    };
    let proxy =
        crate::shared_chat::proxy::ChatProxy::new(&entry.upstream).map_err(anyhow::Error::msg)?;
    Ok(Some(server::ChatAlerts {
        token: config.chat_alerts_token.clone(),
        proxy: Arc::new(proxy),
    }))
}

fn shared_chat_jobs(
    directory: &crate::assistants::Directory,
    config: &Config,
    deps: &Arc<Deps>,
    entry: &crate::assistants::Entry,
) -> anyhow::Result<Vec<(&'static str, Background)>> {
    let upstream = &entry.upstream;
    let own = instance_database(config, &entry.id);
    let previous = std::path::PathBuf::from(&config.chat_db);
    let mut databases = vec![own.as_path()];
    if entry.id == directory.default {
        databases.push(previous.as_path());
    }
    let sources = crate::shared_chat::migration::sources(
        &databases,
        std::path::Path::new(&config.chat_media_dir),
    );
    let migration =
        crate::shared_chat::migration::Migration::new(upstream).map_err(anyhow::Error::msg)?;
    let instance = entry.id.clone();
    let mut jobs: Vec<(&'static str, Background)> = vec![(
        "chat-migration",
        Box::new(move |cancel| {
            Box::pin(crate::shared_chat::migration::run_until_done(
                instance, migration, sources, cancel,
            ))
        }),
    )];
    if let Some(push) = deps.push.clone() {
        let relay = crate::shared_chat::relay::PushRelay::new(
            upstream,
            entry.id.clone(),
            entry.title.clone(),
            push,
        )
        .map_err(anyhow::Error::msg)?;
        jobs.push((
            "chat-push-relay",
            Box::new(move |cancel| Box::pin(relay.run(cancel))),
        ));
    }
    Ok(jobs)
}
