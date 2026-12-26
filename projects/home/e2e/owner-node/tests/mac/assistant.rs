use std::io::{BufRead, BufReader, Write as _};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use agent_hub_e2e::client::{Channel, Device, assistant, phone};
use agent_hub_e2e::relay::RelayProcess;
use hub_protocol::channel::__buffa::oneof::{task_request, task_response};
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{DenyCode, GetTaskStatus, SendToTask, StartTask, TaskRequest};
use hub_protocol::enrolment::Invite;
use hub_protocol::key::KeyDigest;
use owner_node::layout::{ASSISTANT_APP, CONTROL_SOCKET, GUARD_PROGRAM, T3_DATA, installed};
use owner_node_e2e::{Lab, contained, eventually};
use tokio::net::TcpStream;
use tokio::runtime::Runtime;

const LAUNCH: &str = "t3_thread_launch";
const STOP: &str = "t3_thread_interrupt";
const NAME: &str = "work";
const CLOSED_WITHIN: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_secs(2);

struct Hub<'a> {
    lab: &'a Lab,
    runtime: Runtime,
    relay: RelayProcess,
    key: KeyDigest,
}

type Task = Result<String, DenyCode>;

fn running_parts(lab: &Lab) -> usize {
    let parts = lab.record().parts;
    parts.values().filter(|part| part.process.is_some()).count()
}

fn part_of(lab: &Lab, name: &str) -> Option<u32> {
    let mut parts = lab.record().parts.into_iter();
    let (_, state) = parts.find(|(part, _)| part.name() == name)?;
    state.process.map(|process| process.id)
}

fn invite_from(output: &mut BufReader<ChildStdout>) -> Invite {
    let lines = output.lines().map(|line| line.expect("line"));
    let mut invites = lines.filter_map(|line| Invite::parse(line.trim()).ok());
    invites.next().expect("an invite")
}

fn enrol(
    lab: &Lab,
    relay: &RelayProcess,
    runtime: &Runtime,
    device: &Device,
    by: &mut Command,
) -> KeyDigest {
    let mut child = by
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("enrolment");
    let mut stdin: ChildStdin = child.stdin.take().expect("stdin");
    let mut output = BufReader::new(child.stdout.take().expect("stdout"));
    let invite = invite_from(&mut output);
    assert_eq!(
        invite.relay_address,
        lab.config_for(relay).client_relay_address
    );
    let answer = runtime.block_on(async {
        let mut channel = device.dial(relay.ports.clients, invite.node_key).await;
        let code = channel.prepare(device).await;
        channel.send(device.enrol_request(&invite.secret)).await;
        let shown = tokio::task::spawn_blocking(move || {
            let mut lines = output.lines().map(|line| line.expect("line"));
            let code = lines.find_map(|line| line.strip_prefix("code ").map(str::to_owned));
            (code.expect("a code"), lines.count())
        });
        stdin.write_all(b"yes\n").expect("confirmed");
        let (shown, _) = shown.await.expect("shown");
        assert_eq!(shown.replace(' ', ""), code);
        channel.receive().await
    });
    assert!(matches!(answer, Response::Enrolled(_)), "{answer:?}");
    assert!(child.wait().expect("ended").success());
    invite.node_key
}

impl<'a> Hub<'a> {
    fn new(lab: &'a Lab) -> Self {
        let runtime = Runtime::new().expect("runtime");
        let relay = runtime.block_on(RelayProcess::start());
        lab.install("0.1.0", &lab.config_for(&relay));
        let token = runtime.block_on(relay.token()).to_text();
        lab.hub_with(&["join"], &token).expect("accepted");
        let mut command = Command::new(installed(&lab.root, GUARD_PROGRAM).expect("guard"));
        command
            .args(["enrol", "--control-socket"])
            .arg(lab.root.path(CONTROL_SOCKET))
            .args(["--name", "phone", "--role", "owner", "--app", "t3-owner"])
            .arg("--allow-unattested");
        let key = enrol(lab, &relay, &runtime, &phone(), &mut command);
        Self {
            lab,
            runtime,
            relay,
            key,
        }
    }

    fn invite_the_assistant(&self) {
        let mut command = Command::new(self.lab.command());
        command.args(["assistant", "invite", "--name", NAME]);
        let device = assistant(4);
        let key = enrol(self.lab, &self.relay, &self.runtime, &device, &mut command);
        assert_eq!(key, self.key);
    }

