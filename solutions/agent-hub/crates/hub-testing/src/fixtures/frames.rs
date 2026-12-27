use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::task_request::Request as TaskCall;
use hub_protocol::channel::task_response::Response as TaskReply;
use hub_protocol::channel::{
    AgentChoice, AgentOption, AppState, AppStatus, AuditAction, ChallengeRequest, ClientFrame,
    ClockFault, EnrolmentPrepared, GetTaskResult, Grant, GrantAction, GrantList, GuardFrame,
    HistoryEntry, HistoryPage, ListTasks, NodeStatus, PrepareEnrolment, Role, StartTask, Target,
    TargetList, TaskList, TaskRequest, TaskResponse, TaskResult, TaskState, TaskStatus,
};
use hub_protocol::contract::{CHANNEL_VERSIONS, ENROLMENT_NONCE_BYTES, KEY_COMMITMENT_BYTES};
use hub_protocol::frame;
use serde_json::{Value, json};

use super::{CHANNEL_VERSION, lasting_terms, terms};

const AT_UNIX_MS: i64 = 1_767_225_600_000;

pub fn added() -> Vec<Value> {
    vec![
        requested(
            "prepare enrolment",
            PrepareEnrolment {
                key_commitment: vec![0x35; KEY_COMMITMENT_BYTES],
                ..PrepareEnrolment::default()
            },
        ),
        answered(
            "enrolment prepared",
            EnrolmentPrepared {
                nonce: vec![0x24; ENROLMENT_NONCE_BYTES],
                ..EnrolmentPrepared::default()
            },
        ),
        answered("node status of a first guard", node_status()),
        answered("node status", full_node_status()),
        answered(
            "node status with a lasting assistant",
            lasting_node_status(),
        ),
        answered("grant until revoked", lasting_grants()),
        requested("ask for a grant until revoked", lasting_request()),
        answered("targets with agents", reply(targets())),
        asked("start a task with a title and an agent", start()),
        answered("history of a first guard", history(String::new())),
        answered("history", history(terms().client.to_string())),
        answered("task status of a first guard", reply(task(0))),
        answered("task status", reply(task(2))),
        answered("task list", reply(task_list())),
        answered("task result", reply(task_result())),
        asked(
            "list tasks",
            ListTasks {
                page_size: 20,
                ..ListTasks::default()
            },
        ),
        asked(
            "task result after a turn",
            GetTaskResult {
                task_id: "task-1".to_owned(),
                after_turn: 1,
                ..GetTaskResult::default()
            },
        ),
    ]
}

fn answered(name: &str, response: impl Into<Response>) -> Value {
    let message = GuardFrame {
        version: CHANNEL_VERSION,
        request_id: 3,
        response: Some(response.into()),
        ..GuardFrame::default()
    };
    let bytes = frame::encode(&message).expect("frame");
    json!({"name": name, "message": "GuardFrame", "frame": hex::encode(bytes)})
}

fn asked(name: &str, call: impl Into<TaskCall>) -> Value {
    let task = TaskRequest {
        request: Some(call.into()),
        ..TaskRequest::default()
    };
    requested(name, task)
}

fn requested(name: &str, request: impl Into<Request>) -> Value {
    let message = ClientFrame {
        versions: buffa::MessageField::some(CHANNEL_VERSIONS.into()),
        request_id: 3,
        request: Some(request.into()),
        ..ClientFrame::default()
    };
    let bytes = frame::encode(&message).expect("frame");
    json!({"name": name, "message": "ClientFrame", "frame": hex::encode(bytes)})
}

fn app(app_id: &str, max_duration_s: u32) -> AppStatus {
    AppStatus {
        app_id: app_id.to_owned(),
        state: AppState::APP_STATE_RUNNING.into(),
        max_duration_s,
        ..AppStatus::default()
    }
}

