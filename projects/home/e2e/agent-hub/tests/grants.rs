use std::time::{Duration, SystemTime};

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::client::{
    APP, Channel, Device, OTHER_APP, TASKS, assistant, denial, echo, laptop, open_app,
    open_with_early_bytes, phone, viewer,
};
use agent_hub_e2e::local::Connector;
use agent_hub_e2e::node::{NodeClock, TestNode};
use agent_hub_e2e::relay::RelayProcess;
use agent_hub_e2e::{CANARY, HOUR};
use hub_connector::Owner;
use hub_connector::forward::Refusal;
use hub_guard::control::Command;
use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    CloseGrant, DenyCode, Enrol, GetNodeStatus, GrantAction, ListClients, ListGrants, ListHistory,
    Lock, PrepareEnrolment, ReplaceApprovalKey, Role, SignedEnvelope, TaskRequest,
};
use hub_protocol::contract::{GRANT_PAYLOAD_TYPE, JOIN_PAYLOAD_TYPE};
use hub_protocol::dsse::pre_authentication_encoding;
use hub_protocol::key::AppId;
use hub_protocol::statement::GrantTerms;
use hub_testing::TestApproval;
use tokio::net::TcpStream;

type Change = fn(&mut GrantTerms);

const SHORT: u32 = 3;
const PAST_SHORT: Duration = Duration::from_secs(4);
const PRESENT: u8 = 0b0000_0001;
const VERIFIED: u8 = 0b0000_0100;
const APPROVALS_BEFORE_A_PAUSE: usize = 4;

struct Lab {
    _relay: RelayProcess,
    node: TestNode,
}

async fn lab() -> Lab {
    let relay = RelayProcess::start().await;
    let node = node_on(&relay).await;
    Lab {
        _relay: relay,
        node,
    }
}

async fn node_on(relay: &RelayProcess) -> TestNode {
    let app = RecordingApp::start(Manner::Echo).await;
    TestNode::join(relay, app, NodeClock::manual()).await
}

async fn push(node: &TestNode, device: &Device, app: &str) -> DenyCode {
    let channel = node.dial(device).await;
    let answer = open_with_early_bytes(channel, app, CANARY).await;
    denial(&answer.expect("an answer"))
}

