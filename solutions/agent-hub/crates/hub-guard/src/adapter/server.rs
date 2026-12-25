use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hub_protocol::key::{AppId, NodeId};
use hub_protocol::port::SignalSink;
use hub_transport::ByteStream;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::link::AdapterLinks;
use super::signals::{self, SignalDelivery};
use super::tasks;
use crate::access::TaskGrants;
use crate::config::{AdapterMode, NodeConfig};
use crate::metrics::Metrics;
use crate::platform::{self, LocalListener};

const ACCEPT_PAUSE: Duration = Duration::from_secs(1);

type Socket = (AppId, AdapterMode);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Account {
    uid: u32,
    gid: u32,
}

struct Running {
    account: Account,
    _stop: DropGuard,
}

pub struct AdapterServers<K> {
    directory: PathBuf,
    signals: Arc<SignalDelivery<K>>,
    links: Arc<AdapterLinks>,
    grants: watch::Receiver<TaskGrants>,
    running: BTreeMap<Socket, Running>,
}

impl<K: SignalSink> AdapterServers<K> {
    pub fn new(
        directory: PathBuf,
        node: NodeId,
        sink: K,
        links: Arc<AdapterLinks>,
        grants: watch::Receiver<TaskGrants>,
        metrics: Arc<Metrics>,
    ) -> Self {
        Self {
            directory,
            signals: Arc::new(SignalDelivery {
                node,
                sink,
                metrics,
            }),
            links,
            grants,
            running: BTreeMap::new(),
        }
    }

    pub fn reconcile(&mut self, config: &NodeConfig) -> bool {
        let wanted = wanted_sockets(config);
        let ended: Vec<Socket> = self
            .running
            .iter()
            .filter(|(socket, running)| wanted.get(*socket) != Some(&running.account))
            .map(|(socket, _)| socket.clone())
            .collect();
        for socket in ended {
            self.stop(&socket);
        }
        let missing: Vec<(Socket, Account)> = wanted
            .into_iter()
            .filter(|(socket, _)| !self.running.contains_key(socket))
            .collect();
        missing
            .into_iter()
            .fold(true, |complete, (socket, account)| {
                self.start(socket, account) && complete
            })
    }

    fn path(&self, (app, mode): &Socket) -> PathBuf {
        self.directory.join(mode.socket_name(app))
    }

    fn stop(&mut self, socket: &Socket) {
        self.running.remove(socket);
        if socket.1 == AdapterMode::Tasks {
            self.links.remove(&socket.0);
        }
        if let Err(error) = platform::remove(&self.path(socket)) {
            tracing::warn!(app = %socket.0, %error, "cannot remove an adapter socket");
        }
    }

    fn start(&mut self, socket: Socket, account: Account) -> bool {
        let listener = match LocalListener::for_group(&self.path(&socket), account.gid) {
            Ok(listener) => listener,
            Err(error) => {
                tracing::error!(app = %socket.0, mode = ?socket.1, %error, "cannot open an adapter socket");
                return false;
            }
        };
        let app = socket.0.clone();
        let stop = CancellationToken::new();
        let stopping = stop.clone();
        match socket.1 {
            AdapterMode::Signals => {
                let signals = self.signals.clone();
                let served = app.clone();
                let serve = move |stream| signals::serve(signals.clone(), served.clone(), stream);
                let listen = listen(listener, app, account.uid, serve);
                tokio::spawn(stopping.run_until_cancelled_owned(listen));
            }
            AdapterMode::Tasks => {
                let link = self.links.add(app.clone());
                let (served, grants) = (app.clone(), self.grants.clone());
                let serve = move |stream| {
                    tasks::serve(link.clone(), served.clone(), grants.clone(), stream)
                };
                let listen = listen(listener, app, account.uid, serve);
                tokio::spawn(stopping.run_until_cancelled_owned(listen));
            }
        }
        self.running.insert(
            socket,
            Running {
                account,
                _stop: stop.drop_guard(),
            },
        );
        true
    }
}

fn wanted_sockets(config: &NodeConfig) -> BTreeMap<Socket, Account> {
    let sockets = config.apps.iter().flat_map(|(id, app)| {
        app.adapter.iter().flat_map(move |adapter| {
            let account = Account {
                uid: adapter.uid,
                gid: adapter.gid,
            };
            adapter
                .modes
                .iter()
                .map(move |mode| ((id.clone(), *mode), account))
        })
    });
    sockets.collect()
}

async fn listen<F>(
    listener: LocalListener,
    app: AppId,
    uid: u32,
    serve: impl Fn(Box<dyn ByteStream>) -> F,
) where
    F: Future<Output = ()> + Send + 'static,
{
    let mut connection = JoinSet::new();
    loop {
        match listener.accept().await {
            Ok(local) if local.user != uid => {
                tracing::warn!(%app, user = local.user, "a foreign account called an adapter socket");
            }
            Ok(local) => {
                while connection.try_join_next().is_some() {}
                if connection.is_empty() {
                    connection.spawn(serve(local.stream));
                } else {
                    tracing::warn!(%app, "a second adapter connection is refused");
                }
            }
            Err(error) => {
                tracing::warn!(%app, %error, "an adapter socket failed");
                sleep(ACCEPT_PAUSE).await;
            }
        }
    }
}
