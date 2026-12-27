#![cfg(unix)]

use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use agent_work::{
    AgentChoice, AgentWork as _, ListWork, SendWork, StartWork, WorkList as _, WorkState,
};
use agent_work_hub::{EnrolError, Failure, HubState, HubWork, StateError, enrol};
use hub_connector::channels::{Channels, TcpDialers};
use hub_connector::enrolment::Enrolment;
use hub_connector::session::{CallError, Session};
use hub_guard::config::{ConfigError, ConfigSource, NodeConfig};
use hub_guard::control::{Command, ControlClient, EnrolmentStep, Reply, RoleName};
use hub_guard::platform::SystemClock;
use hub_guard::relay::store_join_token;
use hub_guard::service::{Guard, Settings, StartError, System, initialise};
use hub_identity::attestation::{AttestationError, AttestationVerifier, KeyClaim};
use hub_identity::entropy::SystemEntropy;
use hub_identity::signer::{ApprovalSigner as _, Signer as _};
use hub_protocol::adapter::adapter_to_guard::Body as FromAdapter;
use hub_protocol::adapter::guard_to_adapter::Body as FromGuard;
use hub_protocol::adapter::{AdapterToGuard, GuardToAdapter};
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::task_request::Request;
use hub_protocol::channel::{
    AgentOption, Attestation, ChallengeRequest, Denied, DenyCode, GrantAction, Target, TargetList,
    TaskList, TaskResponse, TaskResult, TaskState, TaskStatus,
};
use hub_protocol::common::VersionRange;
use hub_protocol::contract::{ADAPTER_VERSIONS, GRANT_PAYLOAD_TYPE};
use hub_protocol::enrolment::Invite;
use hub_protocol::key::ClientId;
use hub_relay::metrics::Metrics;
use hub_relay::relay::{Relay, RelayLimits};
use hub_relay::store::Store;
use hub_testing::{MemorySignals, TestApproval, signer};
use hub_transport::ByteStream;
use hub_transport::framed::Framed;
use hub_transport::join_token::JoinToken;
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;
use tokio::net::{TcpListener, UnixStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

const RELAY: u8 = 250;
const OWNER: u8 = 1;
const APP: &str = "tasks";
const HOLD: Duration = Duration::from_secs(10);

struct FixedConfig(String);

impl ConfigSource for FixedConfig {
    fn read(&self) -> Result<NodeConfig, ConfigError> {
        NodeConfig::parse(self.0.as_bytes())
    }
}

struct NoAttestation;

impl AttestationVerifier for NoAttestation {
    fn verify(
        &self,
        _attestation: &Attestation,
        _claim: &KeyClaim<'_>,
    ) -> Result<(), AttestationError> {
        Err(AttestationError::Refused)
    }
}

struct Node {
    directory: TempDir,
    state: TempDir,
    relay: Option<String>,
    _relay: Relay<MemorySignals>,
    _stop: oneshot::Sender<()>,
    _running: JoinHandle<Result<(), StartError>>,
}

fn directory() -> TempDir {
    tempfile::Builder::new()
        .prefix("hub")
        .tempdir_in("/tmp")
        .expect("directory")
}

async fn listener() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("port");
    let address = listener.local_addr().expect("address").to_string();
    (listener, address)
}

async fn start_relay(token: &JoinToken) -> (Relay<MemorySignals>, String, String) {
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let digest = Sha256::digest(token.as_bytes()).into();
    let added = store.add_token(digest, SystemTime::now()).await;
    assert!(added.expect("token"));
    let relay = Relay::new(
        Arc::new(signer(RELAY)),
        store,
        MemorySignals::default(),
        RelayLimits::default(),
        Arc::new(Metrics::default()),
    )
    .expect("relay");
    let (nodes, node_address) = listener().await;
    let (clients, client_address) = listener().await;
    relay.start(nodes, clients);
    (relay, node_address, client_address)
}

impl Node {
    async fn start() -> Self {
        Self::start_with(None).await
    }

