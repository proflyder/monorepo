use std::io;
use std::time::Duration;

use bytes::Bytes;
use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{ClientFrame, Denied, DenyCode, GuardFrame, OpenApp};
use hub_protocol::contract::{CHANNEL_VERSIONS, EXPORTER_BYTES};
use hub_protocol::frame::FrameError;
use hub_protocol::key::{AppId, PublicKey};
use hub_transport::channel::ChannelError;
use hub_transport::framed::{Framed, FramedError};
use hub_transport::tls::{Secured, TlsError};
use hub_transport::{ByteStream, TransportError};
use tokio::time::timeout;

pub const ANSWER_LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    #[error(transparent)]
    Channel(#[from] ChannelError),
    #[error("the connection to the node was interrupted")]
    Interrupted,
    #[error("the node refused the key of this device")]
    KeyRefused,
    #[error("the node did not answer in time")]
    Timeout,
    #[error("the node broke the protocol")]
    Protocol,
    #[error("only an assistant works without an approval key")]
    NoApprovalKey,
    #[error("{}", denial_text(*.0))]
    Denied(DenyCode),
}

impl CallError {
    #[must_use]
    pub const fn is_temporary(self) -> bool {
        matches!(
            self,
            Self::Interrupted
                | Self::Channel(ChannelError::Transport(
                    TransportError::Unreachable | TransportError::NodeOffline
                ))
        )
    }
}

impl From<FramedError> for CallError {
    fn from(error: FramedError) -> Self {
        match error {
            FramedError::Closed | FramedError::Frame(FrameError::Truncated) => Self::Interrupted,
            FramedError::Frame(_) => Self::Protocol,
            FramedError::Io(error) => error.into(),
        }
    }
}

impl From<io::Error> for CallError {
    fn from(error: io::Error) -> Self {
        match TlsError::from(error) {
            TlsError::Closed | TlsError::UnknownName => Self::Interrupted,
            TlsError::PeerRefused | TlsError::Handshake => Self::KeyRefused,
        }
    }
}

const fn denial_text(code: DenyCode) -> &'static str {
    match code {
        DenyCode::DENY_CODE_VERSION_UNSUPPORTED => "the node speaks another protocol version",
        DenyCode::DENY_CODE_NOT_ENROLLED => "this device is not enrolled at the node",
        DenyCode::DENY_CODE_ENROLMENT_REFUSED => {
            "the node refused the enrolment; the invite may be used, expired or not confirmed"
        }
        DenyCode::DENY_CODE_LOCKED => "the node is locked; unlock it on the node",
        DenyCode::DENY_CODE_NO_GRANT => "there is no open access; open it first",
        DenyCode::DENY_CODE_ROLE_FORBIDDEN => "the role of this device does not allow that",
        DenyCode::DENY_CODE_APP_UNKNOWN => "the node does not offer this application",
        DenyCode::DENY_CODE_APP_UNAVAILABLE => "the application does not run on the node",
        DenyCode::DENY_CODE_CLIENT_UNKNOWN => "the node does not know that client",
        DenyCode::DENY_CODE_DURATION_NOT_ALLOWED => "the node allows only a shorter time",
        DenyCode::DENY_CODE_CHALLENGE_INVALID => "the request expired before it was confirmed",
        DenyCode::DENY_CODE_SIGNATURE_INVALID => {
            "the node did not accept the confirmation; the approval key may have to be replaced"
        }
        DenyCode::DENY_CODE_RATE_LIMITED => "too many requests; try again later",
        DenyCode::DENY_CODE_LIMIT_REACHED => "the node reached a limit",
        DenyCode::DENY_CODE_AUDIT_UNAVAILABLE => "the node cannot write its log",
        _ => "the node refused the request",
    }
}

#[derive(Debug)]
pub struct AppStream<S> {
    pub stream: Secured<S>,
    pub early: Bytes,
    pub remaining_s: u32,
}

#[derive(Debug)]
pub struct Session<S> {
    framed: Framed<Secured<S>>,
    node_key: PublicKey,
    exporter: [u8; EXPORTER_BYTES],
    last_request: u64,
}

impl<S: ByteStream> Session<S> {
    #[must_use]
    pub fn new(stream: Secured<S>) -> Self {
        Self {
            node_key: stream.peer_key().clone(),
            exporter: *stream.exporter(),
            framed: Framed::new(stream),
            last_request: 0,
        }
    }

    #[must_use]
    pub const fn node_key(&self) -> &PublicKey {
        &self.node_key
    }

    #[must_use]
    pub const fn exporter(&self) -> &[u8; EXPORTER_BYTES] {
        &self.exporter
    }

    pub async fn call(&mut self, request: impl Into<Request>) -> Result<Response, CallError> {
        self.call_within(request, ANSWER_LIMIT).await
    }

    pub async fn call_within(
        &mut self,
        request: impl Into<Request>,
        limit: Duration,
    ) -> Result<Response, CallError> {
        timeout(limit, self.exchange(request.into()))
            .await
            .map_err(|_| CallError::Timeout)?
    }

    async fn exchange(&mut self, request: Request) -> Result<Response, CallError> {
        self.last_request += 1;
        let frame = ClientFrame {
            versions: Some(CHANNEL_VERSIONS.into()).into(),
            request_id: self.last_request,
            request: Some(request),
            ..ClientFrame::default()
        };
        self.framed.write(&frame).await?;
        let answer: GuardFrame = self.framed.read().await?;
        let (version, request_id) = (answer.version, answer.request_id);
        match answer.response.ok_or(CallError::Protocol)? {
            Response::Denied(denied) => Err(denial(&denied)),
            response if request_id == self.last_request && speaks(version) => Ok(response),
            _ => Err(CallError::Protocol),
        }
    }

    pub async fn open_app(mut self, app: &AppId) -> Result<AppStream<S>, CallError> {
        let request = OpenApp {
            app_id: app.to_string(),
            ..OpenApp::default()
        };
        let Response::Opened(opened) = self.call(request).await? else {
            return Err(CallError::Protocol);
        };
        let (stream, early) = self.framed.into_parts();
        Ok(AppStream {
            stream,
            early,
            remaining_s: opened.remaining_s,
        })
    }
}

fn denial(denied: &Denied) -> CallError {
    denied
        .code
        .as_known()
        .filter(|code| *code != DenyCode::DENY_CODE_UNSPECIFIED)
        .map_or(CallError::Protocol, CallError::Denied)
}

fn speaks(version: u32) -> bool {
    let answered = hub_protocol::common::VersionRange {
        min: version,
        max: version,
        ..Default::default()
    };
    CHANNEL_VERSIONS.negotiate(Some(&answered)).is_ok()
}
