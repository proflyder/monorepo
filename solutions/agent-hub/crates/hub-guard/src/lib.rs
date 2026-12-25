use hub_protocol::key::AppId;
use hub_transport::ByteStream;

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
