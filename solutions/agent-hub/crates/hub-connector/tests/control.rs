mod support;

use std::sync::atomic::Ordering;
use std::time::Duration;

use hub_connector::approval::{ApprovalFailure, Ask};
use hub_connector::channels::TcpDialers;
use hub_connector::cli::{Command, execute};
use hub_connector::enrolment::Enrolment;
use hub_connector::registry::{RegistryError, StoreError};
use hub_connector::session::CallError;
use hub_connector::toolkit::{ActionError, Toolkit};
use hub_identity::signer::{Signer as _, SignerError};
use hub_protocol::channel::{DenyCode, Role};
use hub_protocol::enrolment::{Invite, InviteError};
use hub_protocol::key::ClientId;
use hub_protocol::statement::StatementError;
use hub_transport::channel::ChannelError;
use support::{FakeNode, Keys, Person, alias, app, client, free_port, other_client, toolkit};

type Kit = Toolkit<Keys, Person, TcpDialers>;

async fn run(kit: &Kit, command: Command, input: &str) -> Result<String, ActionError> {
    let mut output = Vec::new();
    execute(command, kit, &mut input.as_bytes(), &mut output).await?;
    Ok(String::from_utf8(output).expect("text"))
}

async fn enrolled(kit: &Kit, node: &std::sync::Arc<FakeNode>) {
    let relay = node.listen().await;
    let command = Command::Enrol { alias: None };
    run(kit, command, &node.invite(relay))
        .await
        .expect("enrolment");
}

fn open(seconds: u32) -> Ask {
    Ask::Open {
        app: app(),
        duration_s: seconds,
    }
}

#[tokio::test]
async fn enrolment_shows_the_code_of_the_node_and_stores_it() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    let relay = node.listen().await;
    let invite = format!("  {}\n", node.invite(relay));
    let command = Command::Enrol { alias: None };
    let output = run(&kit, command.clone(), &invite).await.expect("enrol");
    let codes = node.codes();
    assert_eq!(codes.len(), 1);
    assert!(output.contains(&codes[0]), "{output}");
    assert!(output.contains("enrolled at work-shop as owner"));
    let registry = kit.registry.load().expect("registry");
    assert_eq!(registry.nodes()[0].endpoint, node.endpoint(relay));
    assert!(matches!(
        run(&kit, command, &invite).await,
        Err(ActionError::Store(StoreError::Registry(
            RegistryError::AlreadyEnrolled
        )))
    ));
}

#[tokio::test]
async fn a_malformed_invite_stops_before_any_connection_or_key() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    let relay = node.listen().await;
    let invite = node.invite(relay);
    for text in [
        "",
        "agenthub1:",
        &invite[..invite.len() - 1],
        "http://192.0.2.1",
    ] {
        let result = run(&kit, Command::Enrol { alias: None }, text).await;
        assert!(matches!(result, Err(ActionError::Invite(InviteError))));
    }
    assert_eq!(node.connections.load(Ordering::SeqCst), 0);
    assert!(kit.keys.approval.lock().expect("key").is_none());
}

#[tokio::test]
async fn an_invite_is_not_sent_to_a_node_with_another_key() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node, impostor) = (
        toolkit(directory.path()),
        FakeNode::new(1),
        FakeNode::new(2),
    );
    let replaced_relay = impostor.listen().await;
    let result = run(
        &kit,
        Command::Enrol { alias: None },
        &node.invite(replaced_relay),
    )
    .await;
    assert!(matches!(
        result,
        Err(ActionError::Call(CallError::Channel(
            ChannelError::WrongNode
        )))
    ));
    assert!(impostor.codes().is_empty());
    assert!(kit.registry.load().expect("registry").nodes().is_empty());
}

#[tokio::test]
async fn a_used_invite_is_refused_and_nothing_is_stored() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    node.invite_open.store(false, Ordering::SeqCst);
    let relay = node.listen().await;
    let result = run(&kit, Command::Enrol { alias: None }, &node.invite(relay)).await;
    let refused = CallError::Denied(DenyCode::DENY_CODE_ENROLMENT_REFUSED);
    assert!(matches!(result, Err(ActionError::Call(error)) if error == refused));
    assert!(kit.registry.load().expect("registry").nodes().is_empty());
}