fn node_status() -> NodeStatus {
    NodeStatus {
        node_id: terms().node.to_string(),
        node_name: "node-a".to_owned(),
        role: Role::ROLE_OWNER.into(),
        policy_revision: 7,
        apps: vec![app("terminal", 28_800)],
        guard_version: "0.1.0".to_owned(),
        ..NodeStatus::default()
    }
}

fn full_node_status() -> NodeStatus {
    NodeStatus {
        at_unix_ms: AT_UNIX_MS,
        clock_fault: ClockFault::CLOCK_FAULT_WALL_TIME.into(),
        assistant_apps: vec![app("tasks", 2_592_000)],
        ..node_status()
    }
}

fn lasting_node_status() -> NodeStatus {
    NodeStatus {
        assistant_apps: vec![AppStatus {
            until_revoked: true,
            ..app("tasks", 0)
        }],
        ..full_node_status()
    }
}

fn lasting_grants() -> GrantList {
    let terms = lasting_terms();
    GrantList {
        grants: vec![Grant {
            client_id: terms.target().to_string(),
            app_id: "tasks".to_owned(),
            role: Role::ROLE_ASSISTANT.into(),
            opened_at_unix_ms: AT_UNIX_MS,
            until_revoked: true,
            ..Grant::default()
        }],
        ..GrantList::default()
    }
}

fn lasting_request() -> ChallengeRequest {
    ChallengeRequest {
        action: GrantAction::GRANT_ACTION_OPEN.into(),
        target_client_id: lasting_terms().target().to_string(),
        app_id: "tasks".to_owned(),
        until_revoked: true,
        ..ChallengeRequest::default()
    }
}

fn targets() -> TargetList {
    let agent = AgentOption {
        provider: "agent-a".to_owned(),
        model: "model-a".to_owned(),
        efforts: vec!["low".to_owned(), "high".to_owned()],
        ..AgentOption::default()
    };
    TargetList {
        aliases: vec!["home".to_owned()],
        targets: vec![Target {
            alias: "home".to_owned(),
            agents: vec![agent],
            ..Target::default()
        }],
        ..TargetList::default()
    }
}

fn start() -> StartTask {
    let agent = AgentChoice {
        provider: "agent-a".to_owned(),
        effort: "high".to_owned(),
        ..AgentChoice::default()
    };
    StartTask {
        alias: "home".to_owned(),
        text: "do it".to_owned(),
        idempotency_key: "key-1".to_owned(),
        title: "Fix the build".to_owned(),
        agent: buffa::MessageField::some(agent),
        ..StartTask::default()
    }
}

fn history(target_client_id: String) -> HistoryPage {
    let entry = HistoryEntry {
        sequence: 9,
        at_unix_ms: AT_UNIX_MS,
        client_id: terms().client.to_string(),
        client_name: "phone".to_owned(),
        app_id: "terminal".to_owned(),
        action: AuditAction::AUDIT_ACTION_OPEN_GRANT.into(),
        allowed: true,
        duration_s: 3600,
        target_client_id,
        ..HistoryEntry::default()
    };
    HistoryPage {
        entries: vec![entry],
        next_before_sequence: 9,
        ..HistoryPage::default()
    }
}

fn reply(response: impl Into<TaskReply>) -> TaskResponse {
    TaskResponse {
        response: Some(response.into()),
        ..TaskResponse::default()
    }
}

fn task(turn: u64) -> TaskStatus {
    TaskStatus {
        task_id: "task-1".to_owned(),
        alias: "home".to_owned(),
        state: TaskState::TASK_STATE_FINISHED.into(),
        started_at_unix_ms: AT_UNIX_MS,
        updated_at_unix_ms: AT_UNIX_MS + 1000,
        turn,
        ..TaskStatus::default()
    }
}

fn task_list() -> TaskList {
    TaskList {
        tasks: vec![task(2)],
        ..TaskList::default()
    }
}

fn task_result() -> TaskResult {
    TaskResult {
        status: buffa::MessageField::some(task(2)),
        text: "done".to_owned(),
        completed_turn: 2,
        ..TaskResult::default()
    }
}
