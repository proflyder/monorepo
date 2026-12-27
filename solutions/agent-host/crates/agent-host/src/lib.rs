pub mod agents;
pub mod alert_relay;
pub mod api;
pub mod base;
pub mod bb_tools;
pub mod cards;
pub mod cli;
pub mod cli_rpc;
pub mod cli_stream;
pub mod compaction;
pub mod config;
pub mod connectors;
pub mod contract;
pub mod conversations;
pub mod egress;
pub mod fake;
pub mod helpers;
pub mod host;
pub mod isolation;
pub mod lenient;
pub mod local_commands;
pub mod login;
pub mod markup;
pub mod mcp_catalog;
pub mod outcomes;
pub mod overlay;
pub mod palette;
pub mod policy;
pub mod process;
pub mod reload;
pub mod runner;
pub mod runtime;
pub mod sessions;
pub mod smoke;
pub mod store;
pub mod telegram;
pub mod threads;
pub mod tool_hints;
pub mod tracks;
pub mod watch;
pub mod work_tools;
pub mod workspace;
pub mod writes;

use std::future::IntoFuture;
use std::sync::Arc;
use std::time::Duration;

const CONNECTION_DRAIN_LIMIT: Duration = Duration::from_secs(10);

pub use config::InstanceConfig;
pub use runner::{
    Capabilities, Event, FailureKind, McpAuth, QuotedMessage, Runner, RunnerError, SessionHandle,
    SessionId, SessionSpec, TurnInput, TurnStream, Usage,
};

pub fn build_runner(config: &InstanceConfig) -> Result<Arc<dyn Runner>, RunnerError> {
    match &config.runner {
        config::RunnerConfig::Fake => Ok(fake::FakeRunner::new()),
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

pub fn interactive_config(mut base: InstanceConfig) -> anyhow::Result<InstanceConfig> {
    base::load_secrets(&mut base).map_err(|error| anyhow::anyhow!(error))?;
    base.validate()?;
    let Some(workspace) = &base.workspace else {
        return Ok(base);
    };
    let root = config::workspace_dir(&base.state_dir);
    let available = root.join(".git").exists();
    let outcome = overlay::apply(
        &base,
        available.then_some(root.as_path()),
        &workspace.overlay,
    );
    if let overlay::OverlayState::Invalid(error) = &outcome.state {
        eprintln!("agent-host: workspace overlay ignored: {error}");
    }
    Ok(outcome.config)
}

pub struct Prepared {
    pub config: InstanceConfig,
    pub runtime: Arc<runtime::Runtime>,
    pub tokens: base::BuiltinTokens,
    pub config_source: Option<std::path::PathBuf>,
}

pub async fn prepare(config: InstanceConfig) -> anyhow::Result<Prepared> {
    let prepared = base::Base::load(config, base::BuiltinTokens::default())
        .map_err(|error| anyhow::anyhow!(error))?;
    if !prepared.skipped_secrets.is_empty() {
        eprintln!(
            "agent-host: secret keys not passed to the CLI: {}",
            prepared.skipped_secrets.join(", ")
        );
    }
    let base = &prepared.config;
    if let Some(process) = base.process() {
        helpers::verify(process, &base.state_dir)
            .await
            .map_err(|error| anyhow::anyhow!(error))?;
    }
    let workspace = base
        .workspace
        .as_ref()
        .map(|config| workspace::Workspace::from_env(config, &base.state_dir))
        .transpose()
        .map_err(|error| anyhow::anyhow!("workspace: {error}"))?;
    let config_source = base.source.clone();
    let tokens = prepared.tokens.clone();
    let (runtime, config) = runtime::Runtime::start(prepared, workspace).await;
    for skill in config.missing_skills() {
        eprintln!("agent-host: warning: enabled skill {skill} has no SKILL.md and is unavailable");
    }
    Ok(Prepared {
        config,
        runtime,
        tokens,
        config_source,
    })
}

fn local_api_url(listen: &str) -> String {
    let port = listen.rsplit_once(':').map_or(listen, |(_, port)| port);
    format!("http://127.0.0.1:{port}")
}

pub async fn compact_all(config: &InstanceConfig, dry_run: bool) -> anyhow::Result<String> {
    let api = config
        .api
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("instance config has no api block"))?;
    let key = env_value(&api.key_env)?;
    home_tls::install_crypto_provider();
    let response = reqwest::Client::new()
        .post(format!("{}/api/compaction/run", local_api_url(&api.listen)))
        .bearer_auth(key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::json!({ "dry_run": dry_run }).to_string())
        .send()
        .await
        .map_err(|error| anyhow::anyhow!("compaction request: {}", error.without_url()))?;
    let status = response.status();
    let body: serde_json::Value =
        serde_json::from_str(&response.text().await.unwrap_or_default()).unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("compaction request failed with {status}: {body}");
    }
    let assessments: Vec<compaction::Assessment> =
        serde_json::from_value(body["sessions"].clone())?;
    Ok(compaction::render(&assessments))
}

