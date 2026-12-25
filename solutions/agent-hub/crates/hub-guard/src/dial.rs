use std::io;
use std::sync::Arc;
use std::time::Duration;

use hub_protocol::key::AppId;
use hub_transport::ByteStream;
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::config::{Endpoint, LiveConfig};
use crate::platform;

const DIAL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DialError {
    #[error("the node has no such application")]
    Unknown,
    #[error("the application does not accept connections")]
    Unavailable,
}

pub trait AppDialer: Send + Sync + 'static {
    type Stream: ByteStream;

    fn dial(&self, app: &AppId) -> impl Future<Output = Result<Self::Stream, DialError>> + Send;
}

#[derive(Clone, Debug)]
pub struct LocalAppDialer(pub Arc<LiveConfig>);

impl AppDialer for LocalAppDialer {
    type Stream = Box<dyn ByteStream>;

    async fn dial(&self, app: &AppId) -> Result<Self::Stream, DialError> {
        let endpoint = self
            .0
            .current()
            .apps
            .get(app)
            .and_then(|app| app.endpoint.clone())
            .ok_or(DialError::Unknown)?;
        match timeout(DIAL_TIMEOUT, connect(&endpoint)).await {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(error)) => {
                tracing::warn!(%app, kind = ?error.kind(), "the application refused a connection");
                Err(DialError::Unavailable)
            }
            Err(_) => {
                tracing::warn!(%app, "the application did not answer in time");
                Err(DialError::Unavailable)
            }
        }
    }
}

async fn connect(endpoint: &Endpoint) -> io::Result<Box<dyn ByteStream>> {
    match endpoint {
        Endpoint::Tcp(address) => {
            let stream = TcpStream::connect(address).await?;
            stream.set_nodelay(true)?;
            Ok(Box::new(stream))
        }
        Endpoint::Unix(path) => platform::connect(path).await,
    }
}
