mod support;

use std::time::{Duration, SystemTime};

use hub_guard::control::Command;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    ChallengeRequest, CloseGrant, DenyCode, GrantAction, ListGrants, SignedEnvelope,
};
use hub_protocol::contract::{GRANT_PAYLOAD_TYPE, JOIN_PAYLOAD_TYPE};
use hub_protocol::dsse::pre_authentication_encoding;
use hub_protocol::port::Clock as _;
use hub_protocol::statement::GrantTerms;
use hub_testing::TestApproval;

use support::*;

async fn open_grants(channel: &mut TestChannel) -> usize {
    match channel.ask(ListGrants::default()).await {
        Response::Grants(list) => list.grants.len(),
        response => panic!("{response:?}"),
    }
}

fn revoke(target: &Device) -> ChallengeRequest {
    ChallengeRequest {
        app_id: String::new(),
        ..target.wish(GrantAction::GRANT_ACTION_REVOKE_CLIENT, 0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_opens_renews_and_closes_a_grant() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    let accepted = channel.approve(&phone(), phone().open(HOUR)).await;
    let grant = accepted.grant.as_option().expect("grant");
    assert_eq!(grant.remaining_s, HOUR);
    assert_eq!(grant.client_id, phone().id().to_string());

    node.clock.advance(Duration::from_secs(3000));
    let renew = phone().wish(GrantAction::GRANT_ACTION_RENEW, 2 * HOUR);
    let accepted = channel.approve(&phone(), renew).await;
    let renewed = accepted.grant.as_option().expect("grant");
    assert_eq!(renewed.remaining_s, 2 * HOUR);
    assert_eq!(renewed.opened_at_unix_ms, grant.opened_at_unix_ms);

    let close = CloseGrant {
        app_id: APP.to_owned(),
        ..CloseGrant::default()
    };
    for was_open in [true, false] {
        let Response::CloseGrant(closed) = channel.ask(close.clone()).await else {
            panic!("not closed");
        };
        assert_eq!(closed.was_open, was_open);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_security_key_approval_is_accepted() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&laptop()).await;
    channel.approve(&laptop(), laptop().open(HOUR)).await;
    assert_eq!(open_grants(&mut channel).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_late_or_moved_approval_is_refused() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    let invalid = DenyCode::DENY_CODE_CHALLENGE_INVALID;

    let used = phone().sign(&channel.challenge(phone().open(HOUR)).await);
    channel.ask(used.clone()).await;
    assert_eq!(channel.refused(used).await, invalid);

    let late = phone().sign(&channel.challenge(phone().open(HOUR)).await);
    node.clock.advance(Duration::from_secs(60));
    assert_eq!(channel.refused(late).await, invalid);

    let moved = phone().sign(&channel.challenge(phone().open(HOUR)).await);
    let mut other = node.connect(phone().seed, 77).await;
    assert_eq!(other.refused(moved.clone()).await, invalid);
    assert_eq!(channel.refused(moved).await, invalid);

    let left = phone().sign(&other.challenge(phone().open(HOUR)).await);
    drop(other);
    let mut same_exporter = node.connect(phone().seed, 77).await;
    assert_eq!(same_exporter.refused(left).await, invalid);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_altered_or_foreign_signature_is_refused() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    node.enrol(&laptop()).await;

    let challenge = channel.challenge(phone().open(HOUR)).await;
    let mut terms = GrantTerms::decode(&challenge.statement).expect("terms");
    terms.duration_s = 8 * HOUR;
    let longer = TestApproval::ecdsa(101)
        .sign(GRANT_PAYLOAD_TYPE, &terms.encode().expect("statement"))
        .expect("signed");
    assert_eq!(
        channel.refused(longer).await,
        DenyCode::DENY_CODE_CHALLENGE_INVALID
    );

    let wrong = DenyCode::DENY_CODE_SIGNATURE_INVALID;
    let foreign_key = laptop().sign(&channel.challenge(phone().open(HOUR)).await);
    assert_eq!(channel.refused(foreign_key).await, wrong);

    let challenge = channel.challenge(phone().open(HOUR)).await;
    let other_type = TestApproval::ecdsa(101)
        .sign(JOIN_PAYLOAD_TYPE, &challenge.statement)
        .expect("signed");
    assert_eq!(channel.refused(other_type).await, wrong);

    let challenge = channel.challenge(phone().open(HOUR)).await;
    let unsigned = SignedEnvelope {
        signature: None,
        ..phone().sign(&challenge)
    };
    assert_eq!(channel.refused(unsigned).await, wrong);
    assert_eq!(open_grants(&mut channel).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_security_key_without_user_verification_is_refused() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&laptop()).await;
    for flags in [0b0000_0001, 0b0000_0100, 0b0001_1101] {
        let challenge = channel.challenge(laptop().open(HOUR)).await;
        let signed = pre_authentication_encoding(GRANT_PAYLOAD_TYPE, &challenge.statement);
        let assertion = TestApproval::webauthn(102)
            .assertion(&signed, flags)
            .expect("assertion");
        let envelope = SignedEnvelope {
            signature: assertion.into(),
            ..laptop().sign(&challenge)
        };
        assert_eq!(
            channel.refused(envelope).await,
            DenyCode::DENY_CODE_SIGNATURE_INVALID
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_challenge_follows_the_policy_and_the_client_list() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    let mut guest = node.enrol(&viewer()).await;
    node.enrol(&assistant()).await;
    let of = |device: Device, app: &'static str| Device { app, ..device };
    for (wish, code) in [
        (
            phone().open(8 * HOUR + 1),
            DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
        ),
        (phone().open(0), DenyCode::DENY_CODE_DURATION_NOT_ALLOWED),
        (
            viewer().open(HOUR + 1),
            DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
        ),
        (
            of(phone(), "other").open(HOUR),
            DenyCode::DENY_CODE_APP_UNKNOWN,
        ),
        (
            of(phone(), "A/B").open(HOUR),
            DenyCode::DENY_CODE_APP_UNKNOWN,
        ),
        (
            of(assistant(), APP).open(HOUR),
            DenyCode::DENY_CODE_APP_UNKNOWN,
        ),
        (
            assistant().open(HOUR),
            DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
        ),
        (
            phone().open_until_revoked(),
            DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
        ),
        (
            viewer().open_until_revoked(),
            DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
        ),
        (laptop().open(HOUR), DenyCode::DENY_CODE_CLIENT_UNKNOWN),
        (
            phone().wish(GrantAction::GRANT_ACTION_RENEW, HOUR),
            DenyCode::DENY_CODE_NO_GRANT,
        ),
        (
            phone().wish(GrantAction::GRANT_ACTION_UNSPECIFIED, HOUR),
            DenyCode::DENY_CODE_PROTOCOL_VIOLATION,
        ),
        (
            phone().wish(GrantAction::GRANT_ACTION_CLOSE, HOUR),
            DenyCode::DENY_CODE_PROTOCOL_VIOLATION,
        ),
    ] {
        assert_eq!(owner.refused(wish.clone()).await, code, "{wish:?}");
    }
    assert_eq!(
        guest.refused(viewer().open(HOUR)).await,
        DenyCode::DENY_CODE_ROLE_FORBIDDEN
    );
    assert_eq!(
        guest.refused(revoke(&phone())).await,
        DenyCode::DENY_CODE_ROLE_FORBIDDEN
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_opens_and_closes_access_for_other_clients() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    let mut guest = node.enrol(&viewer()).await;
    node.enrol(&assistant()).await;
    owner.approve(&phone(), viewer().open(HOUR)).await;
    owner
        .approve(&phone(), assistant().open_until_revoked())
        .await;
    assert_eq!(open_grants(&mut owner).await, 2);
    assert_eq!(open_grants(&mut guest).await, 1);
    let close = viewer().wish(GrantAction::GRANT_ACTION_CLOSE, 0);
    let accepted = owner.approve(&phone(), close).await;
    assert!(accepted.grant.as_option().is_none());
    assert_eq!(open_grants(&mut guest).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn open_challenges_and_failures_are_limited() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    let mut challenges = Vec::new();
    for _ in 0..8 {
        challenges.push(channel.challenge(phone().open(HOUR)).await);
    }
    assert_eq!(
        channel.refused(phone().open(HOUR)).await,
        DenyCode::DENY_CODE_LIMIT_REACHED
    );
    for challenge in &challenges[..5] {
        assert_eq!(
            channel.refused(laptop().sign(challenge)).await,
            DenyCode::DENY_CODE_SIGNATURE_INVALID
        );
    }
    let good = phone().sign(&challenges[5]);
    let Response::Denied(blocked) = channel.ask(good.clone()).await else {
        panic!("not blocked");
    };
    assert_eq!(blocked.code, DenyCode::DENY_CODE_RATE_LIMITED);
    assert_eq!(blocked.retry_after_s, 60);
    assert_eq!(
        channel.refused(phone().open(HOUR)).await,
        DenyCode::DENY_CODE_RATE_LIMITED
    );
    node.clock.advance(Duration::from_secs(60));
    channel.approve(&phone(), phone().open(HOUR)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_requests_is_slowed_down() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    let mut refused = None;
    for _ in 0..300 {
        if let Response::Denied(denied) = channel.ask(ListGrants::default()).await {
            refused = Some(denied);
            break;
        }
    }
    let refused = refused.expect("limited");
    assert_eq!(refused.code, DenyCode::DENY_CODE_RATE_LIMITED);
    node.clock.advance(Duration::from_secs(1));
    assert_eq!(open_grants(&mut channel).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn wall_clock_jumps_change_no_deadline() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    channel.approve(&phone(), phone().open(HOUR)).await;
    let day = Duration::from_secs(24 * 3600);
    for wall in [
        SystemTime::UNIX_EPOCH,
        node.clock.wall_time() + 365 * day,
        SystemTime::UNIX_EPOCH + day,
    ] {
        node.clock.set_wall_time(wall);
        node.access.enforce();
        assert_eq!(open_grants(&mut channel).await, 1);
    }
    node.clock.advance(Duration::from_secs(u64::from(HOUR)));
    node.clock.set_wall_time(SystemTime::UNIX_EPOCH);
    assert_eq!(open_grants(&mut channel).await, 0);
    node.access.enforce();
    assert!(node.log().contains("AUDIT_ACTION_EXPIRE_GRANT"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_for_an_older_policy_is_refused() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    let envelope = phone().sign(&channel.challenge(phone().open(HOUR)).await);
    node.config.change("owner: 28800", "owner: 28000");
    node.access
        .apply_config(hub_guard::config::ConfigSource::read(&node.config));
    assert_eq!(
        channel.refused(envelope).await,
        DenyCode::DENY_CODE_CHALLENGE_INVALID
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_grant_opens_while_the_log_is_broken_but_closing_still_works() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    channel.approve(&phone(), phone().open(HOUR)).await;
    node.break_log();
    let renew = phone().wish(GrantAction::GRANT_ACTION_RENEW, 8 * HOUR);
    let challenge = channel.challenge(renew).await;
    assert_eq!(
        channel.refused(phone().sign(&challenge)).await,
        DenyCode::DENY_CODE_AUDIT_UNAVAILABLE
    );
    assert!(!node.access.is_ready());
    let remaining = node.access.open_grants();
    assert_eq!(remaining.len(), 1);
    assert_eq!(
        remaining[0].remaining(node.clock.boot_time()),
        Some(Duration::from_secs(u64::from(HOUR)))
    );
    node.command(Command::Lock).await;
    assert!(node.access.open_grants().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_client_is_out_at_once() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    let mut lost = node.enrol(&laptop()).await;
    lost.approve(&laptop(), laptop().open(HOUR)).await;
    let pending = lost.challenge(laptop().open(HOUR)).await;
    owner.approve(&phone(), revoke(&laptop())).await;
    assert!(lost.is_closed().await);
    assert_eq!(open_grants(&mut owner).await, 0);
    let mut again = node.connect(laptop().seed, 9).await;
    assert_eq!(
        again.refused(laptop().sign(&pending)).await,
        DenyCode::DENY_CODE_NOT_ENROLLED
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_leaves_clients_but_no_grant() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    channel.approve(&phone(), phone().open(HOUR)).await;
    let node = node.restart().await.expect("restarted");
    let mut channel = node.connect(phone().seed, 5).await;
    assert_eq!(open_grants(&mut channel).await, 0);
    channel.approve(&phone(), phone().open(HOUR)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_approvals_do_not_grow_the_log_without_bound() {
    let node = TestNode::start().await;
    let mut channel = node.enrol(&phone()).await;
    let mut limited = false;
    for _ in 0..200 {
        node.clock.advance(Duration::from_millis(100));
        let challenge = channel.challenge(phone().open(HOUR)).await;
        if let Response::Denied(denied) = channel.ask(phone().sign(&challenge)).await {
            assert_eq!(denied.code, DenyCode::DENY_CODE_RATE_LIMITED);
            limited = true;
            break;
        }
    }
    assert!(limited);
    let close = CloseGrant {
        app_id: APP.to_owned(),
        ..CloseGrant::default()
    };
    channel.ask(close).await;
    let before = node.log().lines().count();
    let close = phone().wish(GrantAction::GRANT_ACTION_CLOSE, 0);
    for _ in 0..50 {
        node.clock.advance(Duration::from_millis(100));
        channel.approve(&phone(), close.clone()).await;
    }
    assert!(node.log().lines().count() <= before + 1);
}
