mod support;

use std::path::PathBuf;
use std::time::Duration;

use buffa::Message as _;
use data_encoding::BASE64;
use hub_guard::config::ConfigSource as _;
use hub_guard::control::{Command, Reply};
use hub_identity::file::replace_private;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{ChallengeRequest, GrantAction, ListGrants};

use support::*;

const YEAR: Duration = Duration::from_secs(365 * 24 * 3600);

fn file(node: &TestNode) -> PathBuf {
    node.directory.path().join("grants.json")
}

fn put(node: &TestNode, content: impl AsRef<[u8]>) {
    replace_private(&file(node), content.as_ref()).expect("write");
}

async fn opened() -> TestNode {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    node.enrol(&assistant()).await;
    let accepted = owner
        .approve(&phone(), assistant().open_until_revoked())
        .await;
    let grant = accepted.grant.as_option().expect("grant");
    assert!(grant.until_revoked);
    assert_eq!(grant.remaining_s, 0);
    assert!(is_open(&node));
    node
}

fn is_open(node: &TestNode) -> bool {
    let announced = node.access.task_grants().borrow().clone();
    let told = announced
        .get(&app(TASKS))
        .is_some_and(|clients| clients.contains(&assistant().id()));
    let grants = node.access.open_grants();
    let listed = grants.iter().any(|grant| grant.key.app == app(TASKS));
    assert_eq!(told, listed);
    listed
}

async fn restarted(node: TestNode) -> TestNode {
    node.restart().await.expect("restarted")
}

