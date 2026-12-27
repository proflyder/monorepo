use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use hub_guard::{AppDialer as _, DialError};
use hub_identity::signer::{KeyStore as _, SignerError};
use hub_policy::{End, Grant, GrantKey, GrantStore as _, Policy as _, PolicyQuery, Term};
use hub_protocol::channel::{DenyCode, GrantAction, Role};
use hub_protocol::key::{AppId, ClientId, NodeId};
use hub_protocol::port::Clock as _;
use hub_testing::{
    ManualClock, MemoryApps, MemoryGrants, StaticPolicy, TestKeyStore, memory_tunnel, signal,
    signer,
};
use hub_transport::{RelayDialer as _, TransportError, Tunnel as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const HOUR: Duration = Duration::from_secs(3600);

fn app() -> AppId {
    AppId::parse("terminal").expect("application")
}

fn client(letter: &str) -> ClientId {
    ClientId::parse(&letter.repeat(32)).expect("client")
}

#[test]
fn a_wall_clock_change_does_not_extend_a_grant() {
    let clock = ManualClock::default();
    let grants = MemoryGrants::default();
    let key = GrantKey {
        client: client("a"),
        app: app(),
    };
    grants.put(Grant {
        key: key.clone(),
        role: Role::ROLE_OWNER,
        opened_at: clock.wall_time(),
        end: End::At(clock.boot_time().saturating_add(HOUR)),
        approved_by: client("a"),
    });
    assert!(grants.active(&key, clock.boot_time()).is_some());
    clock.advance(HOUR);
    clock.set_wall_time(SystemTime::UNIX_EPOCH);
    assert!(grants.active(&key, clock.boot_time()).is_none());
    assert!(grants.list(clock.boot_time()).is_empty());
}

#[test]
fn closing_a_client_leaves_the_others() {
    let clock = ManualClock::default();
    let grants = MemoryGrants::default();
    for letter in ["a", "b"] {
        grants.put(Grant {
            key: GrantKey {
                client: client(letter),
                app: app(),
            },
            role: Role::ROLE_OWNER,
            opened_at: clock.wall_time(),
            end: End::At(clock.boot_time().saturating_add(HOUR)),
            approved_by: client(letter),
        });
    }
    assert_eq!(grants.close_client(&client("a")), 1);
    assert_eq!(grants.list(clock.boot_time()).len(), 1);
    assert_eq!(grants.close_all(), 1);
}

#[test]
fn the_static_policy_refuses_what_it_does_not_list() {
    let policy = StaticPolicy {
        revision: 1,
        limits: HashMap::from([((Role::ROLE_OWNER, app()), HOUR)]),
    };
    let query = |approver, target, duration| PolicyQuery {
        approver,
        target,
        action: GrantAction::GRANT_ACTION_OPEN,
        app: Some(app()),
        term: Term::Timed(duration),
    };
    let check = |approver, target, duration| policy.check(&query(approver, target, duration));
    let (owner, viewer) = (Role::ROLE_OWNER, Role::ROLE_VIEWER);
    assert_eq!(check(owner, owner, HOUR), Ok(()));
    assert_eq!(
        check(owner, owner, HOUR * 2),
        Err(DenyCode::DENY_CODE_DURATION_NOT_ALLOWED)
    );
    assert_eq!(
        check(owner, viewer, HOUR),
        Err(DenyCode::DENY_CODE_APP_UNKNOWN)
    );
    assert_eq!(
        check(viewer, viewer, HOUR),
        Err(DenyCode::DENY_CODE_ROLE_FORBIDDEN)
    );
}

#[test]
fn a_lost_approval_key_is_reported_as_invalidated() {
    let keys = TestKeyStore {
        channel: signer(1),
        approval: None,
    };
    assert!(keys.channel().is_ok());
    assert_eq!(keys.approval().err(), Some(SignerError::Invalidated));
}

#[tokio::test]
async fn bytes_and_signals_cross_the_memory_tunnel() {
    let node = NodeId::parse(&"a".repeat(32)).expect("node");
    let other = NodeId::parse(&"b".repeat(32)).expect("node");
    let (tunnel, relay) = memory_tunnel(node.clone());
    assert_eq!(
        relay.dial(&other).await.err(),
        Some(TransportError::NodeOffline)
    );
    let mut client = relay.dial(&node).await.expect("client stream");
    let mut guard = tunnel.accept().await.expect("guard stream");
    client.write_all(b"ping").await.expect("write");
    let mut received = [0; 4];
    guard.read_exact(&mut received).await.expect("read");
    assert_eq!(&received, b"ping");
    tunnel.send_signal(signal(&node)).await.expect("signal");
    assert_eq!(relay.next_signal().await, Some(signal(&node)));
    drop(relay);
    assert_eq!(tunnel.accept().await.err(), Some(TransportError::Closed));
}

#[tokio::test]
async fn an_application_that_stopped_is_unavailable() {
    let apps = MemoryApps::default();
    assert_eq!(apps.dial(&app()).await.err(), Some(DialError::Unknown));
    let mut connections = apps.start(app());
    assert!(apps.dial(&app()).await.is_ok());
    assert!(connections.recv().await.is_some());
    drop(connections);
    assert_eq!(apps.dial(&app()).await.err(), Some(DialError::Unavailable));
}
