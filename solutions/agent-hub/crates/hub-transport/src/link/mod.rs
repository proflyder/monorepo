mod heartbeat;
mod node;
mod relay;
mod stream;

pub use node::NodeLink;
pub use relay::RelayLink;
pub use stream::{LinkReader, LinkStream, LinkWriter};

use std::time::Duration;

use http::Uri;

const STREAM_WINDOW: u32 = 128 * 1024;
const CONNECTION_WINDOW: u32 = 8 * 1024 * 1024;
const SEND_BUFFER: usize = 64 * 1024;
const MAX_HEADER_BYTES: u32 = 1024;
const OPEN_TIMEOUT: Duration = Duration::from_secs(3);

const CONTROL_AUTHORITY: &str = "control.hub.internal";
const CLIENT_AUTHORITY: &str = "stream.hub.internal";

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the link is gone")]
pub struct LinkClosed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Control,
    Client,
}

impl Purpose {
    fn uri(self) -> Uri {
        match self {
            Self::Control => Uri::from_static(CONTROL_AUTHORITY),
            Self::Client => Uri::from_static(CLIENT_AUTHORITY),
        }
    }

    fn of(uri: &Uri) -> Option<Self> {
        match uri.authority()?.as_str() {
            CONTROL_AUTHORITY => Some(Self::Control),
            CLIENT_AUTHORITY => Some(Self::Client),
            _ => None,
        }
    }
}
