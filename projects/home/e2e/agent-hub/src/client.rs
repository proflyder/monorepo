use std::net::SocketAddr;
use std::sync::Arc;

use hub_guard::control::{Command, RoleName};
use hub_identity::signer::{ApprovalSigner as _, Signer as _};
use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    Challenge, ChallengeRequest, ClientFrame, DenyCode, Enrol, GrantAction, GuardFrame, OpenApp,
    PrepareEnrolment, SignedEnvelope,
};
use hub_protocol::contract::{CHANNEL_VERSIONS, GRANT_PAYLOAD_TYPE};
use hub_protocol::enrolment::EnrolmentKeys;
use hub_protocol::frame;
use hub_protocol::key::{ClientId, KeyDigest, NodeId, PublicKey};
use hub_testing::{TestApproval, signer};
use hub_transport::ByteStream;
use hub_transport::framed::Framed;
use hub_transport::tls::{CHANNEL, PinnedKey, Secured, TlsClient, TlsError, TlsIdentity};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use crate::{PATIENCE, in_time};

pub const APP: &str = "terminal";
pub const OTHER_APP: &str = "notes";
pub const TASKS: &str = "tasks";

#[derive(Clone)]
pub struct Device {
    pub seed: u8,
    pub role: RoleName,
    pub apps: &'static [&'static str],
    pub approval: Option<TestApproval>,
}

#[must_use]
pub fn phone() -> Device {
    Device {
        seed: 1,
        role: RoleName::Owner,
        apps: &[APP, OTHER_APP],
        approval: Some(TestApproval::ecdsa(101)),
    }
}

#[must_use]
pub fn laptop() -> Device {
    Device {
        seed: 2,
        role: RoleName::Owner,
        apps: &[APP],
        approval: Some(TestApproval::webauthn(102)),
    }
}

#[must_use]
pub fn viewer() -> Device {
    Device {
        seed: 3,
        role: RoleName::Viewer,
        apps: &[APP],
        approval: Some(TestApproval::ecdsa(103)),
    }
}

#[must_use]
pub const fn assistant(seed: u8) -> Device {
    Device {
        seed,
        role: RoleName::Assistant,
        apps: &[TASKS],
        approval: None,
    }
}

impl Device {
    #[must_use]
    pub fn id(&self) -> ClientId {
        signer(self.seed).public_key().digest().into()
    }

    #[must_use]
    pub fn enrol_command(&self) -> Command {
        Command::Enrol {
            name: format!("device-{}", self.seed),
            role: self.role,
            apps: self.apps.iter().map(|app| (*app).to_owned()).collect(),
            require_attestation: false,
        }
    }

    #[must_use]
    pub fn enrol_request(&self, secret: &[u8]) -> Enrol {
        let approval = self.approval.as_ref().map(|key| key.key().to_message());
        Enrol {
            secret: secret.to_vec(),
            approval_key: approval.into(),
            ..Enrol::default()
        }
    }

    #[must_use]
    pub fn wish(&self, action: GrantAction, app: &str, duration_s: u32) -> ChallengeRequest {
        ChallengeRequest {
            action: action.into(),
            target_client_id: self.id().to_string(),
            app_id: app.to_owned(),
            duration_s,
            ..ChallengeRequest::default()
        }
    }

    #[must_use]
    pub fn opening(&self, duration_s: u32) -> ChallengeRequest {
        self.wish(GrantAction::GRANT_ACTION_OPEN, self.apps[0], duration_s)
    }

    #[must_use]
    pub fn lasting(&self, app: &str) -> ChallengeRequest {
        ChallengeRequest {
            until_revoked: true,
            ..self.wish(GrantAction::GRANT_ACTION_OPEN, app, 0)
        }
    }

    #[must_use]
    pub fn revoking(&self) -> ChallengeRequest {
        self.wish(GrantAction::GRANT_ACTION_REVOKE_CLIENT, "", 0)
    }

    #[must_use]
    pub fn sign(&self, statement: &[u8]) -> SignedEnvelope {
        let key = self.approval.as_ref().expect("approval key");
        key.sign(GRANT_PAYLOAD_TYPE, statement).expect("signed")
    }

    pub async fn dial(&self, relay: SocketAddr, node: KeyDigest) -> Channel<TcpStream> {
        let stream = TcpStream::connect(relay).await.expect("relay");
        self.secure(stream, node).await.expect("handshake")
    }

    pub async fn try_dial(&self, relay: SocketAddr, node: KeyDigest) -> Option<Channel<TcpStream>> {
        let stream = TcpStream::connect(relay).await.ok()?;
        self.secure(stream, node).await.ok()
    }

    pub async fn secure<S: ByteStream>(
        &self,
        stream: S,
        node: KeyDigest,
    ) -> Result<Channel<S>, TlsError> {
        let identity = TlsIdentity::new(Arc::new(signer(self.seed))).expect("identity");
        let tls = TlsClient::new(CHANNEL, &identity, Arc::new(PinnedKey(node))).expect("client");
        let secured = in_time("a handshake", tls.connect_to(&node.into(), stream)).await?;
        Ok(Channel::new(secured))
    }
}

pub struct Channel<S> {
    framed: Framed<Secured<S>>,
    node_key: PublicKey,
    last_request: u64,
}