#[tokio::test]
async fn access_is_opened_extended_and_closed() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    let (shop, terminal) = (alias("work-shop"), app());
    let command = Command::Open {
        node: shop.clone(),
        app: terminal.clone(),
        seconds: 900,
    };
    assert_eq!(
        run(&kit, command, "").await.expect("open"),
        "open for 15 min\n"
    );
    assert!(node.has_grant());
    let command = Command::Renew {
        node: shop.clone(),
        app: terminal.clone(),
        seconds: 3600,
    };
    assert_eq!(
        run(&kit, command, "").await.expect("renew"),
        "open for 1 h\n"
    );
    let seen = kit.consent.seen.lock().expect("seen").clone();
    assert!(seen.contains("Open terminal on work-shop for 15 min as owner?"));
    assert!(seen.contains("Extend terminal on work-shop: 1 h from now as owner?"));
    let command = Command::Close {
        node: shop,
        app: terminal,
    };
    let first = run(&kit, command.clone(), "").await.expect("close");
    assert_eq!(first, "closed\n");
    assert!(!node.has_grant());
    let second = run(&kit, command, "").await.expect("close");
    assert_eq!(second, "it was not open\n");
}

#[tokio::test]
async fn a_person_who_refuses_opens_nothing() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    kit.consent.refuses.store(true, Ordering::SeqCst);
    let result = kit.ask(&alias("work-shop"), &open(900)).await;
    let cancelled = ApprovalFailure::Signer(SignerError::Cancelled);
    assert!(matches!(result, Err(ActionError::Approval(error)) if error == cancelled));
    assert!(!node.has_grant());
}

#[tokio::test]
async fn a_statement_the_person_did_not_ask_for_is_never_shown() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    node.forged_duration.store(true, Ordering::SeqCst);
    let result = kit.ask(&alias("work-shop"), &open(900)).await;
    let forged = ApprovalFailure::Statement(StatementError::NotRequested);
    assert!(matches!(result, Err(ActionError::Approval(error)) if error == forged));
    assert!(kit.consent.seen.lock().expect("seen").is_empty());
}

#[tokio::test]
async fn a_new_approval_key_works_only_after_the_node_has_it() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    run(&kit, Command::NewKey, "").await.expect("new key");
    let shop = alias("work-shop");
    let result = kit.ask(&shop, &open(900)).await;
    let refused = ApprovalFailure::Call(CallError::Denied(DenyCode::DENY_CODE_SIGNATURE_INVALID));
    assert!(matches!(result, Err(ActionError::Approval(error)) if error == refused));
    node.invite_open.store(true, Ordering::SeqCst);
    let relay = kit.node(&shop).expect("node").endpoint.relay_address;
    let invite = node.invite(relay.parse().expect("address"));
    let output = run(&kit, Command::ReplaceKey, &invite)
        .await
        .expect("replace");
    assert!(output.contains(&node.codes()[1]));
    assert!(kit.ask(&shop, &open(900)).await.is_ok());
}

#[tokio::test]
async fn the_status_lists_own_access_new_apps_and_offline_nodes() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    let offline = FakeNode::new(2).endpoint(([127, 0, 0, 1], free_port()).into());
    kit.registry
        .update(|registry| registry.add(offline, Some(alias("away")), "away", vec![app()]))
        .expect("another node");
    node.apps.lock().expect("apps").push("editor".to_owned());
    node.grant(Duration::from_secs(600));
    let output = run(&kit, Command::Status { json: true }, "")
        .await
        .expect("status");
    let report: serde_json::Value = serde_json::from_str(&output).expect("json");
    assert_eq!(report["client_id"], client().as_str());
    let shop = &report["nodes"][0];
    assert_eq!(shop["state"], "online");
    assert_eq!(shop["role"], "owner");
    assert_eq!(shop["apps"][0]["address"], "127.0.0.2:41000");
    assert_eq!(shop["apps"][0]["remaining_s"], 600);
    assert_eq!(shop["apps"][1]["app"], "editor");
    assert_eq!(shop["apps"][1]["address"], "127.0.0.2:41001");
    assert_eq!(shop["apps"][1]["remaining_s"], serde_json::Value::Null);
    assert_eq!(shop["clock_problem"], "the date on the node is wrong");
    assert_eq!(shop["assistant_apps"][0]["app"], "tasks");
    assert_eq!(shop["assistant_apps"][0]["until_revoked"], true);
    assert_eq!(report["nodes"][1]["alias"], "away");
    assert_eq!(report["nodes"][1]["state"], "offline");
}

