use hub_protocol::channel::{
    Denied, DenyCode, TargetList, TaskList, TaskResponse, TaskResult, TaskState, TaskStatus,
};

use super::AllowList;
use super::store::{Phase, Task};
use crate::guard::respond;
use crate::t3::Answer;

pub const RETRY_AFTER_S: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    code: DenyCode,
    retry_after_s: u32,
}

impl Refusal {
    pub const UNAVAILABLE: Self = Self::later(DenyCode::DENY_CODE_APP_UNAVAILABLE, RETRY_AFTER_S);

    pub const fn new(code: DenyCode) -> Self {
        Self::later(code, 0)
    }

    pub const fn later(code: DenyCode, retry_after_s: u32) -> Self {
        Self {
            code,
            retry_after_s,
        }
    }

    pub const fn label(self) -> &'static str {
        match self.code {
            DenyCode::DENY_CODE_PROTOCOL_VIOLATION => "bad_request",
            DenyCode::DENY_CODE_REQUEST_UNSUPPORTED => "unsupported",
            DenyCode::DENY_CODE_APP_UNAVAILABLE => "unavailable",
            DenyCode::DENY_CODE_LIMIT_REACHED => "limit",
            DenyCode::DENY_CODE_TARGET_UNKNOWN => "unknown_target",
            DenyCode::DENY_CODE_TASK_UNKNOWN => "unknown_task",
            DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER => "waits_for_owner",
            DenyCode::DENY_CODE_IDEMPOTENCY_CONFLICT => "conflict",
            _ => "internal",
        }
    }
}

impl From<Refusal> for TaskResponse {
    fn from(refusal: Refusal) -> Self {
        respond(Denied {
            code: refusal.code.into(),
            retry_after_s: refusal.retry_after_s,
            ..Denied::default()
        })
    }
}

pub fn targets(list: &AllowList) -> TaskResponse {
    respond(TargetList {
        aliases: list.aliases().map(str::to_owned).collect(),
        ..TargetList::default()
    })
}

pub fn status(task: &Task) -> TaskStatus {
    let state = match task.phase {
        Phase::Running => TaskState::TASK_STATE_RUNNING,
        Phase::NeedsApproval => TaskState::TASK_STATE_NEEDS_APPROVAL,
        Phase::NeedsAnswer => TaskState::TASK_STATE_NEEDS_ANSWER,
        Phase::Finished => TaskState::TASK_STATE_FINISHED,
        Phase::Failed => TaskState::TASK_STATE_FAILED,
        Phase::Stopped => TaskState::TASK_STATE_STOPPED,
    };
    TaskStatus {
        task_id: task.id.clone(),
        alias: task.alias.clone(),
        state: state.into(),
        started_at_unix_ms: task.started_at_ms,
        updated_at_unix_ms: task.updated_at_ms,
        turn: turn(task),
        ..TaskStatus::default()
    }
}

fn turn(task: &Task) -> u64 {
    u64::try_from(task.turn).unwrap_or_default()
}

pub fn ended_turn(task: &Task) -> u64 {
    if task.phase.is_final() { turn(task) } else { 0 }
}

pub fn list(tasks: &[Task]) -> TaskResponse {
    respond(TaskList {
        tasks: tasks.iter().map(status).collect(),
        ..TaskList::default()
    })
}

pub fn unfinished(task: &Task) -> TaskResponse {
    respond(TaskResult {
        status: buffa::MessageField::some(TaskStatus {
            state: TaskState::TASK_STATE_RUNNING.into(),
            ..status(task)
        }),
        ..TaskResult::default()
    })
}

pub fn result(task: &Task, answer: Option<Answer>) -> TaskResponse {
    let (text, truncated) =
        answer.map_or_else(Default::default, |answer| (answer.text, answer.truncated));
    respond(TaskResult {
        status: buffa::MessageField::some(status(task)),
        text,
        truncated,
        completed_turn: ended_turn(task),
        ..TaskResult::default()
    })
}