fn assert_no_byte_arrived(node: &TestNode) {
    node.app.assert_untouched();
    node.other_app.assert_untouched();
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_open_grant_no_byte_reaches_an_app() {
    let Lab { node, _relay } = lab().await;
    let mut owner = node.enrol(&phone()).await;
    let mut second = node.enrol(&laptop()).await;
    node.enrol(&viewer()).await;
    node.enrol(&assistant(4)).await;
    let stranger = Device {
        seed: 77,
        ..phone()
    };
    let none = DenyCode::DENY_CODE_NO_GRANT;
    for (device, app, code) in [
        (phone(), APP, none),
        (phone(), OTHER_APP, none),
        (viewer(), APP, none),
        (phone(), TASKS, DenyCode::DENY_CODE_APP_UNKNOWN),
        (phone(), "../terminal", DenyCode::DENY_CODE_APP_UNKNOWN),
        (viewer(), OTHER_APP, DenyCode::DENY_CODE_APP_UNKNOWN),
        (assistant(4), APP, DenyCode::DENY_CODE_ROLE_FORBIDDEN),
        (assistant(4), TASKS, DenyCode::DENY_CODE_ROLE_FORBIDDEN),
        (stranger, APP, DenyCode::DENY_CODE_NOT_ENROLLED),
    ] {
        assert_eq!(
            push(&node, &device, app).await,
            code,
            "{} {app}",
            device.seed
        );
    }

    owner.approve(&phone(), phone().opening(SHORT)).await;
    assert_eq!(push(&node, &viewer(), APP).await, none);
    assert_eq!(push(&node, &laptop(), APP).await, none);
    assert_eq!(push(&node, &phone(), OTHER_APP).await, none);
    node.clock.advance(PAST_SHORT);
    assert_eq!(push(&node, &phone(), APP).await, none);

    owner.approve(&phone(), phone().opening(HOUR)).await;
    let close = CloseGrant {
        app_id: APP.to_owned(),
        ..CloseGrant::default()
    };
    let closed = owner.ask(close).await;
    assert!(matches!(closed, Response::CloseGrant(closed) if closed.was_open));
    assert_eq!(push(&node, &phone(), APP).await, none);

    second.approve(&laptop(), laptop().opening(HOUR)).await;
    owner.approve(&phone(), laptop().revoking()).await;
    let gone = DenyCode::DENY_CODE_NOT_ENROLLED;
    assert_eq!(push(&node, &laptop(), APP).await, gone);

    owner.approve(&phone(), phone().opening(HOUR)).await;
    node.command(Command::Lock).await;
    let locked = DenyCode::DENY_CODE_LOCKED;
    assert_eq!(push(&node, &phone(), APP).await, locked);
    assert_no_byte_arrived(&node);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_works_once_on_its_own_connection_and_node() {
    let Lab {
        node,
        _relay: relay,
    } = lab().await;
    let other = node_on(&relay).await;
    let mut channel = node.enrol(&phone()).await;
    let mut elsewhere = other.enrol(&phone()).await;
    let invalid = DenyCode::DENY_CODE_CHALLENGE_INVALID;

    let challenge = channel.challenge(phone().opening(HOUR)).await;
    let signed = phone().sign(&challenge.statement);
    assert_eq!(elsewhere.refused(signed.clone()).await, invalid);
    let mut second = node.dial(&phone()).await;
    assert_eq!(second.refused(signed.clone()).await, invalid);
    second.challenge(phone().opening(HOUR)).await;
    assert_eq!(second.refused(signed.clone()).await, invalid);
    assert_eq!(node.open_grants().await, 0);

    let mut third = node.dial(&phone()).await;
    let challenge = third.challenge(phone().opening(SHORT)).await;
    let signed = phone().sign(&challenge.statement);
    let accepted = third.ask(signed.clone()).await;
    assert!(matches!(accepted, Response::ApprovalAccepted(_)));
    node.clock.advance(PAST_SHORT);
    assert_eq!(third.refused(signed.clone()).await, invalid);
    drop(third);
    let mut fourth = node.dial(&phone()).await;
    assert_eq!(fourth.refused(signed).await, invalid);

    for node in [&node, &other] {
        assert_eq!(node.open_grants().await, 0);
        assert_eq!(
            push(node, &phone(), APP).await,
            DenyCode::DENY_CODE_NO_GRANT
        );
        assert_no_byte_arrived(node);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_statement_changed_in_any_field_is_refused() {
    let changes: [(&str, Change); 11] = [
        ("node", |terms| {
            terms.node = hub_protocol::key::NodeId::parse(phone().id().as_str()).expect("id");
        }),
        ("client", |terms| terms.client = laptop().id()),
        ("key", |terms| terms.target_key = signer_digest(2)),
        ("app", |terms| terms.app = AppId::parse(OTHER_APP).ok()),
        ("no app", |terms| terms.app = None),
        ("role", |terms| terms.role = Role::ROLE_VIEWER),
        ("action", |terms| {
            terms.action = GrantAction::GRANT_ACTION_RENEW;
        }),
        ("duration", |terms| terms.duration_s += 1),
        ("nonce", |terms| terms.nonce[0] ^= 1),
        ("exporter", |terms| terms.tls_exporter[31] ^= 1),
        ("revision", |terms| terms.policy_revision += 1),
    ];
    let relay = RelayProcess::start().await;
    for batch in changes.chunks(APPROVALS_BEFORE_A_PAUSE) {
        let node = node_on(&relay).await;
        node.enrol(&laptop()).await;
        let mut channel = node.enrol(&phone()).await;
        for (field, change) in batch {
            let challenge = channel.challenge(phone().opening(HOUR)).await;
            let mut terms = GrantTerms::decode(&challenge.statement).expect("terms");
            change(&mut terms);
            let Ok(statement) = terms.encode() else {
                assert_eq!(*field, "no app");
                continue;
            };
            assert_ne!(statement, challenge.statement, "{field}");
            let code = channel.refused(phone().sign(&statement)).await;
            assert_eq!(code, DenyCode::DENY_CODE_CHALLENGE_INVALID, "{field}");
        }
        assert_eq!(node.open_grants().await, 0);
        let code = push(&node, &phone(), APP).await;
        assert_eq!(code, DenyCode::DENY_CODE_NO_GRANT);
        assert_no_byte_arrived(&node);
    }
}

fn signer_digest(seed: u8) -> hub_protocol::key::KeyDigest {
    use hub_identity::signer::Signer as _;

    hub_testing::signer(seed).public_key().digest()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signature_of_another_key_type_or_touch_is_refused() {
    let Lab { node, _relay } = lab().await;
    let mut channel = node.enrol(&phone()).await;
    let mut security_key = node.enrol(&laptop()).await;
    let invalid = DenyCode::DENY_CODE_SIGNATURE_INVALID;

    let statement = channel.challenge(phone().opening(HOUR)).await.statement;
    assert_eq!(channel.refused(laptop().sign(&statement)).await, invalid);
    let statement = channel.challenge(phone().opening(HOUR)).await.statement;
    let other_type = TestApproval::ecdsa(101).sign(JOIN_PAYLOAD_TYPE, &statement);
    let other_type = other_type.expect("signed");
    assert_eq!(channel.refused(other_type).await, invalid);
    let statement = channel.challenge(phone().opening(HOUR)).await.statement;
    let channel_key = TestApproval::ecdsa(phone().seed).sign(GRANT_PAYLOAD_TYPE, &statement);
    let channel_key = channel_key.expect("signed");
    assert_eq!(channel.refused(channel_key).await, invalid);

    for flags in [0, PRESENT, VERIFIED] {
        let wish = laptop().opening(HOUR);
        let statement = security_key.challenge(wish).await.statement;
        let signed = pre_authentication_encoding(GRANT_PAYLOAD_TYPE, &statement);
        let assertion = TestApproval::webauthn(102).assertion(&signed, flags);
        let envelope = SignedEnvelope {
            signature: assertion.expect("assertion").into(),
            ..laptop().sign(&statement)
        };
        assert_eq!(security_key.refused(envelope).await, invalid, "{flags}");
    }
    assert_eq!(node.open_grants().await, 0);
    assert_no_byte_arrived(&node);
}

fn every_request(device: &Device) -> Vec<Request> {
    vec![
        open_app(APP).into(),
        device.opening(HOUR).into(),
        laptop().revoking().into(),
        phone().sign(b"statement").into(),
        CloseGrant::default().into(),
        Lock::default().into(),
        GetNodeStatus::default().into(),
        ListGrants::default().into(),
        ListClients::default().into(),
        ListHistory::default().into(),
        TaskRequest::default().into(),
        PrepareEnrolment::default().into(),
        Enrol::default().into(),
        ReplaceApprovalKey::default().into(),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn an_assistant_key_never_acts_as_an_owner() {
    let Lab { node, _relay } = lab().await;
    let mut owner = node.enrol(&phone()).await;
    let mut key = node.enrol(&assistant(4)).await;
    let forbidden = DenyCode::DENY_CODE_ROLE_FORBIDDEN;
    let timed = assistant(4).wish(GrantAction::GRANT_ACTION_OPEN, TASKS, HOUR);
    for wish in [timed, phone().lasting(APP), assistant(4).lasting(APP)] {
        let answer = owner.ask(wish).await;
        assert!(matches!(answer, Response::Denied(_)), "{answer:?}");
    }
    owner.approve(&phone(), assistant(4).lasting(TASKS)).await;
    for wish in [
        assistant(4).wish(GrantAction::GRANT_ACTION_OPEN, APP, HOUR),
        assistant(4).lasting(TASKS),
        assistant(4).wish(GrantAction::GRANT_ACTION_RENEW, TASKS, HOUR),
        phone().opening(HOUR),
        phone().revoking(),
    ] {
        assert_eq!(key.refused(wish).await, forbidden);
    }
    assert_eq!(key.refused(ListClients::default()).await, forbidden);
    assert_eq!(key.refused(ListHistory::default()).await, forbidden);
    let borrowed = owner.challenge(phone().opening(HOUR)).await.statement;
    let refused = key.ask(phone().sign(&borrowed)).await;
    assert!(matches!(refused, Response::Denied(_)));
    for app in [APP, OTHER_APP, TASKS] {
        assert_eq!(push(&node, &assistant(4), app).await, forbidden);
    }
    assert_eq!(node.open_grants().await, 1);
    assert_eq!(node.clients().await.len(), 2);
    assert_no_byte_arrived(&node);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_is_refused_whatever_it_asks() {
    let Lab { node, _relay } = lab().await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().opening(HOUR)).await;
    let stranger = Device {
        seed: 77,
        ..phone()
    };
    for request in every_request(&stranger) {
        let name = format!("{request:?}");
        let mut channel: Channel<TcpStream> = node.dial(&stranger).await;
        let code = channel.refused(request).await;
        let expected = [
            DenyCode::DENY_CODE_NOT_ENROLLED,
            DenyCode::DENY_CODE_PROTOCOL_VIOLATION,
        ];
        assert!(expected.contains(&code), "{name} {code:?}");
    }
    assert_eq!(node.open_grants().await, 1);
    assert_eq!(node.clients().await.len(), 1);
    assert_no_byte_arrived(&node);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_wall_clock_prolongs_nothing() {
    let Lab { node, _relay } = lab().await;
    let mut owner = node.enrol(&phone()).await;
    let day = Duration::from_secs(24 * 3600);
    for wall in [SystemTime::UNIX_EPOCH, SystemTime::now() + 400 * day] {
        owner.approve(&phone(), phone().opening(SHORT)).await;
        node.clock.set_wall_time(wall);
        assert_eq!(node.open_grants().await, 1);
        node.clock.advance(PAST_SHORT);
        node.clock.set_wall_time(SystemTime::UNIX_EPOCH);
        let code = push(&node, &phone(), APP).await;
        assert_eq!(code, DenyCode::DENY_CODE_NO_GRANT);
    }
    assert_no_byte_arrived(&node);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_program_gains_nothing_from_an_open_grant() {
    let Lab {
        node,
        _relay: relay,
    } = lab().await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().opening(HOUR)).await;
    let address = relay.ports.clients.to_string();
    for (program, refusal) in [
        (Owner::OtherApp, Refusal::ForeignProgram),
        (Owner::Unknown, Refusal::UnknownProgram),
    ] {
        let connector = Connector::start(&phone(), node.key, address.clone(), program).await;
        assert!(connector.refuses(CANARY).await);
        assert_eq!(connector.refusal().await, refusal);
        connector.stop().await;
    }
    assert_no_byte_arrived(&node);
    let connector = Connector::start(&phone(), node.key, address, Owner::AllowedApp).await;
    echo(&mut connector.connect().await.expect("port"), CANARY).await;
    assert_eq!(node.app.seen().received, CANARY);
}