    async fn start_with(advertised: Option<String>) -> Self {
        let token = JoinToken::generate();
        let (relay, node_address, client_address) = start_relay(&token).await;
        let relay_name = client_address.replace("127.0.0.1", "localhost");
        let override_address = advertised.is_some().then_some(relay_name);
        let client_address = advertised.unwrap_or(client_address);
        let directory = directory();
        let state = directory.path().to_owned();
        let owner = std::fs::metadata(&state).expect("metadata");
        let (uid, gid) = (owner.uid(), owner.gid());
        initialise(&state, &SystemEntropy).expect("initialised");
        store_join_token(&state, &token.to_text()).expect("stored");
        let relay_key = hex::encode(signer(RELAY).public_key().digest().as_bytes());
        let config = format!(
            "
node_name: lab
relay_address: {node_address}
relay_key: {relay_key}
client_relay_address: {client_address}
apps:
  terminal:
    connect: tcp:127.0.0.1:9
    max_duration_s: {{owner: 3600, viewer: 3600}}
  tasks:
    adapter: {{uid: {uid}, gid: {gid}, modes: [tasks]}}
    assistant: until_revoked
"
        );
        let clock = Arc::new(SystemClock);
        let guard = Guard::open(
            Settings {
                state: state.clone(),
                control_socket: control_socket(&state),
                adapters: state,
                administrator: uid,
                metrics_listen: None,
            },
            System {
                clock: clock.clone(),
                entropy: Arc::new(SystemEntropy),
                attestation: Arc::new(NoAttestation),
                config: Arc::new(FixedConfig(config)),
            },
        )
        .expect("guard");
        let (stop, stopped) = oneshot::channel::<()>();
        let (ready, is_ready) = oneshot::channel();
        let running =
            tokio::spawn(
                guard.serve(clock, move || ready.send(()).expect("waited for"), async {
                    let _ = stopped.await;
                }),
            );
        is_ready.await.expect("ready");
        Self {
            directory,
            state: self::directory(),
            relay: override_address,
            _relay: relay,
            _stop: stop,
            _running: running,
        }
    }

    fn hub(&self) -> HubState {
        HubState::open(self.state.path(), self.relay.as_deref()).expect("state")
    }

    async fn control(&self) -> ControlClient {
        ControlClient::connect(&control_socket(self.directory.path()))
            .await
            .expect("control")
    }

    async fn invite(&self, role: RoleName) -> (ControlClient, String) {
        let app = match role {
            RoleName::Assistant => APP,
            RoleName::Owner | RoleName::Viewer => "terminal",
        };
        let mut control = self.control().await;
        let command = Command::Enrol {
            name: "client".to_owned(),
            role,
            apps: vec![app.to_owned()],
            require_attestation: false,
        };
        let reply = control.call(&command).await.expect("invite");
        let Reply::Enrolment(EnrolmentStep::Invite { text, .. }) = reply else {
            panic!("{reply:?}");
        };
        (control, text)
    }

    async fn enrol_hub(&self) -> String {
        let (control, invite) = self.invite(RoleName::Assistant).await;
        let confirming = tokio::spawn(confirm(control));
        let output = enrol_with(&self.hub(), &invite).await.expect("enrolled");
        let code = confirming.await.expect("confirmed");
        assert!(output.contains(&code), "{output}");
        output
    }

    async fn enrol_owner(&self) -> (Session<impl ByteStream + use<>>, TestApproval) {
        let approval = TestApproval::ecdsa(OWNER + 100);
        let channels = Channels::new(TcpDialers, signer(OWNER), HOLD).expect("channels");
        let (control, invite) = self.invite(RoleName::Owner).await;
        let invite = Invite::parse(&invite).expect("invite");
        let endpoint = hub_connector::enrolment::endpoint(&invite);
        let enrolment = Enrolment::begin(&channels, invite, Some(approval.key().clone()))
            .await
            .expect("channel");
        let confirming = tokio::spawn(confirm(control));
        enrolment.enrol().await.expect("owner");
        confirming.await.expect("confirmed");
        let session = channels.session(&endpoint).await.expect("session");
        (session, approval)
    }