fn close(client: &Device) -> Command {
    Command::CloseGrant {
        client: client.id().to_string(),
        app: TASKS.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_outlives_years_and_restarts_but_a_timed_grant_does_not() {
    let node = opened().await;
    let mut owner = node.connect(phone().seed, 7).await;
    owner.approve(&phone(), phone().open(HOUR)).await;
    let before = node.access.open_grants();
    assert_eq!(before.len(), 2);
    let node = restarted(node).await;
    assert!(is_open(&node));
    let after = node.access.open_grants();
    assert_eq!(after.len(), 1);
    assert!(before.contains(&after[0]));
    node.clock.advance(YEAR);
    node.access.enforce();
    assert!(is_open(&node));
    let node = restarted(node).await;
    assert!(is_open(&node));
    let mut owner = node.connect(phone().seed, 8).await;
    let Response::Grants(list) = owner.ask(ListGrants::default()).await else {
        panic!("no list");
    };
    assert!(list.grants[0].until_revoked);
}

#[tokio::test(flavor = "multi_thread")]
async fn it_stays_closed_after_a_local_or_a_signed_close() {
    let node = opened().await;
    let reply = node.command(close(&assistant())).await;
    assert_eq!(reply, Reply::Closed { was_open: true });
    assert!(!is_open(&node));
    let node = restarted(node).await;
    assert!(!is_open(&node));

    let mut owner = node.connect(phone().seed, 7).await;
    owner
        .approve(&phone(), assistant().open_until_revoked())
        .await;
    assert!(is_open(&node));
    let wish = assistant().wish(GrantAction::GRANT_ACTION_CLOSE, 0);
    owner.approve(&phone(), wish).await;
    assert!(!is_open(&node));
    assert!(!is_open(&restarted(node).await));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_ends_it_for_good() {
    let node = opened().await;
    node.command(Command::Lock).await;
    assert!(!is_open(&node));
    let node = restarted(node).await;
    assert!(!is_open(&node));
    node.command(Command::Unlock).await;
    assert!(!is_open(&node));
    assert!(!is_open(&restarted(node).await));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_starts_locked_drops_what_an_older_file_still_says() {
    let node = opened().await;
    let kept = std::fs::read(file(&node)).expect("file");
    node.command(Command::Lock).await;
    put(&node, kept);
    let node = restarted(node).await;
    assert!(!is_open(&node));
    node.command(Command::Unlock).await;
    assert!(!is_open(&restarted(node).await));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_goes_with_the_client_and_with_the_owner_who_opened_it() {
    for gone in [assistant(), phone()] {
        let node = opened().await;
        let client = gone.id().to_string();
        node.command(Command::Revoke { client }).await;
        assert!(!is_open(&node));
        assert!(!file(&node).exists());
        let node = restarted(node).await;
        assert!(!is_open(&node));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_is_gone_from_the_list_has_no_grant() {
    let node = opened().await;
    let kept = std::fs::read(file(&node)).expect("file");
    let client = assistant().id().to_string();
    node.command(Command::Revoke { client }).await;
    put(&node, kept);
    let node = restarted(node).await;
    assert!(!is_open(&node));
    assert!(!file(&node).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_file_opens_nothing() {
    let changes: [fn(&str) -> String; 5] = [
        |text| text[..text.len() / 2].to_owned(),
        |text| text.replace("\"format\": 1", "\"format\": 2"),
        |text| {
            let (head, tail) = text.split_once("\"approval\": \"").expect("approval");
            let (approval, tail) = tail.split_once('"').expect("end");
            let middle = approval.len() / 2;
            let other = if approval.as_bytes()[middle] == b'A' {
                "B"
            } else {
                "A"
            };
            let (left, right) = (&approval[..middle], &approval[middle + 1..]);
            format!("{head}\"approval\": \"{left}{other}{right}\"{tail}")
        },
        |text| text.replace("\"approval\"", "\"unknown\""),
        |_| String::new(),
    ];
    for change in changes {
        let node = opened().await;
        let text = std::fs::read_to_string(file(&node)).expect("file");
        let changed = change(&text);
        assert_ne!(changed, text);
        put(&node, changed);
        let node = restarted(node).await;
        assert!(!is_open(&node));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_file_opens_nothing() {
    let node = opened().await;
    std::fs::remove_file(file(&node)).expect("remove");
    assert!(!is_open(&restarted(node).await));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_open_to_others_opens_nothing() {
    use std::os::unix::fs::PermissionsExt as _;

    let node = opened().await;
    let open = std::fs::Permissions::from_mode(0o644);
    std::fs::set_permissions(file(&node), open).expect("mode");
    assert!(!is_open(&restarted(node).await));
}

#[tokio::test(flavor = "multi_thread")]
async fn another_approval_of_the_owner_in_the_file_opens_nothing() {
    for wish in [
        phone().open(HOUR),
        assistant().wish(GrantAction::GRANT_ACTION_CLOSE, 0),
    ] {
        let node = opened().await;
        let mut owner = node.connect(phone().seed, 7).await;
        let envelope = phone().sign(&owner.challenge(wish).await);
        let other = BASE64.encode(&envelope.encode_to_vec());
        let stored = std::fs::read_to_string(file(&node)).expect("file");
        let (head, tail) = stored.split_once("\"approval\": \"").expect("approval");
        let (_, tail) = tail.split_once('"').expect("end");
        put(&node, format!("{head}\"approval\": \"{other}\"{tail}"));
        assert!(!is_open(&restarted(node).await));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_waits_through_an_unusable_configuration_and_ends_with_the_app() {
    let node = opened().await;
    let text = node.config.0.lock().expect("configuration").clone();
    node.config.set("nonsense");
    node.access.apply_config(node.config.read());
    let client = node.access.enrolled_clients();
    let client = client.iter().find(|client| client.id() == assistant().id());
    let client = client.expect("client").clone();
    assert!(node.access.task_grant(&client).is_err());
    node.config.set(&text);
    node.access.apply_config(node.config.read());
    assert_eq!(node.access.task_grant(&client), Ok(app(TASKS)));

    let without = text.split("  tasks:").next().expect("head").to_owned();
    node.config.set(&without);
    node.access.apply_config(node.config.read());
    assert!(!is_open(&node));
    node.config.set(&text);
    node.access.apply_config(node.config.read());
    assert!(!is_open(&node));
    assert!(!is_open(&restarted(node).await));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_that_cannot_be_stored_does_not_open() {
    use std::os::unix::fs::PermissionsExt as _;

    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    node.enrol(&assistant()).await;
    let mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(node.directory.path(), mode).expect("mode");
    };
    let wish: ChallengeRequest = assistant().open_until_revoked();
    let envelope = phone().sign(&owner.challenge(wish).await);
    mode(0o500);
    let answer = owner.ask(envelope).await;
    mode(0o700);
    assert!(matches!(answer, Response::Denied(_)), "{answer:?}");
    assert!(!is_open(&node));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_close_that_cannot_be_stored_holds_and_the_node_stays_locked() {
    use std::os::unix::fs::PermissionsExt as _;

    let node = opened().await;
    let mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(node.directory.path(), mode).expect("mode");
    };
    mode(0o500);
    node.refused_command(Command::Lock).await;
    assert!(!is_open(&node));
    node.refused_command(Command::Unlock).await;
    assert!(node.access.is_locked());
    mode(0o700);
    node.access.enforce();
    assert!(!file(&node).exists());
    node.command(Command::Unlock).await;
    assert!(!is_open(&restarted(node).await));
}