    async fn dial(&self, device: &Device) -> Channel<TcpStream> {
        let started = Instant::now();
        loop {
            if let Some(channel) = device.try_dial(self.relay.ports.clients, self.key).await {
                return channel;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the node is away"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn open(&self) {
        self.runtime.block_on(async {
            let mut owner = self.dial(&phone()).await;
            let wish = assistant(4).lasting(ASSISTANT_APP);
            owner.approve(&phone(), wish).await;
        });
    }

    fn ask(&self, request: impl Into<task_request::Request>) -> Task {
        let request = TaskRequest {
            request: Some(request.into()),
            ..TaskRequest::default()
        };
        let answer = self.runtime.block_on(async {
            let mut channel = self.dial(&assistant(4)).await;
            channel.ask(request).await
        });
        let answer = match answer {
            Response::Task(answer) => answer,
            Response::Denied(denied) => return Err(denied.code.as_known().expect("a code")),
            answer => panic!("{answer:?}"),
        };
        match answer.response.expect("a response") {
            task_response::Response::Status(status) => Ok(status.task_id.clone()),
            task_response::Response::Denied(denied) => Err(denied.code.as_known().expect("a code")),
            answer => panic!("{answer:?}"),
        }
    }

    fn answered(&self, request: &(impl Into<task_request::Request> + Clone)) -> Task {
        let mut answer = Err(DenyCode::DENY_CODE_APP_UNAVAILABLE);
        let is_answered = eventually(|| {
            answer = self.ask(request.clone());
            answer != Err(DenyCode::DENY_CODE_APP_UNAVAILABLE)
        });
        assert!(is_answered, "the adapter does not answer");
        answer
    }

    fn grants(&self) -> usize {
        let grants = Command::new(installed(&self.lab.root, GUARD_PROGRAM).expect("guard"))
            .args(["grants", "--control-socket"])
            .arg(self.lab.root.path(CONTROL_SOCKET))
            .output()
            .expect("grants");
        assert!(grants.status.success());
        let grants = String::from_utf8(grants.stdout).expect("text");
        grants
            .lines()
            .filter(|line| line.contains(ASSISTANT_APP))
            .count()
    }

    fn restart(&self) {
        self.lab.hub(&["stop"]).expect("stopped");
        self.lab.hub(&["start"]).expect("started");
    }

    fn is_stopped_within_the_limit(&self, stops: usize, from: Instant) {
        assert!(eventually(|| self.lab.calls(STOP) == stops), "no stop");
        assert!(from.elapsed() < CLOSED_WITHIN, "{:?}", from.elapsed());
    }
}

fn start(key: &str) -> StartTask {
    StartTask {
        alias: "app".to_owned(),
        text: "go".to_owned(),
        title: "Fix the build".to_owned(),
        idempotency_key: key.to_owned(),
        ..StartTask::default()
    }
}

fn status(task: &str) -> GetTaskStatus {
    GetTaskStatus {
        task_id: task.to_owned(),
        ..GetTaskStatus::default()
    }
}

fn message(task: &str, key: &str) -> SendToTask {
    SendToTask {
        task_id: task.to_owned(),
        text: "go on".to_owned(),
        idempotency_key: key.to_owned(),
        ..SendToTask::default()
    }
}

fn add_target(lab: &Lab) {
    let folder = lab.root.path(T3_DATA).display().to_string();
    let target = ["assistant", "target", "add", "--client", NAME];
    let project = ["--folder", &folder, "--name", "app"];
    let agent = ["--agent", "claude:model:low", "--mode", "auto-accept-edits"];
    lab.hub(&[&target[..], &project, &agent].concat())
        .expect("work may use app");
}

#[test]
fn an_assistant_works_until_the_owner_ends_it() {
    contained(
        "assistant::an_assistant_works_until_the_owner_ends_it",
        |lab| {
            let hub = Hub::new(lab);
            let t3 = part_of(lab, "t3");
            assert!(t3.is_some());
            assert_eq!(running_parts(lab), 5);
            assert!(!lab.hub(&["assistant", "invite", "--name", NAME]).succeeded);
            lab.hub(&["assistant", "on"]).expect("is on");
            lab.hub(&["assistant", "on"]).expect("is on");
            assert_eq!(running_parts(lab), 7);

            hub.invite_the_assistant();
            assert_eq!(
                hub.answered(&start("key-1")),
                Err(DenyCode::DENY_CODE_NO_GRANT)
            );
            hub.open();
            assert_eq!(
                hub.answered(&start("key-1")),
                Err(DenyCode::DENY_CODE_TARGET_UNKNOWN)
            );
            add_target(lab);
            let task = hub.answered(&start("key-1")).expect("started");
            assert_eq!(lab.calls(LAUNCH), 1);
            assert_eq!(part_of(lab, "t3"), t3, "T3 started again");
            let checks = lab.hub(&["self-check"]);
            assert!(checks.succeeded, "{}", checks.text);

            hub.restart();
            assert_eq!(hub.answered(&status(&task)).as_ref(), Ok(&task));
            lab.update("0.2.0", false, false).expect("update");
            assert_eq!(hub.answered(&message(&task, "key-2")).as_ref(), Ok(&task));
            std::thread::sleep(QUIET);
            assert_eq!((lab.calls(STOP), hub.grants()), (0, 1));

            let revoked = Instant::now();
            lab.hub(&["assistant", "revoke", NAME]).expect("");
            hub.is_stopped_within_the_limit(1, revoked);
            hub.restart();
            assert_eq!(hub.grants(), 0);
            assert_eq!(
                hub.answered(&start("key-3")),
                Err(DenyCode::DENY_CODE_NO_GRANT)
            );

            hub.open();
            hub.answered(&start("key-4")).expect("started");
            let t3 = part_of(lab, "t3");
            lab.hub(&["assistant", "off"]).expect("is off");
            lab.hub(&["assistant", "off"]).expect("is off");
            assert_eq!((lab.calls(STOP), running_parts(lab)), (2, 5));
            lab.hub(&["assistant", "on"]).expect("is on");
            assert_eq!(hub.grants(), 0);
            assert_eq!(
                hub.answered(&start("key-5")),
                Err(DenyCode::DENY_CODE_NO_GRANT)
            );
            assert_eq!(part_of(lab, "t3"), t3, "T3 started again");
            lab.hub(&["assistant", "clients"]).expect("target app");
            lab.hub(&["remove", "--discard-worktrees"])
                .expect("removed");
            assert!(!lab.root.base().exists());
        },
    );
}
