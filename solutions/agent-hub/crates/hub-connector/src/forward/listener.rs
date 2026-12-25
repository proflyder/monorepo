use std::io;
use std::net::{SocketAddrV4, TcpListener as StdListener};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::stream::{reset, serve};
use super::{Gate, Observer, Refusal, Route};
use crate::channels::{Channels, RelayDialers};
use crate::owner::OwnerCheck;

const MAX_STREAMS_PER_ROUTE: usize = 64;
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BindError {
    #[error("the port is taken by another program")]
    Taken,
    #[error("this computer does not offer the loopback address")]
    NoAddress,
    #[error("the port cannot be opened")]
    Failed,
}

impl From<io::Error> for BindError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied => Self::Taken,
            io::ErrorKind::AddrNotAvailable => Self::NoAddress,
            _ => Self::Failed,
        }
    }
}

pub trait LoopbackBinder: Send + Sync + 'static {
    fn bind(&self, address: SocketAddrV4) -> io::Result<StdListener>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StdBinder;

impl LoopbackBinder for StdBinder {
    fn bind(&self, address: SocketAddrV4) -> io::Result<StdListener> {
        StdListener::bind(address)
    }
}

pub struct Forwarder<D> {
    channels: Arc<Channels<D>>,
    owner: Arc<dyn OwnerCheck>,
    binder: Arc<dyn LoopbackBinder>,
    observer: Arc<dyn Observer>,
    gate: Gate,
}

impl<D: RelayDialers> Forwarder<D> {
    #[must_use]
    pub fn new(
        channels: Arc<Channels<D>>,
        owner: Arc<dyn OwnerCheck>,
        binder: Arc<dyn LoopbackBinder>,
        observer: Arc<dyn Observer>,
    ) -> Self {
        Self {
            channels,
            owner,
            binder,
            observer,
            gate: Gate::default(),
        }
    }

    #[must_use]
    pub const fn gate(&self) -> &Gate {
        &self.gate
    }

    pub(super) fn channels(&self) -> &Channels<D> {
        &self.channels
    }

    pub(super) const fn owner(&self) -> &Arc<dyn OwnerCheck> {
        &self.owner
    }

    pub(super) fn report(&self, route: &Route, refusal: Refusal) {
        self.observer.refused(route, refusal);
    }

    pub fn bind(&self, route: &Route) -> Result<TcpListener, BindError> {
        if !route.address.ip().is_loopback() {
            return Err(BindError::NoAddress);
        }
        let listener = self.binder.bind(route.address)?;
        listener.set_nonblocking(true)?;
        Ok(TcpListener::from_std(listener)?)
    }

    pub async fn run(
        self: Arc<Self>,
        route: Arc<Route>,
        listener: TcpListener,
        stop: CancellationToken,
    ) {
        let slots = Arc::new(Semaphore::new(MAX_STREAMS_PER_ROUTE));
        let streams = TaskTracker::new();
        while let Some(accepted) = stop.run_until_cancelled(listener.accept()).await {
            let mut local = match accepted {
                Ok((local, _)) => local,
                Err(error) => {
                    tracing::debug!(%error, "a local connection was not accepted");
                    tokio::time::sleep(ACCEPT_PAUSE).await;
                    continue;
                }
            };
            let Some(access) = self.gate.pass() else {
                reset(&local);
                self.report(&route, Refusal::Suspended);
                continue;
            };
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                reset(&local);
                self.report(&route, Refusal::Busy);
                continue;
            };
            let (forwarder, route, stop) = (self.clone(), route.clone(), stop.clone());
            streams.spawn(async move {
                let _slot = slot;
                tokio::select! {
                    () = serve(&forwarder, &route, &mut local) => {}
                    () = stop.cancelled() => reset(&local),
                    () = access.cancelled() => reset(&local),
                }
            });
        }
        drop(listener);
        streams.close();
        streams.wait().await;
    }
}
