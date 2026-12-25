#![cfg(unix)]

mod support;

use std::time::Duration;

use hub_guard::control::{Command, EnrolmentStep, Reply, RoleName};
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{DenyCode, Enrol, ListGrants, PrepareEnrolment, ReplaceApprovalKey};
use hub_testing::TestApproval;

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
    let expected = node.prepare(&mut channel, &phone()).await;
    channel.send(phone().enrol_request(&invite.secret)).await;
    let shown = confirm(control).await;
    let Response::Enrolled(enrolled) = channel.receive().await else {
        panic!("not enrolled");
    };
    assert_eq!(invite.node_key, node.node_key.digest());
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
    node.prepare(&mut channel, &phone()).await;
    channel.send(phone().enrol_request(&invite.secret)).await;
    let reply = control.receive().await.expect("candidate");
    assert!(matches!(
        reply,
        Reply::Enrolment(EnrolmentStep::Candidate { attested: true, .. })
    ));

    let mut second = node.connect(laptop().seed, 1).await;
    node.prepare(&mut second, &laptop()).await;
    let request = laptop().enrol_request(&invite.secret);
    assert_eq!(second.refused(request).await, REFUSED);

    drop(control);
    assert_eq!(denied(&channel.receive().await), REFUSED);
    assert!(channel.is_closed().await);
    assert!(node.access.enrolled_clients().is_empty());
    let mut again = node.connect(phone().seed, 1).await;
    node.prepare(&mut again, &phone()).await;
    let request = phone().enrol_request(&invite.secret);
    assert_eq!(again.refused(request).await, REFUSED);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_late_or_missing_invite_is_refused() {
    let node = TestNode::start().await;
    let attempt = async |secret: &[u8; 16]| {
        let mut channel = node.connect(phone().seed, 1).await;
        node.prepare(&mut channel, &phone()).await;
        channel.refused(phone().enrol_request(secret)).await
    };
    assert_eq!(attempt(&[1; 16]).await, REFUSED);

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
        let key = request.approval_key.as_option().cloned();
        let used = key == laptop().approval_message();
        let device = Device {
            approval: match key {
                None => None,
                Some(_) if used => laptop().approval,
                Some(_) => phone().approval,
            },
            ..phone()
        };
        let mut channel = node.connect(phone().seed, 1).await;
        node.prepare(&mut channel, &device).await;
        assert_eq!(channel.refused(request).await, REFUSED, "{name}");
        assert!(control.receive().await.is_err(), "{name}");
    }

    let (_control, invite) = node.invite(&phone().enrol_command()).await;
    let mut known = node.connect(laptop().seed, 1).await;
    node.prepare(&mut known, &phone()).await;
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
    node.prepare(&mut foreign, &renewed).await;
    let request = replace_request(&renewed, &invite.secret);
    assert_eq!(foreign.refused(request).await, REFUSED);

    let (control, invite) = node.invite(&replacement(&phone())).await;
    node.prepare(&mut owner, &renewed).await;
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
        node.prepare(&mut channel, &bare).await;
        let request = bare.enrol_request(&invite.secret);
        assert_eq!(channel.refused(request).await, REFUSED, "{}", bare.name);
        assert!(control.receive().await.is_err(), "{}", bare.name);
    }
    assert!(node.access.enrolled_clients().is_empty());
    node.enrol(&assistant()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_secret_leaves_the_invite_open() {
    let node = TestNode::start().await;
    let (control, invite) = node.invite(&phone().enrol_command()).await;
    for _ in 0..40 {
        node.clock.advance(Duration::from_secs(1));
        let mut channel = node.connect(laptop().seed, 1).await;
        node.prepare(&mut channel, &laptop()).await;
        let request = laptop().enrol_request(&[1; 16]);
        assert_eq!(channel.refused(request).await, REFUSED);
    }
    let mut channel = node.connect(phone().seed, 1).await;
    node.prepare(&mut channel, &phone()).await;
    channel.send(phone().enrol_request(&invite.secret)).await;
    confirm(control).await;
    assert!(matches!(channel.receive().await, Response::Enrolled(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn other_keys_than_the_committed_ones_are_refused() {
    let node = TestNode::start().await;
    let other = Device {
        approval: Some(TestApproval::ecdsa(120)),
        ..phone()
    };
    let (mut control, invite) = node.invite(&phone().enrol_command()).await;
    let mut channel = node.connect(phone().seed, 1).await;
    node.prepare(&mut channel, &other).await;
    let request = phone().enrol_request(&invite.secret);
    assert_eq!(channel.refused(request).await, REFUSED);
    assert!(control.receive().await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_are_committed_once_and_before_the_secret() {
    let node = TestNode::start().await;
    let violation = DenyCode::DENY_CODE_PROTOCOL_VIOLATION;
    let (control, invite) = node.invite(&phone().enrol_command()).await;
    let mut hasty = node.connect(phone().seed, 1).await;
    let request = phone().enrol_request(&invite.secret);
    assert_eq!(hasty.refused(request.clone()).await, violation);

    let mut twice = node.connect(phone().seed, 1).await;
    node.prepare(&mut twice, &phone()).await;
    let commitment = |length| PrepareEnrolment {
        key_commitment: vec![1; length],
        ..PrepareEnrolment::default()
    };
    assert_eq!(twice.refused(commitment(32)).await, violation);
    assert!(twice.is_closed().await);
    for length in [0, 31, 33] {
        let mut channel = node.connect(phone().seed, 1).await;
        assert_eq!(channel.refused(commitment(length)).await, violation);
    }

    drop(control);
    let mut known = node.enrol(&laptop()).await;
    let request = replace_request(&laptop(), &[1; 16]);
    assert_eq!(known.refused(request).await, violation);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_preparation_gives_another_code_at_a_limited_rate() {
    let node = TestNode::start().await;
    let mut codes = std::collections::BTreeSet::new();
    for _ in 0..16 {
        let mut channel = node.connect(phone().seed, 1).await;
        codes.insert(node.prepare(&mut channel, &phone()).await);
    }
    assert_eq!(codes.len(), 16);
    let mut channel = node.connect(phone().seed, 1).await;
    let request = PrepareEnrolment {
        key_commitment: vec![1; 32],
        ..PrepareEnrolment::default()
    };
    assert_eq!(
        channel.refused(request).await,
        DenyCode::DENY_CODE_RATE_LIMITED
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_keys_share_places_and_take_none_from_clients_or_a_claimed_invite() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&laptop()).await;
    let (mut control, invite) = node.invite(&phone().enrol_command()).await;
    let mut claiming = node.connect(phone().seed, 1).await;
    node.prepare(&mut claiming, &phone()).await;
    claiming.send(phone().enrol_request(&invite.secret)).await;
    node.clock.advance(Duration::from_secs(20));
    let reply = control.receive().await.expect("candidate");
    assert!(matches!(
        reply,
        Reply::Enrolment(EnrolmentStep::Candidate { .. })
    ));

    let mut oldest = node.connect(60, 1).await;
    node.prepare(&mut oldest, &assistant()).await;
    let mut others = Vec::new();
    for seed in 61..77 {
        node.clock.advance(Duration::from_secs(1));
        let mut other = node.connect(seed, 1).await;
        node.prepare(&mut other, &assistant()).await;
        others.push(other);
    }
    assert!(oldest.is_closed().await);
    owner.status().await;
    control.call(&Command::Confirm).await.expect("finished");
    assert!(matches!(claiming.receive().await, Response::Enrolled(_)));
}