    async fn open_tasks(&self) {
        let (mut owner, approval) = self.enrol_owner().await;
        let target: ClientId = self.hub().channels().expect("channels").client();
        let wish = ChallengeRequest {
            action: GrantAction::GRANT_ACTION_OPEN.into(),
            target_client_id: target.to_string(),
            app_id: APP.to_owned(),
            until_revoked: true,
            ..ChallengeRequest::default()
        };
        let Response::Challenge(challenge) = owner.call(wish).await.expect("challenge") else {
            panic!("no challenge");
        };
        let signed = approval
            .sign(GRANT_PAYLOAD_TYPE, &challenge.statement)
            .expect("signed");
        let accepted = owner.call(signed).await.expect("grant");
        assert!(matches!(accepted, Response::ApprovalAccepted(_)));
    }
}

fn control_socket(state: &Path) -> PathBuf {
    state.join("control.sock")
}

async fn confirm(mut control: ControlClient) -> String {
    let reply = control.receive().await.expect("candidate");
    let Reply::Enrolment(EnrolmentStep::Candidate { code, .. }) = reply else {
        panic!("{reply:?}");
    };
    control.call(&Command::Confirm).await.expect("finished");
    code
}

async fn enrol_with(state: &HubState, invite: &str) -> Result<String, EnrolError> {
    let mut output = Vec::new();
    enrol(state, &mut invite.as_bytes(), &mut output).await?;
    Ok(String::from_utf8(output).expect("text"))
}

type Seen = Arc<Mutex<Vec<Request>>>;

fn task(state: TaskState) -> TaskStatus {
    TaskStatus {
        task_id: "task-1".to_owned(),
        alias: "lab".to_owned(),
        state: state.into(),
        started_at_unix_ms: 1,
        updated_at_unix_ms: 2,
        turn: 2,
        ..TaskStatus::default()
    }
}

fn adapter_answer(request: &Request) -> TaskResponse {
    let response = match request {
        Request::Targets(_) => TargetList {
            aliases: vec!["lab".to_owned(), "old".to_owned()],
            targets: vec![Target {
                alias: "lab".to_owned(),
                agents: vec![AgentOption {
                    provider: "runner".to_owned(),
                    model: "model-x".to_owned(),
                    efforts: vec!["low".to_owned()],
                    ..AgentOption::default()
                }],
                ..Target::default()
            }],
            ..TargetList::default()
        }
        .into(),
        Request::Start(start) if start.title == "not today" => Denied {
            code: DenyCode::DENY_CODE_AGENT_NOT_ALLOWED.into(),
            ..Denied::default()
        }
        .into(),
        Request::Start(start) if start.alias == "lab" => task(TaskState::TASK_STATE_RUNNING).into(),
        Request::Start(_) => Denied {
            code: DenyCode::DENY_CODE_TARGET_UNKNOWN.into(),
            ..Denied::default()
        }
        .into(),
        Request::Status(_) => task(TaskState::TASK_STATE_NEEDS_APPROVAL).into(),
        Request::Send(send) if send.text == "go on" => task(TaskState::TASK_STATE_RUNNING).into(),
        Request::Send(_) => Denied {
            code: DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER.into(),
            ..Denied::default()
        }
        .into(),
        Request::List(_) => TaskList {
            tasks: vec![
                task(TaskState::TASK_STATE_RUNNING),
                task(TaskState::TASK_STATE_FINISHED),
            ],
            ..TaskList::default()
        }
        .into(),
        Request::Result(result) if result.after_turn >= 2 => TaskResult {
            status: task(TaskState::TASK_STATE_RUNNING).into(),
            ..TaskResult::default()
        }
        .into(),
        Request::Result(_) => TaskResult {
            completed_turn: 2,
            status: task(TaskState::TASK_STATE_FINISHED).into(),
            text: "all green".to_owned(),
            ..TaskResult::default()
        }
        .into(),
        Request::Stop(_) => task(TaskState::TASK_STATE_STOPPED).into(),
    };
    TaskResponse {
        response,
        ..TaskResponse::default()
    }
}