#[must_use]
pub fn client_frame(request: impl Into<Request>) -> ClientFrame {
    ClientFrame {
        versions: hub_protocol::common::VersionRange::from(CHANNEL_VERSIONS).into(),
        request_id: 1,
        request: Some(request.into()),
        ..ClientFrame::default()
    }
}

#[must_use]
pub fn open_app(app: &str) -> OpenApp {
    OpenApp {
        app_id: app.to_owned(),
        ..OpenApp::default()
    }
}

#[must_use]
pub fn denial(response: &Response) -> DenyCode {
    match response {
        Response::Denied(denied) => denied.code.as_known().expect("a known code"),
        response => panic!("not refused: {response:?}"),
    }
}

impl<S: ByteStream> Channel<S> {
    #[must_use]
    pub fn new(stream: Secured<S>) -> Self {
        Self {
            node_key: stream.peer_key().clone(),
            framed: Framed::new(stream),
            last_request: 0,
        }
    }

    pub async fn send(&mut self, request: impl Into<Request>) {
        self.last_request += 1;
        let frame = ClientFrame {
            request_id: self.last_request,
            ..client_frame(request)
        };
        self.framed.write(&frame).await.expect("sent");
    }

    pub async fn frame(&mut self) -> Option<GuardFrame> {
        in_time("an answer", self.framed.read()).await.ok()
    }

    pub async fn receive(&mut self) -> Response {
        let frame = self.frame().await.expect("a frame");
        assert_eq!(frame.request_id, self.last_request);
        frame.response.expect("a response")
    }

    pub async fn ask(&mut self, request: impl Into<Request>) -> Response {
        self.send(request).await;
        self.receive().await
    }

    pub async fn refused(&mut self, request: impl Into<Request>) -> DenyCode {
        denial(&self.ask(request).await)
    }

    pub async fn prepare(&mut self, device: &Device) -> String {
        let channel = signer(device.seed).public_key().clone();
        let node_key = self.node_key.clone();
        let keys = EnrolmentKeys {
            node: &node_key,
            channel: &channel,
            approval: device
                .approval
                .as_ref()
                .map(|approval| approval.key().public_key()),
        };
        let request = PrepareEnrolment {
            key_commitment: keys.commitment().to_vec(),
            ..PrepareEnrolment::default()
        };
        match self.ask(request).await {
            Response::EnrolmentPrepared(prepared) => {
                keys.confirmation_code(&prepared.nonce.try_into().expect("a nonce"))
            }
            response => panic!("{response:?}"),
        }
    }

    pub async fn challenge(&mut self, wish: ChallengeRequest) -> Challenge {
        match self.ask(wish).await {
            Response::Challenge(challenge) => *challenge,
            response => panic!("{response:?}"),
        }
    }

    pub async fn approve(&mut self, by: &Device, wish: ChallengeRequest) {
        let challenge = self.challenge(wish).await;
        let answer = self.ask(by.sign(&challenge.statement)).await;
        assert!(
            matches!(answer, Response::ApprovalAccepted(_)),
            "{answer:?}"
        );
    }

    pub async fn open(mut self, app: &str) -> Secured<S> {
        let answer = self.ask(open_app(app)).await;
        assert!(matches!(answer, Response::Opened(_)), "{answer:?}");
        self.framed.into_parts().0
    }

    #[must_use]
    pub fn into_stream(self) -> Secured<S> {
        self.framed.into_parts().0
    }
}

pub async fn open_with_early_bytes<S: ByteStream>(
    channel: Channel<S>,
    app: &str,
    early: &[u8],
) -> Option<Response> {
    let mut stream = channel.into_stream();
    let mut bytes = frame::encode(&client_frame(open_app(app))).expect("frame");
    bytes.extend_from_slice(early);
    stream.write_all(&bytes).await.ok()?;
    let answer = Channel::new(stream).frame().await;
    answer.and_then(|frame| frame.response)
}

pub async fn echo<S: ByteStream>(stream: &mut S, payload: &[u8]) {
    stream.write_all(payload).await.expect("write");
    stream.flush().await.expect("flush");
    let mut answer = vec![0; payload.len()];
    let read = in_time("an echo", stream.read_exact(&mut answer)).await;
    read.expect("read");
    assert_eq!(answer, payload);
}

pub async fn ends<S: ByteStream>(stream: &mut S) -> std::io::Result<Vec<u8>> {
    let mut rest = Vec::new();
    in_time("the end of a stream", stream.read_to_end(&mut rest))
        .await
        .map(|_| rest)
}

pub async fn is_cut<S: ByteStream>(stream: &mut S) -> bool {
    let end = tokio::time::timeout(PATIENCE, stream.read(&mut [0; 1])).await;
    matches!(end, Ok(Ok(0) | Err(_)))
}

pub async fn recorded_hello(node: &NodeId) -> Vec<u8> {
    let (near, mut far) = tokio::io::duplex(64 * 1024);
    let device = phone();
    let key = signer(1).public_key().digest();
    let mut hello = vec![0; 4096];
    let recorded = async {
        let count = far.read(&mut hello).await.expect("a hello");
        drop(far);
        count
    };
    let (_, count) = tokio::join!(device.secure(near, key), recorded);
    hello.truncate(count);
    let own = NodeId::from(key).server_name();
    let position = hello
        .windows(own.len())
        .position(|window| window == own.as_bytes())
        .expect("a name");
    hello[position..position + own.len()].copy_from_slice(node.server_name().as_bytes());
    hello
}
