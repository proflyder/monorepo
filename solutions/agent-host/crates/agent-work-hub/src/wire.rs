use agent_work::{Sent, Started, Target, WorkResult, WorkState, WorkStatus};
use hub_protocol::channel::task_request::Request;
use hub_protocol::channel::task_response::Response;
use hub_protocol::channel::{
    DenyCode, SendToTask, StartTask, TaskRequest, TaskResponse, TaskResult, TaskState, TaskStatus,
};
use hub_protocol::contract::{
    MAX_IDEMPOTENCY_KEY_CHARS, MAX_LIST_ENTRIES, MAX_TASK_RESULT_CHARS, MAX_TASK_TEXT_BYTES,
};
use serde_json::{Value, json};

use crate::failure::Failure;

const MAX_TASK_ID_CHARS: usize = 64;

pub fn request(request: impl Into<Request>) -> TaskRequest {
    TaskRequest {
        request: Some(request.into()),
        ..TaskRequest::default()
    }
}

pub fn start(alias: String, text: String, key: String) -> Result<TaskRequest, Failure> {
    check_text(&text, &key)?;
    Ok(request(StartTask {
        alias,
        text,
        idempotency_key: key,
        ..StartTask::default()
    }))
}

pub fn send(id: &str, text: String, key: String) -> Result<TaskRequest, Failure> {
    check_text(&text, &key)?;
    Ok(request(SendToTask {
        task_id: task_id(id)?,
        text,
        idempotency_key: key,
        ..SendToTask::default()
    }))
}

fn check_text(text: &str, key: &str) -> Result<(), Failure> {
    if !(1..=MAX_TASK_TEXT_BYTES).contains(&text.len()) {
        return Err(Failure::TextSize);
    }
    if !(1..=MAX_IDEMPOTENCY_KEY_CHARS).contains(&key.chars().count()) {
        return Err(Failure::Refused);
    }
    Ok(())
}

pub fn task_id(id: &str) -> Result<String, Failure> {
    let plain = id.bytes().all(|byte| byte.is_ascii_graphic());
    if plain && (1..=MAX_TASK_ID_CHARS).contains(&id.len()) {
        Ok(id.to_owned())
    } else {
        Err(Failure::TaskUnknown)
    }
}

pub fn answer(response: TaskResponse) -> Result<Response, Failure> {
    match response.response.ok_or(Failure::Protocol)? {
        Response::Denied(denied) => Err(denied
            .code
            .as_known()
            .unwrap_or(DenyCode::DENY_CODE_UNSPECIFIED)
            .into()),
        answer => Ok(answer),
    }
}

pub fn targets(response: Response) -> Result<Vec<Target>, Failure> {
    let Response::Targets(list) = response else {
        return Err(Failure::Protocol);
    };
    if list.aliases.len() > MAX_LIST_ENTRIES {
        return Err(Failure::Protocol);
    }
    Ok(list
        .aliases
        .into_iter()
        .map(|alias| Target {
            id: alias.clone(),
            name: alias,
        })
        .collect())
}

fn known_state(status: &TaskStatus) -> Result<(WorkState, Option<&'static str>), Failure> {
    let state = match status.state.as_known().ok_or(Failure::Protocol)? {
        TaskState::TASK_STATE_RUNNING => (WorkState::Running, None),
        TaskState::TASK_STATE_NEEDS_APPROVAL => (WorkState::WaitsForOwner, Some("approval")),
        TaskState::TASK_STATE_NEEDS_ANSWER => (WorkState::WaitsForOwner, Some("answer")),
        TaskState::TASK_STATE_FINISHED => (WorkState::Finished, None),
        TaskState::TASK_STATE_FAILED => (WorkState::Failed, None),
        TaskState::TASK_STATE_STOPPED => (WorkState::Other("stopped".to_owned()), None),
        TaskState::TASK_STATE_UNSPECIFIED => return Err(Failure::Protocol),
    };
    Ok(state)
}

fn view(task: &TaskStatus) -> Result<(WorkState, Value), Failure> {
    let (state, waits_for) = known_state(task)?;
    let mut detail = json!({
        "threadId": task.task_id,
        "project": task.alias,
        "status": state.as_bb(),
    });
    if let Some(waits_for) = waits_for {
        detail["waitsFor"] = json!(waits_for);
    }
    Ok((state, detail))
}

pub fn status(response: Response, id: &str) -> Result<WorkStatus, Failure> {
    let Response::Status(task) = response else {
        return Err(Failure::Protocol);
    };
    if task.task_id != id {
        return Err(Failure::Protocol);
    }
    let (state, detail) = view(&task)?;
    Ok(WorkStatus { state, detail })
}

pub fn started(response: Response) -> Result<Started, Failure> {
    let Response::Status(task) = response else {
        return Err(Failure::Protocol);
    };
    let id = task_id(&task.task_id).map_err(|_| Failure::Protocol)?;
    let (_, detail) = view(&task)?;
    Ok(Started {
        id,
        repeated: false,
        detail,
    })
}

pub fn sent(response: Response, id: &str) -> Result<Sent, Failure> {
    let WorkStatus { detail, .. } = status(response, id)?;
    Ok(Sent { cursor: 0, detail })
}

pub fn result(response: Response, id: &str) -> Result<WorkResult, Failure> {
    let Response::Result(result) = response else {
        return Err(Failure::Protocol);
    };
    let TaskResult {
        status,
        text,
        truncated,
        ..
    } = *result;
    let task = status.as_option().ok_or(Failure::Protocol)?;
    if task.task_id != id || text.chars().count() > MAX_TASK_RESULT_CHARS {
        return Err(Failure::Protocol);
    }
    let (state, mut detail) = view(task)?;
    detail["text"] = json!(text);
    detail["truncated"] = json!(truncated);
    Ok(WorkResult {
        state,
        cursor: None,
        spoken: None,
        text,
        detail,
    })
}