async fn start_adapter(node: &Node) -> Seen {
    let socket = node.directory.path().join("tasks.tasks.sock");
    let stream = UnixStream::connect(socket).await.expect("adapter socket");
    let seen = Seen::default();
    let calls = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut framed = Framed::new(stream);
        while let Ok(frame) = framed.read::<GuardToAdapter>().await {
            let call = match frame.body {
                Some(FromGuard::Task(call)) => call,
                Some(FromGuard::TaskAccess(_)) => continue,
                _ => return,
            };
            let request = call.request.request.clone().expect("request");
            let answer = AdapterToGuard {
                versions: VersionRange::from(ADAPTER_VERSIONS).into(),
                request_id: frame.request_id,
                body: Some(FromAdapter::from(adapter_answer(&request))),
                ..AdapterToGuard::default()
            };
            calls.lock().expect("calls").push(request);
            if framed.write(&answer).await.is_err() {
                return;
            }
        }
    });
    seen
}

fn start(target: &str) -> StartWork {
    StartWork {
        target: Some(target.to_owned()),
        text: "fix it".to_owned(),
        idempotency_key: "key-1".to_owned(),
        ..StartWork::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_assistant_enrols_and_works_only_while_the_owner_allows_it() {
    let node = Node::start().await;
    let output = node.enrol_hub().await;
    assert!(output.contains("enrolled at lab as assistant"), "{output}");
    let key = node.state.path().join("channel.key");
    let mode = std::fs::metadata(key).expect("key").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let calls = start_adapter(&node).await;
    let work = HubWork::open(&node.hub()).expect("work");
    let closed = work.targets().await.expect_err("no grant");
    assert_eq!(closed.code, Failure::NoGrant.code());
    assert!(calls.lock().expect("calls").is_empty());

    node.open_tasks().await;
    let targets = work.targets().await.expect("targets");
    assert_eq!(targets[0].id, "lab");
    let started = work.start(start("lab")).await.expect("started");
    assert_eq!(started.id, "task-1");
    let status = work.status("task-1").await.expect("status");
    assert_eq!(status.state, WorkState::WaitsForOwner);
    assert_eq!(status.detail["waitsFor"], "approval");
    let result = work.result("task-1", 0).await.expect("result");
    assert_eq!(
        (result.state, result.text.as_str()),
        (WorkState::Finished, "all green")
    );
    assert_eq!(result.cursor, Some(2));
    let stopped = work.stop("task-1").await.expect("stopped");
    assert_eq!(stopped["status"], "stopped");
    let sent = SendWork {
        id: "task-1".to_owned(),
        text: "yes, do it".to_owned(),
        idempotency_key: "key-2".to_owned(),
    };
    let waiting = work.send(sent).await.expect_err("waits for the owner");
    assert_eq!(waiting.code, Failure::WaitsForOwner.code());
    let unknown = work.start(start("other")).await.expect_err("unknown");
    assert_eq!(unknown.code, Failure::TargetUnknown.code());
    let Some(Request::Start(first)) = calls.lock().expect("calls").get(1).cloned() else {
        panic!("no start");
    };
    assert_eq!(
        (first.text.as_str(), first.idempotency_key.as_str()),
        ("fix it", "key-1")
    );

    node.control()
        .await
        .call(&Command::Lock)
        .await
        .expect("locked");
    let locked = work.targets().await.expect_err("locked");
    assert_eq!(locked.code, Failure::Locked.code());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cursor_of_a_message_waits_for_its_own_turn() {
    let node = Node::start().await;
    node.enrol_hub().await;
    node.open_tasks().await;
    let calls = start_adapter(&node).await;
    let work = HubWork::open(&node.hub()).expect("work");
    let message = SendWork {
        id: "task-1".to_owned(),
        text: "go on".to_owned(),
        idempotency_key: "key-1".to_owned(),
    };
    let sent = work.send(message).await.expect("sent");
    assert_eq!(sent.cursor, 1);
    assert_eq!(sent.detail["afterSeq"], 1);
    let result = work.result("task-1", sent.cursor).await.expect("result");
    assert_eq!(
        (result.state, result.cursor),
        (WorkState::Finished, Some(2))
    );
    assert_eq!(result.detail["completedSeq"], 2);
    let later = work.result("task-1", 2).await.expect("no later turn");
    assert_eq!((later.state, later.cursor), (WorkState::Running, None));
    let asked: Vec<u64> = calls
        .lock()
        .expect("calls")
        .iter()
        .filter_map(|call| match call {
            Request::Result(result) => Some(result.after_turn),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [1, 2]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_keeps_the_order_of_the_node_and_its_limits() {
    let node = Node::start().await;
    node.enrol_hub().await;
    node.open_tasks().await;
    let _calls = start_adapter(&node).await;
    let work = HubWork::open(&node.hub()).expect("work");
    let list = |limit, recent_hours| {
        work.list(ListWork {
            limit,
            recent_hours,
        })
    };
    let all = list(20, None).await.expect("list");
    assert_eq!(all["threads"][0]["threadId"], "task-1");
    assert_eq!(all["threads"][0]["status"], "running");
    assert_eq!(all["threads"][0]["turn"], 2);
    assert_eq!(all["threads"][1]["status"], "idle");
    let one = list(1, None).await.expect("list");
    assert_eq!(one["threads"].as_array().map(Vec::len), Some(1));
    let recent = list(20, Some(1)).await.expect("list");
    assert_eq!(recent, serde_json::json!({ "threads": [] }));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_guard_enrols_no_other_role_without_an_approval_key() {
    let node = Node::start().await;
    for role in [RoleName::Owner, RoleName::Viewer] {
        let (_control, invite) = node.invite(role).await;
        let refused = enrol_with(&node.hub(), &invite).await;
        let expected = CallError::Denied(DenyCode::DENY_CODE_ENROLMENT_REFUSED);
        assert!(matches!(refused, Err(EnrolError::Call(error)) if error == expected));
        let opened = HubWork::open(&node.hub()).err();
        assert!(matches!(opened, Some(StateError::NotEnrolled)));
    }
    node.enrol_hub().await;
    let (_control, invite) = node.invite(RoleName::Assistant).await;
    let again = enrol_with(&node.hub(), &invite).await;
    assert!(matches!(again, Err(EnrolError::AlreadyEnrolled)));
}

#[tokio::test(flavor = "multi_thread")]
async fn unsuitable_calls_never_reach_the_node() {
    let node = Node::start().await;
    node.enrol_hub().await;
    node.open_tasks().await;
    let calls = start_adapter(&node).await;
    let work = HubWork::open(&node.hub()).expect("work");
    let nowhere = StartWork {
        target: None,
        ..start("lab")
    };
    let long = StartWork {
        text: "x".repeat(12 * 1024 + 1),
        ..start("lab")
    };
    for (request, failure) in [(nowhere, Failure::TargetNeeded), (long, Failure::TextSize)] {
        let refused = work.start(request).await.expect_err("refused");
        assert_eq!(refused.code, failure.code());
    }
    for id in ["", "a b", "other\n"] {
        let refused = work.stop(id).await.expect_err("refused");
        assert_eq!(refused.code, Failure::TaskUnknown.code());
    }
    assert!(calls.lock().expect("calls").is_empty());
    let foreign = work.status("task-2").await.expect_err("another task");
    assert_eq!(foreign.code, Failure::Protocol.code());
}

fn wish(target: &str, model: &str, effort: Option<&str>) -> StartWork {
    StartWork {
        agent: AgentChoice {
            model: Some(model.to_owned()),
            effort: effort.map(str::to_owned),
            ..AgentChoice::default()
        },
        title: Some("\u{e9}".repeat(300)),
        ..start(target)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_sent_only_when_the_node_offers_it() {
    let node = Node::start().await;
    node.enrol_hub().await;
    node.open_tasks().await;
    let calls = start_adapter(&node).await;
    let work = HubWork::open(&node.hub()).expect("work");
    let on_a_machine = StartWork {
        agent: AgentChoice {
            machine: Some("other".to_owned()),
            ..AgentChoice::default()
        },
        ..start("lab")
    };
    for (request, failure) in [
        (wish("old", "model-x", None), Failure::AgentChosenByNode),
        (wish("lab", "model-y", None), Failure::AgentNotAllowed),
        (
            wish("lab", "model-x", Some("max")),
            Failure::AgentNotAllowed,
        ),
        (wish("away", "model-x", None), Failure::TargetUnknown),
        (on_a_machine, Failure::AgentNotAllowed),
    ] {
        let refused = work.start(request).await.expect_err("refused");
        assert_eq!(refused.code, failure.code());
    }
    let is_start = |call: &&Request| matches!(call, Request::Start(_));
    assert_eq!(
        calls.lock().expect("calls").iter().filter(is_start).count(),
        0
    );

    let allowed = wish("lab", "model-x", Some("low"));
    work.start(allowed).await.expect("started");
    let sent = calls.lock().expect("calls").pop();
    let Some(Request::Start(sent)) = sent else {
        panic!("no start");
    };
    assert_eq!(sent.title.chars().count(), 200);
    let agent = sent.agent.as_option().expect("agent");
    assert_eq!(
        [&agent.provider, &agent.model, &agent.effort],
        ["", "model-x", "low"]
    );
    let changed = StartWork {
        title: Some("not today".to_owned()),
        ..start("lab")
    };
    let refused = work.start(changed).await.expect_err("refused by the node");
    assert_eq!(refused.code, Failure::AgentNotAllowed.code());
}

struct Closed;

impl Write for Closed {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_enrols_when_the_code_cannot_be_shown() {
    let node = Node::start().await;
    let (_control, invite) = node.invite(RoleName::Assistant).await;
    let result = enrol(&node.hub(), &mut invite.as_bytes(), &mut Closed).await;
    assert!(matches!(result, Err(EnrolError::Terminal(_))));
    assert!(matches!(
        node.hub().endpoint(),
        Err(StateError::NotEnrolled)
    ));
}

async fn closed_address() -> String {
    listener().await.1
}

#[tokio::test(flavor = "multi_thread")]
async fn the_configured_relay_name_wins_over_the_invite_and_the_registry() {
    let node = Node::start_with(Some(closed_address().await)).await;
    let enrolled = node.enrol_hub().await;
    assert!(enrolled.contains("enrolled at lab"), "{enrolled}");

    let moved = HubState::open(node.state.path(), Some("relay.example:7444")).expect("state");
    let address = moved.endpoint().expect("endpoint");
    assert_eq!(address.relay_address, "relay.example:7444");
    let same_node = node.hub().endpoint().expect("endpoint");
    assert_eq!(address.node_key, same_node.node_key);

    let work = HubWork::open(&node.hub()).expect("work");
    let closed = work.targets().await.expect_err("no grant");
    assert_eq!(closed.code, Failure::NoGrant.code());
}

const PATIENCE: Duration = Duration::from_secs(15);

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_is_away_is_named_within_seconds() {
    let away = closed_address().await;
    let node = Node::start().await;
    let (_control, invite) = node.invite(RoleName::Assistant).await;
    let new = HubState::open(node.state.path(), Some(&away)).expect("state");
    let enrolled = Node::start().await;
    enrolled.enrol_hub().await;
    let hub = HubState::open(enrolled.state.path(), Some(&away)).expect("state");
    let work = HubWork::open(&hub).expect("work");
    let both = async { tokio::join!(enrol_with(&new, &invite), work.targets()) };
    let (enrolment, call) = tokio::time::timeout(PATIENCE, both).await.expect("in time");
    let error = enrolment.expect_err("away").to_string();
    assert!(error.contains(&away), "{error}");
    assert_eq!(call.expect_err("away").code, Failure::RelayAway.code());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_accepts_and_stays_silent_does_not_hold_a_call() {
    let node = Node::start().await;
    node.enrol_hub().await;
    let (_silent, address) = listener().await;
    let hub = HubState::open(node.state.path(), Some(&address)).expect("state");
    let work = HubWork::open(&hub).expect("work");
    let refused = tokio::time::timeout(PATIENCE, work.targets()).await;
    let error = refused.expect("in time").expect_err("silent");
    assert_eq!(error.code, Failure::NodeAway.code());
}
