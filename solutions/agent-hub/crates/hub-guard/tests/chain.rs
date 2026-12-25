#![cfg(unix)]

mod support;

use std::os::unix::fs::MetadataExt as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use hub_guard::control::{Command, ControlClient, EnrolmentStep, Reply};
use hub_guard::platform::SystemClock;
use hub_guard::relay::store_join_token;
use hub_guard::service::{Guard, Settings, System, initialise};
use hub_identity::entropy::SystemEntropy;
use hub_identity::signer::Signer as _;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::enrolment::Invite;
use hub_relay::metrics::Metrics;
use hub_relay::relay::{Relay, RelayLimits};
use hub_relay::store::Store;
use hub_testing::{MemorySignals, signer};
use hub_transport::channel::ChannelConnector;
use hub_transport::dialer::TcpRelayDialer;
use hub_transport::join_token::JoinToken;
use hub_transport::tls::TlsIdentity;
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use support::*;

const RELAY_SEED: u8 = 250;
const HOLD: Duration = Duration::from_secs(10);

async fn listener() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("port");
    let address = listener.local_addr().expect("address").to_string();
    (listener, address)
}

async fn echo_app() -> String {
    let (listener, address) = listener().await;
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut reader, mut writer) = stream.split();
                let _ = tokio::io::copy(&mut reader, &mut writer).await;
            });
        }
    });
    address
}

async fn client_channel(
    address: &str,
    invite: &Invite,
) -> TestChannel<impl hub_transport::ByteStream + use<>> {
    let identity = TlsIdentity::new(Arc::new(signer(phone().seed))).expect("identity");
    let dialer = TcpRelayDialer::new(address.to_owned(), HOLD);
    let connector = ChannelConnector::new(dialer, &identity, invite.node_key, HOLD);
    let stream = connector
        .expect("connector")
        .connect()
        .await
        .expect("channel");
    TestChannel::new(stream, phone().seed, 0)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_whole_chain_opens_and_closes_an_app() {
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let token = JoinToken::generate();
    let digest = Sha256::digest(token.as_bytes()).into();
    let added = store.add_token(digest, SystemTime::now()).await;
    assert!(added.expect("token"));
    let relay = Relay::new(
        Arc::new(signer(RELAY_SEED)),
        store,
        MemorySignals::default(),
        RelayLimits::default(),
        Arc::new(Metrics::default()),
    )
    .expect("relay");
    let (nodes, node_address) = listener().await;
    let (clients, client_address) = listener().await;
    relay.start(nodes, clients);

    let directory = tempfile::Builder::new()
        .prefix("hub")
        .tempdir_in("/tmp")
        .expect("directory");
    let state = directory.path().to_owned();
    let owner = std::fs::metadata(&state).expect("metadata");
    initialise(&state, &SystemEntropy).expect("initialised");
    store_join_token(&state, &token.to_text()).expect("stored");
    let relay_key = signer(RELAY_SEED).public_key().digest();
    let config = default_config(owner.uid(), owner.gid())
        .replace("192.0.2.10:7443", &node_address)
        .replace(&"ab".repeat(32), &hex::encode(relay_key.as_bytes()))
        .replace("relay.example.com:7444", &client_address)
        .replace("127.0.0.1:8080", &echo_app().await);
    let clock = Arc::new(SystemClock);
    let guard = Guard::open(
        Settings {
            state: state.clone(),
            control_socket: control_socket(&state),
            adapters: state.clone(),
            administrator: owner.uid(),
            metrics_listen: None,
        },
        System {
            clock: clock.clone(),
            entropy: Arc::new(SystemEntropy),
            attestation: Arc::new(FakeAttestation),
            config: Arc::new(EditableConfig(Arc::new(Mutex::new(config)))),
        },
    )
    .expect("guard");
    let node_key = guard.node_key().public_key().clone();
    let (stop, stopped) = oneshot::channel::<()>();
    let (ready, is_ready) = oneshot::channel();
    let running =
        tokio::spawn(
            guard.serve(clock, move || ready.send(()).expect("waited for"), async {
                let _ = stopped.await;
            }),
        );
    is_ready.await.expect("ready");

    let control = async || {
        ControlClient::connect(&control_socket(&state))
            .await
            .expect("control")
    };
    let mut enrolment = control().await;
    let reply = enrolment.call(&phone().enrol_command()).await;
    let Reply::Enrolment(EnrolmentStep::Invite { text, .. }) = reply.expect("invite") else {
        panic!("no invite");
    };
    let invite = Invite::parse(&text).expect("invite");
    assert_eq!(invite.relay_address, client_address);
    let mut channel = client_channel(&client_address, &invite).await;
    let code = channel.prepare(&node_key, &phone()).await;
    channel.send(phone().enrol_request(&invite.secret)).await;
    assert_eq!(confirm(enrolment).await, code);
    assert!(matches!(channel.receive().await, Response::Enrolled(_)));
    channel.approve(&phone(), phone().open(HOUR)).await;

    let mut stream = client_channel(&client_address, &invite).await;
    let opened = stream.ask(open_app(APP)).await;
    assert!(matches!(opened, Response::Opened(_)), "{opened:?}");
    let mut echo = [0; 4];
    stream.stream.write_all(b"ping").await.expect("write");
    stream.stream.read_exact(&mut echo).await.expect("read");
    assert_eq!(&echo, b"ping");
    assert!(!state.join("join-token").exists());

    let locked = control().await.call(&Command::Lock).await.expect("locked");
    assert_eq!(locked, Reply::Locked { closed_grants: 1 });
    assert!(stream.is_closed().await);
    let mut refused = client_channel(&client_address, &invite).await;
    refused.send(open_app(APP)).await;
    assert_eq!(
        denied(&refused.receive().await),
        hub_protocol::channel::DenyCode::DENY_CODE_LOCKED
    );
    stop.send(()).expect("running");
    running.await.expect("joined").expect("stopped");
}
