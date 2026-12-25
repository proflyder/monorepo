use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, bail};
use data_encoding::HEXLOWER;
use home_runtime::shutdown_signal;
use home_secret::Token;
use home_telemetry::TelemetryBuilder;
use hub_identity::signer::Signer as _;
use hub_protocol::key::NodeId;
use hub_transport::join_token::JoinToken;
use reqwest::Url;
use sha2::{Digest as _, Sha256};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::config::{
    Command, HttpArgs, KeyCommand, NodeCommand, PUSH_TOKEN, ServeArgs, TokenCommand,
};
use crate::health::{self, Health};
use crate::key::RelayKey;
use crate::metrics::Metrics;
use crate::relay::{Relay, RelayLimits};
use crate::signals::{HttpSink, PushSink};
use crate::store::{Store, TOKEN_LIFETIME};

pub async fn run(command: Command) -> anyhow::Result<()> {
    match command {
        Command::Serve(args) => serve(*args).await,
        Command::Healthcheck(args) => healthcheck(&args).await,
        Command::Token(TokenCommand::Create(args)) => create_token(&args.state).await,
        Command::Node(NodeCommand::List(args)) => list_nodes(&args.state).await,
        Command::Node(NodeCommand::Remove { node, state }) => {
            remove_node(&state.state, &node).await
        }
        Command::Key(KeyCommand::Show(args)) => show_key(&args.key_file),
    }
}

async fn serve(args: ServeArgs) -> anyhow::Result<()> {
    TelemetryBuilder::new()
        .with_json()
        .init()
        .context("telemetry")?;
    let key = Arc::new(RelayKey::from_file(&args.key.key_file)?);
    let store = Arc::new(Store::open(&args.state.state).context("node registry")?);
    let metrics = Arc::new(Metrics::default());
    let limits = RelayLimits {
        nodes: args.max_nodes,
        streams: args.max_streams,
        streams_per_node: args.max_streams_per_node,
        ..RelayLimits::default()
    };
    let relay = Relay::new(
        key,
        store.clone(),
        push_sink(args.push_url)?,
        limits,
        metrics.clone(),
    )?;
    let relay = Arc::new(relay);
    let http = bind("http", args.http.http_listen).await?;
    let nodes = bind("node", args.node_listen).await?;
    let clients = bind("client", args.client_listen).await?;
    relay.start(nodes, clients);
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "relay is listening");

    let stop = CancellationToken::new();
    let router = health::router(Health {
        relay: relay.clone(),
        store,
        metrics,
    });
    let mut server = tokio::spawn(home_http::serve(http, router, stop.clone()));
    let failed = tokio::select! {
        served = &mut server => Some(served),
        () = shutdown_signal() => None,
    };
    relay
        .shutdown(Duration::from_secs(args.drain_seconds))
        .await;
    stop.cancel();
    let served = match failed {
        Some(served) => served,
        None => server.await,
    };
    served.context("http task")?.context("http server")?;
    tracing::info!("relay stopped");
    Ok(())
}

async fn bind(port: &'static str, address: std::net::SocketAddr) -> anyhow::Result<TcpListener> {
    TcpListener::bind(address)
        .await
        .with_context(|| format!("bind the {port} port {address}"))
}

fn push_sink(url: Option<Url>) -> anyhow::Result<PushSink> {
    let Some(url) = url else {
        tracing::warn!("no push service is configured, signals stay on the nodes");
        return Ok(PushSink::Disabled);
    };
    let token = home_config::secret_from_env(PUSH_TOKEN)?;
    let sink = HttpSink::new(url, Token::new(token.expose()))?;
    Ok(PushSink::Http(sink))
}

async fn healthcheck(args: &HttpArgs) -> anyhow::Result<()> {
    let url =
        home_probe::loopback_url(&args.http_listen.to_string()).map_err(anyhow::Error::msg)?;
    home_probe::probe(&format!("{url}/healthz"), home_probe::TIMEOUT)
        .await
        .map_err(anyhow::Error::msg)
}

async fn create_token(state: &Path) -> anyhow::Result<()> {
    let store = Store::open(state).context("node registry")?;
    let token = JoinToken::generate();
    let digest = Sha256::digest(token.as_bytes()).into();
    if !store.add_token(digest, SystemTime::now()).await? {
        bail!("too many join tokens are open, wait until one expires");
    }
    println!("{}", *token.to_text());
    eprintln!("valid once, for {} minutes", TOKEN_LIFETIME.as_secs() / 60);
    Ok(())
}

async fn list_nodes(state: &Path) -> anyhow::Result<()> {
    let store = Store::open(state).context("node registry")?;
    for record in store.nodes().await? {
        println!(
            "{} joined={} seen={}",
            record.node, record.joined_unix, record.seen_unix
        );
    }
    Ok(())
}

async fn remove_node(state: &Path, node: &NodeId) -> anyhow::Result<()> {
    let store = Store::open(state).context("node registry")?;
    if !store.remove(node).await? {
        bail!("the node is not registered");
    }
    Ok(())
}

fn show_key(path: &Path) -> anyhow::Result<()> {
    let key = RelayKey::from_file(path)?;
    println!("{}", HEXLOWER.encode(key.public_key().digest().as_bytes()));
    Ok(())
}
