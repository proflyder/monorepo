use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, ensure};
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use home_runtime::{Supervisor, shutdown_signal};
use home_secret::Token;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tracing::{error, info, warn};

use crate::account::Account;
use crate::auth::{
    Access, FileTokenStore, OAuthSignIn, PairingCodes, PairingSocket, SignIn as _, TokenHandle,
    TokenKeeper,
};
use crate::clock::SystemClock;
use crate::config::{Common, Config, RunMode, Server};
use crate::guard::{GuardSocket, SignalUplink, TaskLink};
use crate::metrics::Metrics;
use crate::private_file::private_folder;
use crate::signals::{Feed, Quiet, SignalStore, ThreadCheck};
use crate::t3::{AccessToken, Credentials, Mode, Project, T3Client, Topic};
use crate::tasks::{Rules, RulesFile, TaskStore, Tasks};

const SHUTDOWN: Duration = Duration::from_secs(10);

pub async fn run(config: Config) -> anyhow::Result<()> {
    if let RunMode::Projects { server, issuer } = &config.mode {
        return projects(server, pairing(server, issuer.user()?)).await;
    }
    home_telemetry::TelemetryBuilder::new()
        .with_json()
        .init()
        .context("logging")?;
    let supervisor = Supervisor::new();
    match config.mode {
        RunMode::Signals { common, issuer } => {
            let pairing = pairing(&common.server, issuer.user()?);
            signals(&supervisor, &common, pairing, Quiet::default()).await?;
        }
        RunMode::Tasks {
            common,
            issuer,
            targets,
        } => {
            let owner = issuer.user()?;
            let pairing = pairing(&common.server, owner);
            tasks(
                &supervisor,
                &common,
                pairing,
                RulesFile::new(targets, owner),
            )
            .await?;
        }
        RunMode::Projects { .. } => {}
    }
    let token = supervisor.token();
    let failed = tokio::select! {
        () = shutdown_signal() => false,
        () = token.cancelled() => true,
    };
    let unfinished = supervisor.shutdown(SHUTDOWN).await;
    if !unfinished.is_empty() {
        warn!(?unfinished, "some parts did not stop in time");
    }
    ensure!(!failed, "a part of the adapter ended");
    Ok(())
}

fn pairing(server: &Server, issuer: Account) -> PairingSocket {
    PairingSocket::new(server.pairing_socket.clone(), issuer)
}

pub async fn signals(
    supervisor: &Supervisor,
    common: &Common,
    pairing: impl PairingCodes,
    quiet: Quiet,
) -> anyhow::Result<()> {
    let metrics = Metrics::new();
    let (t3, handle) = base(supervisor, common, pairing, Access::ReadOnly, &metrics).await?;
    let store = SignalStore::open(&common.state_dir.join("signals.db"))?;
    let store = Arc::new(store);
    let clock = Arc::new(SystemClock);
    let check = Arc::new(Notify::new());
    let queued = Arc::new(Notify::new());
    for topic in Topic::ALL {
        let feed = Feed {
            topic,
            events: Arc::clone(&t3),
            sessions: handle.subscribe(),
            store: Arc::clone(&store),
            clock: Arc::clone(&clock),
            metrics: metrics.clone(),
            quiet,
            check: Arc::clone(&check),
            queued: Arc::clone(&queued),
        };
        keep(supervisor, topic.as_str(), feed.run());
    }
    let comparison = ThreadCheck {
        threads: t3,
        store: Arc::clone(&store),
        clock: Arc::clone(&clock),
        metrics: metrics.clone(),
        wanted: Arc::clone(&check),
        queued: Arc::clone(&queued),
    };
    keep(supervisor, "thread check", comparison.run());
    let uplink = SignalUplink {
        socket: GuardSocket::new(common.guard_socket.clone(), common.guard_uid),
        store,
        clock,
        metrics,
        quiet,
        check,
        queued,
    };
    keep(supervisor, "signal uplink", uplink.run());
    info!("reporting signals");
    Ok(())
}

