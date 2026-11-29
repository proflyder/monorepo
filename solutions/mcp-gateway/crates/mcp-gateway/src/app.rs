use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use home_app_auth::AccessClient;
use home_runtime::{Supervisor, shutdown_signal};
use home_telemetry::TelemetryBuilder;
use tokio::net::TcpListener;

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
    });

    let voice = if config.voice_token.is_empty() {
        None
    } else {
        let bridge = deps
            .bb
            .clone()
            .expect("the voice route configuration requires the bb bridge");
        Some(voice::router(voice::Options {
            dispatcher: Arc::new(voice::BbDispatcher::new(bridge)),
            work_thread_id: config.bb_dispatcher_thread_id.clone(),
            routes: config.voice_routes.clone(),
            mode: Arc::clone(&deps.bb_mode),
            metrics: Arc::clone(&metrics),
            clock: Arc::clone(&deps.clock),
            limiter: Arc::new(voice::TokenBucket::production()),
            poll_interval: Duration::from_secs(1),
            max_wait: voice::DEFAULT_MAX_WAIT,
            updates_wait: voice::updates_wait_for(config.bb_timeout),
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
    let system = config.app_api.then(|| {
        Arc::new(crate::system::Dashboard::new(crate::system::Sources {
            prom: deps.prom.clone(),
            alerts: deps.alerts.clone(),
            push: deps.push.clone(),
        }))
    });

    let chat = if config.chat_hermes_url.is_empty() {
        None
    } else {
        let upstream = crate::assistants::Upstream {
            url: config.chat_hermes_url.clone(),
            token: config.chat_hermes_token.clone(),
        };
        Some(start_chat(
            &config,
            &deps,
            &upstream,
            std::path::Path::new(&config.chat_db),
        )?)
    };

    let hermes = if config.chat_hermes_url.is_empty() || !config.app_api {
        None
    } else {
        let upstream = crate::assistants::Upstream {
            url: config.chat_hermes_url.clone(),
            token: config.chat_hermes_token.clone(),
        };
        Some(start_panel(&deps, &upstream, true)?)
    };

    let built = match (&config.assistants, &chat, &hermes) {
        (Some(directory), Some(chat), Some(panel)) => {
            Some(build_assistants(directory, &config, &deps, chat, panel)?)
        }
        _ => None,
    };
    let (assistants, background) = built.map_or((None, Vec::new()), |built| {
        (Some(Arc::new(built.assistants)), built.background)
    });

    let router = server::router(server::Options {
        auth_token: config.auth_token.clone(),
        voice_token: (!config.voice_token.is_empty()).then(|| config.voice_token.clone()),
        voice,
        access: access.clone(),
        system,
        chat_alerts_token: (!config.chat_alerts_token.is_empty())
            .then(|| config.chat_alerts_token.clone()),
        chat,
        hermes,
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

pub fn healthcheck_exit() -> ExitCode {
    crate::health::run_healthcheck()
}

fn start_chat(
    config: &Config,
    deps: &Arc<Deps>,
    upstream: &crate::assistants::Upstream,
    database: &std::path::Path,
) -> anyhow::Result<Arc<crate::chat::Chat>> {
    let store = crate::chat::store::Store::open(database).context("chat store")?;
    let client = crate::chat::hermes::Client::new(
        &upstream.url,
        upstream.token.clone(),
        config.chat_prompt.clone(),
    )
    .map_err(anyhow::Error::msg)?;
    let media = crate::chat::media::MediaStore::open(std::path::Path::new(&config.chat_media_dir))
        .context("chat media")?;
    let stt: Option<Arc<dyn crate::chat::stt::SpeechToText>> = (!config.chat_stt_addrs.is_empty())
        .then(|| {
            Arc::new(crate::chat::stt::Wyoming::new(
                config.chat_stt_addrs.clone(),
                crate::chat::stt::STT_TIMEOUT,
            )) as Arc<dyn crate::chat::stt::SpeechToText>
        });
    crate::chat::Chat::start(crate::chat::Options {
        default_session: config.chat_session.clone(),
        store: Arc::new(store),
        turns: Arc::new(client),
        media: Some(Arc::new(media)),
        stt,
        push: deps.push.clone().map(|push| {
            Arc::new(crate::push::ChatPushAdapter(push)) as Arc<dyn crate::chat::turn::ChatPush>
        }),
        notify: crate::chat::Notify {
            zone: config.location.clone(),
            ..crate::chat::Notify::default()
        },
        speaker: None,
        now: Arc::new(crate::chat::system_now),
        new_id: Arc::new(crate::chat::random_id),
    })
    .context("chat")
}

fn start_panel(
    deps: &Arc<Deps>,
    upstream: &crate::assistants::Upstream,
    agents: bool,
) -> anyhow::Result<Arc<crate::hermes::Panel>> {
    let relay = crate::hermes::history::RelayClient::new(&upstream.url, upstream.token.clone())
        .map_err(anyhow::Error::msg)?;
    let relay = Arc::new(relay);
    Ok(Arc::new(crate::hermes::Panel::new(
        crate::hermes::Sources {
            bb: deps.bb.clone().filter(|_| agents),
            history: Some(Arc::clone(&relay) as Arc<dyn crate::hermes::history::HistoryApi>),
            catalog: Some(relay as Arc<dyn crate::hermes::catalog::CatalogApi>),
            mode: Arc::clone(&deps.bb_mode),
        },
    )))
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
    pub background: Vec<(&'static str, Background)>,
}

fn build_assistants(
    directory: &crate::assistants::Directory,
    config: &Config,
    deps: &Arc<Deps>,
    legacy_chat: &Arc<crate::chat::Chat>,
    legacy_panel: &Arc<crate::hermes::Panel>,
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
            let Some(upstream) = &entry.upstream else {
                return Ok(crate::assistants::Assistant {
                    id: entry.id.clone(),
                    title: entry.title.clone(),
                    chat: Some(crate::chat::router(Arc::clone(legacy_chat))),
                    panel: Some(crate::hermes::router(Arc::clone(legacy_panel))),
                });
            };
            background.extend(shared_chat_jobs(directory, config, deps, entry, upstream)?);
            let proxy =
                crate::shared_chat::proxy::ChatProxy::new(upstream).map_err(anyhow::Error::msg)?;
            Ok(crate::assistants::Assistant {
                id: entry.id.clone(),
                title: entry.title.clone(),
                chat: Some(crate::shared_chat::proxy::router(Arc::new(proxy))),
                panel: Some(crate::hermes::router(start_panel(
                    deps,
                    upstream,
                    entry.agents,
                )?)),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let assistants = crate::assistants::Assistants::new(directory.default.clone(), list);
    Ok(Built {
        assistants,
        background,
    })
}

fn shared_chat_jobs(
    directory: &crate::assistants::Directory,
    config: &Config,
    deps: &Arc<Deps>,
    entry: &crate::assistants::Entry,
    upstream: &crate::assistants::Upstream,
) -> anyhow::Result<Vec<(&'static str, Background)>> {
    let own = instance_database(config, &entry.id);
    let legacy = std::path::PathBuf::from(&config.chat_db);
    let mut databases = vec![own.as_path()];
    if entry.id == directory.default {
        databases.push(legacy.as_path());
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
        let relay = crate::shared_chat::relay::PushRelay::new(upstream, entry.title.clone(), push)
            .map_err(anyhow::Error::msg)?;
        jobs.push((
            "chat-push-relay",
            Box::new(move |cancel| Box::pin(relay.run(cancel))),
        ));
    }
    Ok(jobs)
}
