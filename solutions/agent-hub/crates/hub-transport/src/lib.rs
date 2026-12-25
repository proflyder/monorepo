pub mod backoff;
pub mod channel;
pub mod dialer;
pub mod framed;
pub mod join_token;
pub mod link;
pub mod socket;
pub mod tls;
pub mod tunnel;

use hub_protocol::common::Signal;
use hub_protocol::key::NodeId;
use tokio::io::{AsyncRead, AsyncWrite};

pub trait ByteStream: AsyncRead + AsyncWrite + Send + Unpin + 'static {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin + 'static> ByteStream for T {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("the relay cannot be reached")]
    Unreachable,
    #[error("the relay does not reach the node")]
    NodeOffline,
    #[error("the tunnel is closed")]
    Closed,
}

pub trait Tunnel: Send + Sync + 'static {
    type Stream: ByteStream;

    fn accept(&self) -> impl Future<Output = Result<Self::Stream, TransportError>> + Send;

    fn send_signal(
        &self,
        signal: Signal,
    ) -> impl Future<Output = Result<(), TransportError>> + Send;
}

pub trait RelayDialer: Send + Sync + 'static {
    type Stream: ByteStream;

    fn dial(
        &self,
        node: &NodeId,
    ) -> impl Future<Output = Result<Self::Stream, TransportError>> + Send;
}