pub async fn tasks(
    supervisor: &Supervisor,
    common: &Common,
    pairing: impl PairingCodes,
    rules: impl Rules,
) -> anyhow::Result<()> {
    rules.read()?;
    let metrics = Metrics::new();
    let access = Access::UpTo(Mode::Auto);
    let (t3, _) = base(supervisor, common, pairing, access, &metrics).await?;
    let store = TaskStore::open(&common.state_dir.join("tasks.db"))?;
    let clock = Arc::new(SystemClock);
    let tasks = Arc::new(Tasks::new(t3, store, rules, clock, metrics.clone()));
    let watched = Arc::clone(&tasks);
    keep(
        supervisor,
        "task watch",
        async move { watched.watch().await },
    );
    let link = TaskLink {
        socket: GuardSocket::new(common.guard_socket.clone(), common.guard_uid),
        handler: tasks,
        metrics,
    };
    keep(supervisor, "task link", link.run());
    info!("accepting tasks");
    Ok(())
}

struct OneToken(Token);

impl Credentials for OneToken {
    fn current(&self) -> Option<AccessToken> {
        Some(AccessToken {
            secret: self.0.clone(),
            session: 0,
        })
    }

    fn reject(&self, _session: i64) {}
}

pub async fn list_projects(
    server: &Server,
    pairing: impl PairingCodes,
) -> anyhow::Result<Vec<Project>> {
    let sign_in = OAuthSignIn::new(server.t3_origin.clone(), Access::ReadOnly, pairing)?;
    let token = sign_in.sign_in().await?.token;
    let client = T3Client::new(server.t3_origin.clone(), OneToken(token.clone()))?;
    let projects = client.projects().await;
    sign_in.revoke(&token).await?;
    Ok(projects?)
}

async fn projects(server: &Server, pairing: impl PairingCodes) -> anyhow::Result<()> {
    let projects = list_projects(server, pairing).await?;
    println!("{}", serde_json::to_string(&projects)?);
    Ok(())
}

async fn base(
    supervisor: &Supervisor,
    common: &Common,
    pairing: impl PairingCodes,
    access: Access,
    metrics: &Metrics,
) -> anyhow::Result<(Arc<T3Client<TokenHandle>>, TokenHandle)> {
    private_folder(&common.state_dir).context("the state folder")?;
    if let Some(address) = common.metrics_addr {
        serve_metrics(supervisor, address, metrics.clone()).await?;
    }
    let sign_in = OAuthSignIn::new(common.server.t3_origin.clone(), access, pairing)?;
    let store = FileTokenStore::new(common.state_dir.join("token.json"));
    let (keeper, handle) = TokenKeeper::new(sign_in, store, SystemClock, metrics.clone());
    keep(supervisor, "token keeper", keeper.run());
    let client = T3Client::new(common.server.t3_origin.clone(), handle.clone())?;
    Ok((Arc::new(client), handle))
}

fn keep(
    supervisor: &Supervisor,
    name: &'static str,
    part: impl Future<Output = ()> + Send + 'static,
) {
    let stop = supervisor.token();
    supervisor.spawn(name, async move {
        tokio::select! {
            () = stop.cancelled() => {}
            () = part => {
                error!(name, "a part ended");
                stop.cancel();
            }
        }
    });
}

async fn serve_metrics(
    supervisor: &Supervisor,
    address: SocketAddr,
    metrics: Metrics,
) -> anyhow::Result<()> {
    ensure!(address.ip().is_loopback(), "metrics stay on loopback");
    let listener = TcpListener::bind(address).await.context("metrics")?;
    let router = Router::new()
        .route("/healthz", get(home_http::healthz))
        .route(
            "/metrics",
            get(move || {
                let text = metrics.render();
                async move { text.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR) }
            }),
        );
    let stop = supervisor.token();
    supervisor.spawn("metrics", async move {
        if let Err(error) = home_http::serve(listener, router, stop.clone()).await {
            error!(kind = ?error.kind(), "metrics ended");
            stop.cancel();
        }
    });
    Ok(())
}