fn open_hub(config: &InstanceConfig) -> Option<Arc<dyn agent_work::WorkList>> {
    let directory = config.agents.hub_state_dir.as_ref()?;
    let opened = agent_work_hub::HubState::open(directory, config.agents.relay.as_deref())
        .and_then(|state| agent_work_hub::HubWork::open(&state));
    match opened {
        Ok(work) => Some(Arc::new(work)),
        Err(error) => {
            eprintln!(
                "{}",
                serde_json::json!({ "event": "agent_hub_not_ready", "error": error.to_string() })
            );
            None
        }
    }
}

pub async fn serve(
    config: InstanceConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let Prepared {
        config,
        runtime,
        tokens,
        config_source,
    } = prepare(config).await?;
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
    let mut spawner = None;
    if let (Some(bb), Some(token)) = (config.bb.clone(), tokens.agents) {
        let bridge = bb_tools::SshBridge::from_env(&bb).map_err(|error| anyhow::anyhow!(error))?;
        let threads =
            bb_tools::BbTools::with_lock(Arc::new(bridge), bb.defaults.clone(), bb.locked)
                .with_spawn(&config.bb_spawn);
        let tools = Arc::new(
            agents::Agents::new(threads, token)
                .with_hub(open_hub(&config), config.agents.target.clone())
                .starting_in(config.agents.backend)
                .with_titles(Arc::clone(&store)),
        );
        spawner = Some(Arc::clone(&tools));
        let listener = tokio::net::TcpListener::bind(&bb.listen).await?;
        let stopping = stop.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, tools.router())
                .with_graceful_shutdown(async move { stopping.cancelled().await })
                .await;
        });
    }
    let runner = build_runner(&config)?;
    let listener = tokio::net::TcpListener::bind(&api.listen).await?;
    let config = Arc::new(config);
    let host = Arc::new(
        host::Host::new(Arc::clone(&config), Arc::clone(&runner), store)
            .with_runtime(Arc::clone(&runtime)),
    );
    if let Some(tools) = spawner {
        let _first = host.agents.set(tools);
    }
    tokio::spawn(Arc::clone(&runtime).run(
        host.busy_turns(),
        runtime::RestartPolicy::default(),
        stop.clone(),
    ));
    let chat = conversations::open(&host)?;
    let watches = if config.watches.is_empty() {
        None
    } else {
        let watches =
            watch::Watches::start(Arc::clone(&host), Arc::clone(&chat), watch::system_clock())?;
        if let Some(token) = tokens.watches {
            watches.set_tool_token(token);
        }
        let _first = host.watches.set(Arc::clone(&watches));
        Some(watches)
    };
    let tracks = match (&config.tracks, tokens.tracks) {
        (Some(settings), Some(token)) => {
            let tracks = tracks::Tracks::start(
                Arc::clone(&host),
                Arc::clone(&chat),
                token,
                watch::system_clock(),
            )?;
            let _first = host.tracks.set(Arc::clone(&tracks));
            if let Some(bb) = &config.bb {
                Arc::clone(&tracks)
                    .spawn_monitor(Duration::from_secs(bb.monitor_interval_s), stop.clone());
            }
            let listener = tokio::net::TcpListener::bind(&settings.listen).await?;
            let router = Arc::clone(&tracks).router();
            let stopping = stop.clone();
            tokio::spawn(async move {
                let _ = axum::serve(listener, router)
                    .with_graceful_shutdown(async move { stopping.cancelled().await })
                    .await;
            });
            Some(tracks)
        }
        _ => None,
    };
    conversations::retire_orphans(&config, &chat);
    let restart = runtime.restart_token();
    if let Some(telegram) = config.telegram.clone() {
        let token = env_value(&telegram.token_env)?;
        let owner: i64 = env_value(&telegram.owner_id_env)?.parse().map_err(|_| {
            anyhow::anyhow!(
                "{} must hold exactly one numeric user id",
                telegram.owner_id_env
            )
        })?;
        let poll_timeout = Duration::from_secs(telegram.poll_timeout_s);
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
        let runner_commands = host.runner.commands(&telegram.channel);
        let mut menu = telegram::menu_commands(
            &runner_commands
                .iter()
                .map(|command| (command.name.clone(), command.description.clone()))
                .collect::<Vec<_>>(),
            &config.skill_commands(&telegram.channel),
        );
        if watches.is_some() {
            menu.push(("run".to_owned(), watch::text::RUN_COMMAND_TEXT.to_owned()));
            menu.push(("watch".to_owned(), watch::text::COMMAND_TEXT.to_owned()));
        }
        if tracks.is_some() {
            menu.push(("sync".to_owned(), tracks::text::COMMAND_TEXT.to_owned()));
        }
        for entry in local_commands::menu(&config) {
            if !menu.iter().any(|(name, _)| *name == entry.0) {
                menu.push(entry);
            }
        }
        let mut bot = telegram::TelegramBot::new(
            client,
            Arc::clone(&host),
            Arc::clone(&chat),
            telegram::BotOptions {
                owner,
                channel: telegram.channel.clone(),
                commands: menu,
                runner_commands: runner_commands
                    .iter()
                    .map(|command| command.name.clone())
                    .collect(),
                quote_context,
                poll_timeout,
                edit_interval: Duration::from_millis(telegram.edit_interval_ms),
            },
        );
        let threads = threads::Threads::new(bot.client(), Arc::clone(&host.store));
        let _ = host.threads.set(Arc::clone(&threads));
        if let Some(alerts) = &config.chat.alerts {
            let relay = alert_relay::AlertRelay::new(
                Arc::clone(&host.store),
                Arc::new(telegram::TelegramDelivery::new(bot.client(), owner)),
                owner,
                alerts.telegram_chat.clone(),
                Some(Arc::clone(&threads)),
            );
            let _ = host.alerts.set(Arc::clone(&relay));
            let checked = Arc::clone(&relay);
            tokio::spawn(async move { checked.check().await });
            relay.spawn(&chat, stop.clone());
        }
        if let Some(watches) = &watches {
            watches.set_delivery(Arc::new(telegram::TelegramDelivery::new(
                bot.client(),
                owner,
            )));
            let checked = Arc::clone(watches);
            tokio::spawn(async move { checked.check_targets().await });
            bot = bot.with_watches(Arc::clone(watches));
        }
        if let Some(tracks) = &tracks {
            tracks.set_delivery(Arc::new(telegram::TelegramDelivery::new(
                bot.client(),
                owner,
            )));
            bot = bot.with_tracks(Arc::clone(tracks));
        }
        tokio::spawn(bot.run(stop.clone()));
        let notifier_client = Arc::new(telegram::TelegramClient::new(
            &telegram.api_url,
            &token,
            proxy.as_deref(),
            poll_timeout,
        )?);
        let notifier: runtime::Notifier = Arc::new(move |text: String| {
            let client = Arc::clone(&notifier_client);
            Box::pin(async move {
                if let Err(error) = client.send_message(owner, &text, None).await {
                    eprintln!("agent-host: owner notification failed: {error}");
                }
            })
        });
        runtime.set_notifier(notifier).await;
    }
    cards::Actions::new(Arc::clone(&host), Arc::clone(&chat)).resume_sends();
    if let Some(watches) = &watches {
        watches.spawn(&stop);
    }
    if let Some(path) = config_source {
        let reload = reload::ConfigReload::new(
            Arc::clone(&host),
            path,
            watch::system_clock(),
            runtime.restart_token(),
        );
        let _first = host.reload.set(Arc::clone(&reload));
        tokio::spawn(reload.run(stop.clone()));
    }
    let compactor = compaction::Compactor::new(Arc::clone(&host));
    let _first = host.compactor.set(Arc::clone(&compactor));
    compactor.spawn(&stop);
    let state = api::ApiState::with_chat(host, api, key, chat);
    let stopping = stop.clone();
    let server = axum::serve(listener, api::router(state))
        .with_graceful_shutdown(async move {
            tokio::select! {
                () = shutdown => {}
                () = restart.cancelled() => {}
            }
            stopping.cancel();
        })
        .into_future();
    let drained = stop.clone();
    tokio::select! {
        served = server => served?,
        () = async move {
            drained.cancelled().await;
            tokio::time::sleep(CONNECTION_DRAIN_LIMIT).await;
        } => eprintln!(
            "agent-host: open API connections did not close within {}s; exiting anyway",
            CONNECTION_DRAIN_LIMIT.as_secs()
        ),
    }
    stop.cancel();
    runner.shutdown().await;
    Ok(())
}
