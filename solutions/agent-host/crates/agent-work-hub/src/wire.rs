use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_work::{
    AgentChoice, AgentOption, ListWork, Sent, StartWork, Started, Target, WorkResult, WorkState,
    WorkStatus,
};
use hub_protocol::channel::task_request::Request;
use hub_protocol::channel::task_response::Response;
use hub_protocol::channel::{
    self, DenyCode, ListTasks, SendToTask, StartTask, TaskRequest, TaskResponse, TaskResult,
    TaskState, TaskStatus,
};
use hub_protocol::contract::{
    MAX_IDEMPOTENCY_KEY_CHARS, MAX_LIST_ENTRIES, MAX_TASK_RESULT_CHARS, MAX_TASK_TEXT_BYTES,
    MAX_TASK_TITLE_CHARS,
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

pub fn start(work: StartWork) -> Result<TaskRequest, Failure> {
    check_text(&work.text, &work.idempotency_key)?;
    let title = work.title.unwrap_or_default();
    Ok(request(StartTask {
        alias: work.target.ok_or(Failure::TargetNeeded)?,
        text: work.text,
        idempotency_key: work.idempotency_key,
        title: title.chars().take(MAX_TASK_TITLE_CHARS).collect(),
        agent: chosen(work.agent).into(),
        ..StartTask::default()
    }))
}

fn chosen(agent: AgentChoice) -> Option<channel::AgentChoice> {
    (agent != AgentChoice::default()).then(|| channel::AgentChoice {
        provider: agent.provider.unwrap_or_default(),
        model: agent.model.unwrap_or_default(),
        effort: agent.effort.unwrap_or_default(),
        ..channel::AgentChoice::default()
    })
}

pub fn check_choice(targets: &[Target], start: &StartWork) -> Result<(), Failure> {
    let alias = start.target.as_deref().ok_or(Failure::TargetNeeded)?;
    let target = targets
        .iter()
        .find(|target| target.id == alias)
        .ok_or(Failure::TargetUnknown)?;
    if target.agents.is_empty() {
        return Err(Failure::AgentChosenByNode);
    }
    let agent = &start.agent;
    let fits = |given: &Option<String>, offered: &String| {
        given.as_ref().is_none_or(|given| given == offered)
    };
    let offered = target.agents.iter().any(|option| {
        fits(&agent.provider, &option.provider)
            && fits(&agent.model, &option.model)
            && agent
                .effort
                .as_ref()
                .is_none_or(|effort| option.efforts.contains(effort))
    });
    if offered && agent.machine.is_none() {
        Ok(())
    } else {
        Err(Failure::AgentNotAllowed)
    }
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

pub fn list(query: ListWork) -> TaskRequest {
    let longest = u32::try_from(MAX_LIST_ENTRIES).unwrap_or(u32::MAX);
    let page_size = match query.recent_hours {
        Some(_) => longest,
        None => query.limit.clamp(1, longest),
    };
    request(ListTasks {
        page_size,
        ..ListTasks::default()
    })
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
    if list.aliases.len().max(list.targets.len()) > MAX_LIST_ENTRIES {
        return Err(Failure::Protocol);
    }
    let mut offers: HashMap<String, Vec<AgentOption>> = list
        .targets
        .into_iter()
        .map(|target| {
            let agents = target.agents.into_iter().map(|agent| AgentOption {
                provider: agent.provider,
                model: agent.model,
                efforts: agent.efforts,
            });
            (target.alias, agents.collect())
        })
        .collect();
    Ok(list
        .aliases
        .into_iter()
        .map(|alias| Target {
            agents: offers.remove(&alias).unwrap_or_default(),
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
        "status": state.as_str(),
        "turn": task.turn,
        "updatedAt": task.updated_at_unix_ms,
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

pub fn listed(response: Response, query: ListWork, now: SystemTime) -> Result<Value, Failure> {
    let Response::List(list) = response else {
        return Err(Failure::Protocol);
    };
    if list.tasks.len() > MAX_LIST_ENTRIES {
        return Err(Failure::Protocol);
    }
    let since = query.recent_hours.map_or(i64::MIN, |hours| {
        let now = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        let since = now.saturating_sub(Duration::from_hours(hours.into()));
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    });
    let limit = usize::try_from(query.limit).unwrap_or(usize::MAX);
    let threads = list
        .tasks
        .iter()
        .filter(|task| task.updated_at_unix_ms >= since)
        .take(limit)
        .map(|task| {
            task_id(&task.task_id).map_err(|_| Failure::Protocol)?;
            view(task).map(|(_, detail)| detail)
        })
        .collect::<Result<Vec<Value>, Failure>>()?;
    Ok(json!({ "threads": threads }))
}

fn cursor(turn: u64) -> Result<i64, Failure> {
    i64::try_from(turn).map_err(|_| Failure::Protocol)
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
    let turn = match &response {
        Response::Status(task) => task.turn,
        _ => return Err(Failure::Protocol),
    };
    let WorkStatus { mut detail, .. } = status(response, id)?;
    let cursor = cursor(turn.saturating_sub(1))?;
    detail["afterSeq"] = json!(cursor);
    Ok(Sent { cursor, detail })
}

pub fn result(response: Response, id: &str) -> Result<WorkResult, Failure> {
    let Response::Result(result) = response else {
        return Err(Failure::Protocol);
    };
    let TaskResult {
        status,
        text,
        truncated,
        completed_turn,
        ..
    } = *result;
    let task = status.as_option().ok_or(Failure::Protocol)?;
    if task.task_id != id || text.chars().count() > MAX_TASK_RESULT_CHARS {
        return Err(Failure::Protocol);
    }
    let (state, mut detail) = view(task)?;
    detail["text"] = json!(text);
    detail["truncated"] = json!(truncated);
    let completed = (completed_turn > 0).then_some(completed_turn);
    let cursor = completed.map(cursor).transpose()?;
    detail["completedSeq"] = json!(cursor);
    Ok(WorkResult {
        state,
        cursor,
        spoken: None,
        text,
        detail,
    })
}
