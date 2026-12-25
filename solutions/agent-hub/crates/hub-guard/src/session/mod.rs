mod places;
mod pump;
mod requests;
mod tasks;
pub mod wire;

use std::sync::Arc;
use std::time::Duration;

use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{ClientFrame, Denied, DenyCode, GuardFrame, Opened, PrepareEnrolment};
use hub_protocol::contract::{CHANNEL_VERSIONS, EXPORTER_BYTES};
use hub_protocol::key::{ClientId, PublicKey};
use hub_protocol::version::VersionError;
use hub_transport::ByteStream;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::access::{Access, PreparedKeys, Refusal, Registration, StreamLease};
use crate::adapter::AdapterLinks;
use crate::channel::{ChannelAcceptor, Secured};
use crate::dial::AppDialer;
use crate::metrics::{Metrics, Refused};
use crate::state::Client;

use places::{Place, Places};
use wire::{FrameChannel, WireError};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const MAX_HANDSHAKES: usize = 32;
const MAX_STRANGERS: usize = 16;

pub struct Sessions<D> {
    access: Arc<Access>,
    dialer: Arc<D>,
    adapters: Arc<AdapterLinks>,
    metrics: Arc<Metrics>,
    handshakes: Places,
    strangers: Places,
}

struct Registered {
    access: Arc<Access>,
    registration: Registration,
}

impl Registered {
    fn new(access: &Arc<Access>, client: &Client) -> Option<Self> {
        let registration = access.register(&client.id()).ok()?;
        Some(Self {
            access: access.clone(),
            registration,
        })
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        self.access.forget_connection(self.registration.id);
    }
}

enum Standing<'a> {
    Stranger(Option<Place<'a>>),
    Known(Registered),
}

impl Standing<'_> {
    fn keep(&mut self) {
        if let Self::Stranger(place) = self {
            *place = None;
        }
    }

    fn closed(&self) -> CancellationToken {
        match self {
            Self::Stranger(place) => place.as_ref().map(Place::token).unwrap_or_default(),
            Self::Known(known) => known.registration.token.clone(),
        }
    }
}

struct Opening<'a> {
    request_id: u64,
    lease: Box<StreamLease>,
    standing: Standing<'a>,
}

struct Session<'a, D, S> {
    sessions: &'a Sessions<D>,
    channel: FrameChannel<S>,
    peer: PublicKey,
    exporter: [u8; EXPORTER_BYTES],
    version: u32,
    prepared: Option<PreparedKeys>,
}

enum Next {
    Reply(Response),
    Last(Response),
    Stream(Box<StreamLease>),
}

async fn blocking<T: Send + 'static>(
    access: &Arc<Access>,
    work: impl FnOnce(&Arc<Access>) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    let access = access.clone();
    tokio::task::spawn_blocking(move || work(&access))
        .await
        .unwrap_or_else(|_| Err(DenyCode::DENY_CODE_INTERNAL.into()))
}

fn denied(refusal: Refusal) -> Response {
    Denied {
        code: refusal.code.into(),
        retry_after_s: refusal.retry_after_s,
        ..Denied::default()
    }
    .into()
}

impl<D: AppDialer> Sessions<D> {
    pub fn new(
        access: Arc<Access>,
        dialer: Arc<D>,
        adapters: Arc<AdapterLinks>,
        metrics: Arc<Metrics>,
    ) -> Self {
        Self {
            access,
            dialer,
            adapters,
            metrics,
            handshakes: Places::new(MAX_HANDSHAKES),
            strangers: Places::new(MAX_STRANGERS),
        }
    }

    pub async fn serve<S, A>(&self, acceptor: &A, raw: S)
    where
        S: ByteStream,
        A: ChannelAcceptor<S>,
    {
        let place = self.handshakes.take();
        let secured = tokio::select! {
            biased;
            secured = timeout(HANDSHAKE_TIMEOUT, acceptor.accept(raw)) => secured,
            () = place.lost() => {
                self.metrics.refused(Refused::Limit);
                return;
            }
        };
        drop(place);
        let Ok(Ok(Secured {
            stream,
            peer,
            exporter,
        })) = secured
        else {
            self.metrics.refused(Refused::Handshake);
            return;
        };
        let session = Session {
            sessions: self,
            channel: FrameChannel::new(stream),
            peer,
            exporter,
            version: 0,
            prepared: None,
        };
        session.run().await;
    }
}

impl<'a, D: AppDialer, S: ByteStream> Session<'a, D, S> {
    async fn run(mut self) {
        if let Some(opening) = self.converse().await {
            self.stream(opening).await;
        } else {
            self.channel.finish().await;
        }
    }

