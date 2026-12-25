use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use buffa::MessageField;
use hub_protocol::common::{Signal, SignalAck};
use hub_protocol::contract::TUNNEL_VERSIONS;
use hub_protocol::port::SignalSink;
use hub_protocol::tunnel::node_frame::Body as NodeBody;
use hub_protocol::tunnel::relay_frame::Body as RelayBody;
use hub_protocol::tunnel::{Drain, ErrorCode, NodeFrame, Ready, RelayFrame, RelayHello};
use hub_transport::framed::{Framed, FramedError};
use hub_transport::link::{LinkClosed, LinkStream, RelayLink};
use hub_transport::tls::{TlsError, TlsServer};
use hub_transport::{ByteStream, socket};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval, timeout};

use crate::admission::{Admission, Admitted, refusal};
use crate::gate::Pass;
use crate::metrics::Metrics;
use crate::router::{Command, Router, Session};
use crate::signals::{SignalBudget, forward_signal};
use crate::store::Store;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
const FAREWELL_TIMEOUT: Duration = Duration::from_secs(1);
const FINISH_TIMEOUT: Duration = Duration::from_secs(60);
const RECONCILE_INTERVAL: Duration = Duration::from_secs(5);
const PENDING_SIGNALS: usize = 16;

#[derive(Debug, thiserror::Error)]
enum TunnelError {
    #[error(transparent)]
    Tls(#[from] TlsError),
    #[error(transparent)]
    Link(#[from] LinkClosed),
    #[error(transparent)]
    Frame(#[from] FramedError),
    #[error("the node was refused")]
    Refused(ErrorCode),
    #[error("the node did not finish in time")]
    Timeout,
}

impl TunnelError {
    const fn result(&self) -> &'static str {
        match self {
            Self::Tls(_) => "tls",
            Self::Link(_) | Self::Frame(_) => "protocol",
            Self::Refused(ErrorCode::ERROR_CODE_JOIN_REQUIRED) => "join_required",
            Self::Refused(ErrorCode::ERROR_CODE_VERSION_UNSUPPORTED) => "version",
            Self::Refused(_) => "refused",
            Self::Timeout => "timeout",
        }
    }
}

type Control = Framed<LinkStream>;

struct Opened {
    admitted: Admitted,
    link: RelayLink,
    control: Control,
}

pub struct NodePort<S> {
    pub tls: TlsServer,
    pub admission: Admission,
    pub store: Arc<Store>,
    pub router: Arc<Router>,
    pub metrics: Arc<Metrics>,
    pub budget: SignalBudget,
    pub sink: S,
    pub streams_per_node: u32,
}

impl<S: SignalSink> NodePort<S> {
    pub async fn serve(&self, stream: TcpStream, pass: Pass) {
        if socket::prepare(&stream).is_err() {
            return;
        }
        let opened = timeout(HANDSHAKE_TIMEOUT, self.open(stream))
            .await
            .unwrap_or(Err(TunnelError::Timeout));
        match opened {
            Ok(opened) => {
                drop(pass);
                self.metrics.tunnel("ready");
                self.run(opened).await;
            }
            Err(error) => {
                self.metrics.tunnel(error.result());
                tracing::info!(%error, result = error.result(), "tunnel refused");
                pass.fail();
            }
        }
    }

    async fn open(&self, stream: impl ByteStream) -> Result<Opened, TunnelError> {
        let secured = self.tls.accept(stream).await?;
        let tunnel_key = secured.peer_key().digest();
        let exporter = *secured.exporter();
        let (link, control) = RelayLink::open(secured).await?;
        let mut control = Framed::new(control);
        let hello = RelayHello {
            versions: MessageField::some(TUNNEL_VERSIONS.into()),
            ..RelayHello::default()
        };
        send(&mut control, hello).await?;
        let hello = match control.read::<NodeFrame>().await?.body {
            Some(NodeBody::Hello(hello)) => hello,
            Some(NodeBody::Error(error)) => {
                let code = error.code.as_known();
                return Err(TunnelError::Refused(code.unwrap_or_default()));
            }
            Some(NodeBody::Signal(_)) | None => {
                let code = ErrorCode::ERROR_CODE_PROTOCOL_VIOLATION;
                return Err(refuse(&link, control, code).await);
            }
        };
        let admitted = self
            .admission
            .admit(&hello, tunnel_key, &exporter, SystemTime::now())
            .await;
        let admitted = match admitted {
            Ok(admitted) => admitted,
            Err(code) => return Err(refuse(&link, control, code).await),
        };
        let ready = Ready {
            version: admitted.version,
            max_streams: self.streams_per_node,
            ..Ready::default()
        };
        send(&mut control, ready).await?;
        Ok(Opened {
            admitted,
            link,
            control,
        })
    }

    async fn run(&self, opened: Opened) {
        let node = opened.admitted.node;
        let (session, replaced) = self.router.attach(node.clone(), opened.link);
        if replaced {
            self.metrics.tunnel_replaced();
            tracing::warn!(%node, "a second tunnel replaced the first");
        }
        tracing::info!(%node, "node is online");
        self.mark_seen(&session).await;
        let mut control = opened.control;
        let end = self.converse(&session, &mut control).await;
        self.router.detach(&session);
        self.mark_seen(&session).await;
        tracing::info!(%node, "node is offline");
        match end {
            Some(code) => {
                refuse(session.link(), control, code).await;
            }
            None => {
                let _expired = timeout(FINISH_TIMEOUT, session.link().closed()).await;
            }
        }
    }

    async fn converse(&self, session: &Arc<Session>, control: &mut Control) -> Option<ErrorCode> {
        let mut commands = session.commands();
        let (signals, waiting) = mpsc::channel(PENDING_SIGNALS);
        let (acks, mut delivered) = mpsc::channel(PENDING_SIGNALS);
        let forwarding = self.forward(session, waiting, acks);
        tokio::pin!(forwarding);
        loop {
            tokio::select! {
                frame = control.read::<NodeFrame>() => match frame.ok()?.body {
                    Some(NodeBody::Signal(signal)) => {
                        if signals.try_send(*signal).is_err() {
                            self.metrics.signal("dropped");
                        }
                    }
                    Some(NodeBody::Error(_)) => return None,
                    Some(NodeBody::Hello(_)) | None => {
                        return Some(ErrorCode::ERROR_CODE_PROTOCOL_VIOLATION);
                    }
                },
                Some(ack) = delivered.recv() => send(control, ack).await.ok()?,
                () = session.link().closed() => return None,
                () = &mut forwarding => return None,
                Ok(()) = commands.changed() => {
                    let command = *commands.borrow_and_update();
                    match command {
                        Command::Serve => {}
                        Command::Drain(grace) => {
                            let grace_s = u32::try_from(grace.as_secs()).unwrap_or(u32::MAX);
                            let drain = Drain { grace_s, ..Drain::default() };
                            send(control, drain).await.ok()?;
                        }
                        Command::Replaced => return Some(ErrorCode::ERROR_CODE_REPLACED),
                        Command::Removed => return Some(ErrorCode::ERROR_CODE_JOIN_REQUIRED),
                    }
                }
            }
        }
    }

    async fn forward(
        &self,
        session: &Session,
        mut waiting: mpsc::Receiver<Signal>,
        acks: mpsc::Sender<SignalAck>,
    ) {
        while let Some(signal) = waiting.recv().await {
            if !self.budget.spend(session.node()) {
                self.metrics.signal("limited");
                continue;
            }
            match forward_signal(session.node(), signal, &self.sink).await {
                Some(ack) => {
                    self.metrics.signal("delivered");
                    if acks.send(ack).await.is_err() {
                        return;
                    }
                }
                None => self.metrics.signal("undelivered"),
            }
        }
    }

    async fn mark_seen(&self, session: &Session) {
        if let Err(error) = self.store.seen(session.node(), SystemTime::now()).await {
            tracing::error!(%error, "the node registry failed");
        }
    }

    pub async fn reconcile(&self) {
        let mut ticks = interval(RECONCILE_INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            let sessions = self.router.sessions();
            let registered: HashSet<String> = match self.store.nodes().await {
                Ok(nodes) => nodes.into_iter().map(|record| record.node).collect(),
                Err(error) => {
                    tracing::error!(%error, "the node registry failed");
                    continue;
                }
            };
            self.metrics.registered(registered.len());
            for session in sessions {
                if !registered.contains(session.node().as_str()) {
                    session.command(Command::Removed);
                }
            }
        }
    }
}

async fn send(control: &mut Control, body: impl Into<RelayBody>) -> Result<(), FramedError> {
    let frame = RelayFrame {
        body: Some(body.into()),
        ..RelayFrame::default()
    };
    timeout(WRITE_TIMEOUT, control.write(&frame))
        .await
        .map_err(|_| FramedError::Closed)?
}

async fn refuse(link: &RelayLink, mut control: Control, code: ErrorCode) -> TunnelError {
    if send(&mut control, refusal(code)).await.is_ok() {
        let farewell = async {
            tokio::select! {
                () = link.closed() => {}
                _ = control.read::<NodeFrame>() => {}
            }
        };
        let _expired = timeout(FAREWELL_TIMEOUT, farewell).await;
    }
    TunnelError::Refused(code)
}
