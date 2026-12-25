use std::sync::Arc;
use std::time::Duration;

use hub_transport::link::LinkStream;
use hub_transport::socket;
use tokio::io::{AsyncWriteExt as _, copy_bidirectional_with_sizes};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::gate::Pass;
use crate::hello::{self, HelloError, UNRECOGNIZED_NAME_ALERT};
use crate::metrics::Metrics;
use crate::router::{Route, RouteError, Router};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const ALERT_TIMEOUT: Duration = Duration::from_secs(1);
const COPY_BUFFER: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
enum ClientError {
    #[error(transparent)]
    Hello(#[from] HelloError),
    #[error(transparent)]
    Route(#[from] RouteError),
    #[error("the ClientHello did not arrive in time")]
    Timeout,
}

impl ClientError {
    const fn result(self) -> &'static str {
        match self {
            Self::Hello(HelloError::Closed) => "closed",
            Self::Hello(HelloError::TooLarge) => "hello_too_large",
            Self::Hello(HelloError::Malformed) => "hello_malformed",
            Self::Hello(HelloError::Name) => "name",
            Self::Route(RouteError::Offline) => "offline",
            Self::Route(RouteError::NodeFull) => "node_full",
            Self::Route(RouteError::RelayFull) => "relay_full",
            Self::Timeout => "timeout",
        }
    }

    const fn is_answered(self) -> bool {
        matches!(self, Self::Route(_) | Self::Hello(HelloError::Name))
    }
}

pub struct ClientPort {
    pub router: Arc<Router>,
    pub metrics: Arc<Metrics>,
}

impl ClientPort {
    pub async fn serve(&self, mut stream: TcpStream, pass: Pass) {
        if socket::prepare(&stream).is_err() {
            return;
        }
        match self.route(&mut stream).await {
            Ok(route) => {
                drop(pass);
                self.metrics.client_stream("opened");
                splice(stream, route).await;
            }
            Err(error) => {
                self.metrics.client_stream(error.result());
                tracing::debug!(%error, "client refused");
                if error.is_answered() {
                    let answer = stream.write_all(&UNRECOGNIZED_NAME_ALERT);
                    let _ignored = timeout(ALERT_TIMEOUT, answer).await;
                }
            }
        }
    }

    async fn route(&self, stream: &mut TcpStream) -> Result<Route, ClientError> {
        let hello = timeout(HELLO_TIMEOUT, hello::read(stream))
            .await
            .map_err(|_| ClientError::Timeout)??;
        let mut route = self.router.open(&hello.node).await?;
        write_hello(&mut route.stream, &hello.bytes)
            .await
            .ok_or(RouteError::Offline)?;
        Ok(route)
    }
}

async fn write_hello(stream: &mut LinkStream, bytes: &[u8]) -> Option<()> {
    timeout(HELLO_TIMEOUT, stream.write_all(bytes))
        .await
        .ok()?
        .ok()
}

async fn splice(mut client: TcpStream, route: Route) {
    let Route {
        mut stream,
        permits,
    } = route;
    let copied =
        copy_bidirectional_with_sizes(&mut client, &mut stream, COPY_BUFFER, COPY_BUFFER).await;
    if let Err(error) = copied {
        tracing::debug!(kind = ?error.kind(), "client stream broke");
    }
    drop(permits);
}