#[tokio::test]
async fn lock_needs_no_confirmation_and_shows_in_the_status() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    node.grant(Duration::from_secs(600));
    kit.consent.refuses.store(true, Ordering::SeqCst);
    let command = Command::Lock {
        node: alias("work-shop"),
    };
    let output = run(&kit, command, "").await.expect("lock");
    assert_eq!(output, "locked, 1 open access closed\n");
    let status = run(&kit, Command::Status { json: false }, "").await;
    let status = status.expect("status");
    for line in [
        "work-shop locked, owner",
        "clock: the date on the node is wrong",
        "tasks for the assistant, until revoked",
    ] {
        assert!(status.contains(line), "{status}");
    }
}

#[tokio::test]
async fn another_client_is_removed_with_a_confirmation() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    let other = other_client().public_key().digest().into();
    let command = Command::Revoke {
        node: alias("work-shop"),
        client: other,
    };
    assert_eq!(run(&kit, command, "").await.expect("revoke"), "done\n");
    let command = Command::Clients {
        node: alias("work-shop"),
    };
    let clients = run(&kit, command, "").await.expect("clients");
    assert_eq!(clients, format!("{} owner pc\n", client()));
}

#[tokio::test]
async fn the_history_names_the_client_that_was_acted_on() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    let command = Command::History {
        node: alias("work-shop"),
        before: 5,
    };
    let shown = run(&kit, command, "").await.expect("history");
    let other = ClientId::from(other_client().public_key().digest());
    let line = format!("4 1970-01-01T00:00:00Z pc: removed a client, for {other}\n");
    assert_eq!(shown, line);
}

#[tokio::test]
async fn an_unenrolled_device_gets_a_clear_answer() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    let relay = node.listen().await;
    kit.registry
        .update(|registry| registry.add(node.endpoint(relay), None, "shop", vec![app()]))
        .expect("node");
    let status = run(&kit, Command::Status { json: false }, "").await;
    let status = status.expect("status");
    assert!(status.contains("refused: this device is not enrolled at the node"));
}

#[tokio::test]
async fn only_an_assistant_enrols_without_an_approval_key() {
    for (role, accepted) in [
        (Role::ROLE_ASSISTANT, true),
        (Role::ROLE_VIEWER, false),
        (Role::ROLE_OWNER, false),
    ] {
        let directory = tempfile::tempdir().expect("directory");
        let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
        *node.role.lock().expect("role") = role;
        let relay = node.listen().await;
        let invite = Invite::parse(&node.invite(relay)).expect("invite");
        let enrolment = Enrolment::begin(&kit.channels, invite, None)
            .await
            .expect("channel");
        let code = enrolment.code().to_owned();
        let result = enrolment.enrol().await;
        assert_eq!(node.codes(), [code]);
        match result {
            Ok(enrolled) => assert!(accepted && enrolled.role == role),
            Err(error) => assert!(!accepted && error == CallError::NoApprovalKey, "{error}"),
        }
    }
}

#[tokio::test]
async fn a_missing_approval_key_never_replaces_one() {
    let directory = tempfile::tempdir().expect("directory");
    let (kit, node) = (toolkit(directory.path()), FakeNode::new(1));
    enrolled(&kit, &node).await;
    node.invite_open.store(true, Ordering::SeqCst);
    let relay = kit.node(&alias("work-shop")).expect("node").endpoint;
    let relay = relay.relay_address.parse().expect("address");
    let invite = Invite::parse(&node.invite(relay)).expect("invite");
    let enrolment = Enrolment::begin(&kit.channels, invite, None)
        .await
        .expect("channel");
    let result = enrolment.replace_approval_key().await;
    assert_eq!(result, Err(CallError::NoApprovalKey));
    assert!(node.invite_open.load(Ordering::SeqCst));
}