    async fn converse(&mut self) -> Option<Opening<'a>> {
        let Some(mut standing) = self.standing() else {
            self.sessions.metrics.refused(Refused::Limit);
            self.reply(0, denied(DenyCode::DENY_CODE_LIMIT_REACHED.into()))
                .await;
            return None;
        };
        let mut first = true;
        loop {
            let closed = standing.closed();
            let step = tokio::select! {
                biased;
                step = self.step(first, &mut standing) => step,
                () = closed.cancelled() => {
                    if matches!(standing, Standing::Stranger(Some(_))) {
                        self.sessions.metrics.refused(Refused::Limit);
                    }
                    return None;
                }
            };
            let (request_id, next) = step?;
            let enrolled = matches!(next, Next::Reply(Response::Enrolled(_)));
            first = false;
            match next {
                Next::Reply(response) => {
                    if !self.reply(request_id, response).await {
                        return None;
                    }
                }
                Next::Last(response) => {
                    self.reply(request_id, response).await;
                    return None;
                }
                Next::Stream(lease) => {
                    return Some(Opening {
                        request_id,
                        lease,
                        standing,
                    });
                }
            }
            if enrolled {
                standing = self.standing()?;
            }
        }
    }

    fn standing(&self) -> Option<Standing<'a>> {
        let access = &self.sessions.access;
        if let Some(client) = access.client(&self.peer) {
            return Registered::new(access, &client).map(Standing::Known);
        }
        Some(Standing::Stranger(Some(self.sessions.strangers.take())))
    }

    async fn step(&mut self, first: bool, standing: &mut Standing<'_>) -> Option<(u64, Next)> {
        let wait = if first {
            FIRST_FRAME_TIMEOUT
        } else {
            IDLE_TIMEOUT
        };
        let frame: ClientFrame = match self.channel.next(wait).await {
            Ok(frame) => frame,
            Err(WireError::Frame(_)) => {
                self.sessions.metrics.refused(Refused::Protocol);
                return Some((0, Next::Last(violation())));
            }
            Err(WireError::Closed | WireError::TimedOut) => return None,
        };
        let request_id = frame.request_id;
        if first && let Err(refused) = self.negotiate(&frame) {
            return Some((request_id, Next::Last(refused)));
        }
        let Some(request) = frame.request else {
            let refused = denied(DenyCode::DENY_CODE_REQUEST_UNSUPPORTED.into());
            return Some((request_id, Next::Last(refused)));
        };
        let next = match standing {
            Standing::Known(known) => {
                let registration = known.registration.clone();
                self.known(first, &registration, standing, request).await
            }
            Standing::Stranger(_) => self.stranger(standing, request).await,
        };
        Some((request_id, next))
    }

    fn negotiate(&mut self, frame: &ClientFrame) -> Result<(), Response> {
        match CHANNEL_VERSIONS.negotiate(frame.versions.as_option()) {
            Ok(version) => {
                self.version = version;
                Ok(())
            }
            Err(VersionError::Invalid) => Err(violation()),
            Err(VersionError::Unsupported { .. }) => Err(Denied {
                code: DenyCode::DENY_CODE_VERSION_UNSUPPORTED.into(),
                supported: hub_protocol::common::VersionRange::from(CHANNEL_VERSIONS).into(),
                ..Denied::default()
            }
            .into()),
        }
    }

    async fn reply(&mut self, request_id: u64, response: Response) -> bool {
        let frame = GuardFrame {
            version: self.version,
            request_id,
            response: Some(response),
            ..GuardFrame::default()
        };
        self.channel.send(&frame).await.is_ok()
    }

    async fn stream(mut self, opening: Opening<'_>) {
        let Opening {
            request_id,
            lease,
            standing,
        } = opening;
        let closed = standing.closed();
        let dialed = tokio::select! {
            biased;
            () = closed.cancelled() => return,
            dialed = self.sessions.dialer.dial(lease.app()) => dialed,
        };
        let Ok(app) = dialed else {
            let refused = lease.unavailable();
            self.reply(request_id, denied(refused)).await;
            self.channel.finish().await;
            return;
        };
        let lease = Arc::<StreamLease>::from(lease);
        let opening = lease.clone();
        match blocking(&self.sessions.access, move |_| opening.opened()).await {
            Ok(remaining_s) => {
                let opened = Opened {
                    remaining_s,
                    ..Opened::default()
                };
                if self.reply(request_id, opened.into()).await {
                    let (client, early) = self.channel.into_parts();
                    pump::pump(client, &early, app, &lease, &closed).await;
                }
            }
            Err(refusal) => {
                self.reply(request_id, denied(refusal)).await;
                self.channel.finish().await;
            }
        }
    }

    async fn stranger(&mut self, standing: &mut Standing<'_>, request: Request) -> Next {
        match request {
            Request::PrepareEnrolment(request) => self.prepare(&None, &request),
            Request::Enrol(request) => self.enrol(standing, None, *request).await,
            _ => {
                self.sessions.metrics.refused(Refused::NotEnrolled);
                Next::Last(denied(DenyCode::DENY_CODE_NOT_ENROLLED.into()))
            }
        }
    }

    fn prepare(&mut self, enrolled: &Option<ClientId>, request: &PrepareEnrolment) -> Next {
        if self.prepared.is_some() {
            return Next::Last(violation());
        }
        match self.sessions.access.commit_keys(enrolled, request) {
            Ok(prepared) => Next::Reply(self.prepared.insert(prepared).answer().into()),
            Err(refusal) => Next::Last(denied(refusal)),
        }
    }
}

fn violation() -> Response {
    denied(DenyCode::DENY_CODE_PROTOCOL_VIOLATION.into())
}
