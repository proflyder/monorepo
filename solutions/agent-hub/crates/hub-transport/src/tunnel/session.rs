use std::sync::Arc;
use std::time::Duration;

use buffa::MessageField;
use hub_identity::join::prove;
use hub_identity::signer::Signer;
use hub_protocol::contract::{EXPORTER_BYTES, TUNNEL_VERSIONS};
use hub_protocol::key::{KeyDigest, NodeId};
use hub_protocol::tunnel::node_frame::Body as NodeBody;
use hub_protocol::tunnel::relay_frame::Body as RelayBody;
use hub_protocol::tunnel::{Error, ErrorCode, NodeFrame, NodeHello, RelayFrame};
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::outbox::{Outgoing, Unacknowledged};
use crate::dialer;
use crate::framed::{Framed, FramedError};
use crate::join_token::JoinToken;
use crate::link::{LinkClosed, LinkStream, NodeLink};
use crate::tls::{TlsClient, TlsError};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
const FAREWELL_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_GRACE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionError {
    Lost,
    WrongRelay,
    Refused {
        code: ErrorCode,
        retry_after: Duration,
    },
}

impl From<FramedError> for SessionError {
    fn from(_: FramedError) -> Self {
        Self::Lost
    }
}

impl From<LinkClosed> for SessionError {
    fn from(_: LinkClosed) -> Self {
        Self::Lost
    }
}

impl From<TlsError> for SessionError {
    fn from(error: TlsError) -> Self {
        match error {
            TlsError::PeerRefused => Self::WrongRelay,
            TlsError::UnknownName | TlsError::Closed | TlsError::Handshake => Self::Lost,
        }
    }
}

impl From<&Error> for SessionError {
    fn from(error: &Error) -> Self {
        Self::Refused {
            code: error
                .code
                .as_known()
                .unwrap_or(ErrorCode::ERROR_CODE_INTERNAL),
            retry_after: Duration::from_secs(error.retry_after_s.into()),
        }
    }
}

pub(super) struct Handshake<N> {
    pub(super) address: String,
    pub(super) tls: TlsClient,
    pub(super) node: NodeId,
    pub(super) node_key: Arc<N>,
    pub(super) tunnel_key: KeyDigest,
    pub(super) join: Option<JoinToken>,
    pub(super) max_streams: u32,
}

impl<N: Signer> Handshake<N> {
    pub(super) async fn connect(&self) -> Result<Session, SessionError> {
        let stream = dialer::connect(&self.address, CONNECT_TIMEOUT)
            .await
            .ok_or(SessionError::Lost)?;
        timeout(HANDSHAKE_TIMEOUT, async {
            let secured = self.tls.connect(stream).await?;
            let exporter = *secured.exporter();
            let (link, control) = NodeLink::accept(secured, self.max_streams).await?;
            let mut control = Framed::new(control);
            self.greet(&mut control, &exporter).await?;
            Ok(Session {
                link,
                control,
                unacknowledged: Unacknowledged::default(),
            })
        })
        .await
        .map_err(|_| SessionError::Lost)?
    }

    async fn greet(
        &self,
        control: &mut Framed<LinkStream>,
        exporter: &[u8; EXPORTER_BYTES],
    ) -> Result<(), SessionError> {
        let RelayBody::Hello(hello) = receive(control).await? else {
            return Err(SessionError::Lost);
        };
        if TUNNEL_VERSIONS
            .negotiate(hello.versions.as_option())
            .is_err()
        {
            let refusal = version_refusal();
            send(control, refusal.clone()).await?;
            let _answer = timeout(FAREWELL_TIMEOUT, receive(control)).await;
            return Err(SessionError::from(&refusal));
        }
        let join = match &self.join {
            Some(token) => MessageField::some(
                prove(
                    self.node_key.as_ref(),
                    self.tunnel_key,
                    token.as_bytes(),
                    exporter,
                )
                .map_err(|_| SessionError::Lost)?,
            ),
            None => MessageField::none(),
        };
        let hello = NodeHello {
            versions: MessageField::some(TUNNEL_VERSIONS.into()),
            node_id: self.node.to_string(),
            join,
            ..NodeHello::default()
        };
        send(control, hello).await?;
        match receive(control).await? {
            RelayBody::Ready(_) => Ok(()),
            RelayBody::Error(error) => Err(SessionError::from(error.as_ref())),
            _ => Err(SessionError::Lost),
        }
    }
}

fn version_refusal() -> Error {
    Error {
        code: ErrorCode::ERROR_CODE_VERSION_UNSUPPORTED.into(),
        supported: MessageField::some(TUNNEL_VERSIONS.into()),
        ..Error::default()
    }
}

async fn receive(control: &mut Framed<LinkStream>) -> Result<RelayBody, SessionError> {
    let frame: RelayFrame = control.read().await?;
    frame.body.ok_or(SessionError::Lost)
}

async fn send(
    control: &mut Framed<LinkStream>,
    body: impl Into<NodeBody>,
) -> Result<(), SessionError> {
    let frame = NodeFrame {
        body: Some(body.into()),
        ..NodeFrame::default()
    };
    timeout(WRITE_TIMEOUT, control.write(&frame))
        .await
        .map_err(|_| SessionError::Lost)?
        .map_err(Into::into)
}

pub(super) struct Session {
    link: NodeLink,
    control: Framed<LinkStream>,
    unacknowledged: Unacknowledged,
}

impl Session {
    pub(super) async fn until_drained(
        &mut self,
        streams: &mpsc::Sender<LinkStream>,
        signals: &mut mpsc::Receiver<Outgoing>,
    ) -> Result<Duration, SessionError> {
        loop {
            tokio::select! {
                stream = self.link.stream() => forward(stream?, streams),
                body = receive(&mut self.control) => match body? {
                    RelayBody::SignalAck(ack) => self.unacknowledged.settle(&ack),
                    RelayBody::Drain(drain) => {
                        return Ok(Duration::from_secs(drain.grace_s.into()).min(MAX_GRACE));
                    }
                    RelayBody::Error(error) => return Err(SessionError::from(error.as_ref())),
                    RelayBody::Hello(_) | RelayBody::Ready(_) => return Err(SessionError::Lost),
                },
                Some(outgoing) = signals.recv() => {
                    if let Some(signal) = self.unacknowledged.admit(outgoing) {
                        send(&mut self.control, signal).await?;
                    }
                }
            }
        }
    }

    pub(super) async fn finish(self, streams: mpsc::Sender<LinkStream>) {
        let Self {
            mut link, control, ..
        } = self;
        link.finish();
        drop(control);
        while let Ok(stream) = link.stream().await {
            forward(stream, &streams);
        }
    }
}

fn forward(stream: LinkStream, streams: &mpsc::Sender<LinkStream>) {
    if let Err(refused) = streams.try_send(stream) {
        refused.into_inner().reset();
    }
}
