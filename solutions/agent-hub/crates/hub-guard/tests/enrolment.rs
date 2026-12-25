#![cfg(unix)]

mod support;

use std::time::Duration;

use hub_guard::control::{Command, EnrolmentStep, Reply, RoleName};
use hub_identity::node_key::FileNodeKey;
use hub_identity::signer::Signer as _;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{DenyCode, Enrol, ListGrants, ReplaceApprovalKey};
use hub_protocol::enrolment::confirmation_code;
use hub_testing::{TestApproval, signer};

use support::*;

type Change = fn(&mut Enrol);

const REFUSED: DenyCode = DenyCode::DENY_CODE_ENROLMENT_REFUSED;

fn replacement(client: &Device) -> Command {
    Command::ReplaceApprovalKey {
        client: client.id().to_string(),
        require_attestation: true,
    }
}

fn replace_request(device: &Device, secret: &[u8; 16]) -> ReplaceApprovalKey {
    ReplaceApprovalKey {
        secret: secret.to_vec(),
        approval_key: device.approval_message().into(),
        approval_attestation: attestation(secret).into(),
        ..ReplaceApprovalKey::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn both_sides_show_the_same_code() {
    let node = TestNode::start().await;
    let (control, invite) = node.invite(&phone().enrol_command()).await;
    let mut channel = node.connect(phone().seed, 1).await;
    channel.send(phone().enrol_request(&invite.secret)).await;
    let shown = confirm(control).await;
    let Response::Enrolled(enrolled) = channel.receive().await else {
        panic!("not enrolled");
    };
    let node_key = FileNodeKey::load(&node.directory.path().join("node.key")).expect("key");
    assert_eq!(invite.node_key, node_key.public_key().digest());
    let approval = hub_identity::approval::ApprovalKey::from_message(
        &phone().approval_message().expect("approval key"),
    )
    .expect("approval key");
    let expected = confirmation_code(
        node_key.public_key(),
        signer(phone().seed).public_key(),
        Some(approval.public_key()),
    );
    assert_eq!(shown, expected);
    assert_eq!(enrolled.client_id, phone().id().to_string());
    assert_eq!(enrolled.app_ids, [APP]);
    channel.status().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_nobody_confirms_stays_out() {
    let node = TestNode::start().await;
    let (mut control, invite) = node.invite(&phone().enrol_command()).await;
    let mut channel = node.connect(phone().seed, 1).await;
    channel.send(phone().enrol_request(&invite.secret)).await;
    let reply = control.receive().await.expect("candidate");
    assert!(matches!(
        reply,
        Reply::Enrolment(EnrolmentStep::Candidate { attested: true, .. })
    ));

    let mut second = node.connect(laptop().seed, 1).await;
    let request = laptop().enrol_request(&invite.secret);
    assert_eq!(second.refused(request).await, REFUSED);

    drop(control);
    assert_eq!(denied(&channel.receive().await), REFUSED);
    assert!(channel.is_closed().await);
    assert!(node.access.enrolled_clients().is_empty());
    let mut again = node.connect(phone().seed, 1).await;
    let request = phone().enrol_request(&invite.secret);
    assert_eq!(again.refused(request).await, REFUSED);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_late_or_missing_invite_is_refused() {
    let node = TestNode::start().await;
    let attempt = async |secret: &[u8; 16]| {
        let mut channel = node.connect(phone().seed, 1).await;
        channel.refused(phone().enrol_request(secret)).await
    };
    assert_eq!(attempt(&[1; 16]).await, REFUSED);

    let (mut control, invite) = node.invite(&phone().enrol_command()).await;
    for _ in 0..5 {
        assert_eq!(attempt(&[1; 16]).await, REFUSED);
    }
    assert_eq!(attempt(&invite.secret).await, REFUSED);
    assert!(control.receive().await.is_err());

    let (_control, invite) = node.invite(&phone().enrol_command()).await;
    node.clock.advance(Duration::from_secs(300));
    assert_eq!(attempt(&invite.secret).await, REFUSED);

    let (_control, invite) = node.invite(&phone().enrol_command()).await;
    node.command(Command::Lock).await;
    assert_eq!(attempt(&invite.secret).await, REFUSED);
    assert!(node.access.enrolled_clients().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn unsuitable_keys_and_proofs_are_refused() {
    let node = TestNode::start().await;
    node.enrol(&laptop()).await;
    let changes: [(&str, Change); 6] = [
        ("no approval key", |enrol| enrol.approval_key = None.into()),
        ("used approval key", |enrol| {
            enrol.approval_key = laptop().approval_message().into();
        }),
        ("no channel proof", |enrol| {
            enrol.channel_attestation = None.into();
        }),
        ("no approval proof", |enrol| {
            enrol.approval_attestation = None.into();
        }),
        ("foreign channel proof", |enrol| {
            enrol.channel_attestation = attestation(&[9; 16]).into();
        }),
        ("foreign approval proof", |enrol| {
            enrol.approval_attestation = attestation(&[9; 16]).into();
        }),
    ];
    for (name, change) in changes {
        let (mut control, invite) = node.invite(&phone().enrol_command()).await;
        let mut request = phone().enrol_request(&invite.secret);
        change(&mut request);
        let mut channel = node.connect(phone().seed, 1).await;
        assert_eq!(channel.refused(request).await, REFUSED, "{name}");
        assert!(control.receive().await.is_err(), "{name}");
    }

    let (_control, invite) = node.invite(&phone().enrol_command()).await;
    let mut known = node.connect(laptop().seed, 1).await;
    let request = phone().enrol_request(&invite.secret);
    assert_eq!(known.refused(request).await, REFUSED);
    assert_eq!(node.access.enrolled_clients().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unusable_invite_is_never_opened() {
    let node = TestNode::start().await;
    let enrol = |name: &str, role, app: &str| Command::Enrol {
        name: name.to_owned(),
        role,
        apps: vec![app.to_owned()],
        require_attestation: false,
    };
    for command in [
        enrol("", RoleName::Owner, APP),
        enrol("a\nb", RoleName::Owner, APP),
        enrol("phone", RoleName::Owner, "other"),
        enrol("phone", RoleName::Assistant, APP),
        enrol("phone", RoleName::Owner, "A B"),
        Command::Enrol {
            name: "phone".to_owned(),
            role: RoleName::Owner,
            apps: Vec::new(),
            require_attestation: false,
        },
        replacement(&phone()),
        Command::Confirm,
    ] {
        node.refused_command(command).await;
    }
    let (_control, _) = node.invite(&phone().enrol_command()).await;
    node.refused_command(laptop().enrol_command()).await;
    node.command(Command::Lock).await;
    let refused = node.refused_command(phone().enrol_command()).await;
    assert_eq!(refused, "the node is locked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_is_not_enrolled_without_a_log() {
    let node = TestNode::start().await;
    node.break_log();
    node.enrol_is_refused(&phone()).await;
    assert!(node.access.enrolled_clients().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_approval_key_replaces_the_old_one_and_closes_grants() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    node.enrol(&laptop()).await;
    owner.approve(&phone(), phone().open(HOUR)).await;
    let renewed = Device {
        approval: Some(TestApproval::webauthn(111)),
        ..phone()
    };

    let (_other, invite) = node.invite(&replacement(&phone())).await;
    let mut foreign = node.connect(laptop().seed, 1).await;
    let request = replace_request(&renewed, &invite.secret);
    assert_eq!(foreign.refused(request).await, REFUSED);

    let (control, invite) = node.invite(&replacement(&phone())).await;
    owner.send(replace_request(&renewed, &invite.secret)).await;
    confirm(control).await;
    assert!(matches!(
        owner.receive().await,
        Response::ApprovalKeyReplaced(_)
    ));
    let Response::Grants(list) = owner.ask(ListGrants::default()).await else {
        panic!("no list");
    };
    assert!(list.grants.is_empty());
    let old = phone().sign(&owner.challenge(phone().open(HOUR)).await);
    assert_eq!(
        owner.refused(old).await,
        DenyCode::DENY_CODE_SIGNATURE_INVALID
    );
    owner.approve(&renewed, phone().open(HOUR)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_assistant_enrols_without_an_approval_key() {
    let node = TestNode::start().await;
    for device in [phone(), viewer()] {
        let bare = Device {
            approval: None,
            ..device
        };
        let (mut control, invite) = node.invite(&bare.enrol_command()).await;
        let mut channel = node.connect(bare.seed, 1).await;
        let request = bare.enrol_request(&invite.secret);
        assert_eq!(channel.refused(request).await, REFUSED, "{}", bare.name);
        assert!(control.receive().await.is_err(), "{}", bare.name);
    }
    assert!(node.access.enrolled_clients().is_empty());
    node.enrol(&assistant()).await;
}
