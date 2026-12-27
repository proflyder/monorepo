use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::task_request::Request;
use hub_protocol::channel::task_response::Response as TaskReply;
use hub_protocol::channel::{
    AgentChoice, Denied, DenyCode, StartTask, TargetList, TaskRequest, TaskResponse,
};
use hub_protocol::contract::{
    MAX_AGENT_FIELD_CHARS, MAX_IDEMPOTENCY_KEY_CHARS, MAX_LIST_ENTRIES, MAX_TASK_RESULT_CHARS,
    MAX_TASK_TEXT_BYTES, MAX_TASK_TITLE_CHARS,
};
use hub_transport::ByteStream;

use super::{Session, blocking, denied};
use crate::access::{Refusal, TaskWeight};
use crate::dial::AppDialer;
use crate::state::Client;

impl<D: AppDialer, S: ByteStream> Session<'_, D, S> {
    pub(super) async fn task(&mut self, client: Client, request: TaskRequest) -> Response {
        match self.try_task(client, request).await {
            Ok(response) => response.into(),
            Err(refusal) => denied(refusal),
        }
    }

    async fn try_task(
        &mut self,
        client: Client,
        request: TaskRequest,
    ) -> Result<TaskResponse, Refusal> {
        let id = client.id();
        let caller = client.clone();
        let weight = change_weight(&request);
        let checked = check_request(&request);
        let app = blocking(&self.sessions.access, move |access| {
            let app = access.task_grant(&caller);
            let outcome = app.as_ref().map(|_| ()).map_err(|code| *code).and(checked);
            if weight.is_some() || outcome.is_err() {
                let weight = weight.unwrap_or(TaskWeight::Light);
                access.record_task(&caller, app.as_ref().ok(), outcome, weight)?;
            }
            outcome.and(app).map_err(Refusal::from)
        })
        .await?;
        let response = self.sessions.adapters.call(&app, &id, request).await;
        let result = response.map_err(DenyCode::from).and_then(checked_response);
        if let Err(code) = result {
            blocking(&self.sessions.access, move |access| {
                access.record_task(&client, Some(&app), Err(code), TaskWeight::Light)?;
                Ok(())
            })
            .await?;
        }
        result.map_err(Refusal::from)
    }
}

const fn change_weight(request: &TaskRequest) -> Option<TaskWeight> {
    match request.request {
        Some(Request::Start(_) | Request::Send(_)) => Some(TaskWeight::Starts),
        Some(Request::Stop(_)) => Some(TaskWeight::Light),
        _ => None,
    }
}

fn check_request(request: &TaskRequest) -> Result<(), DenyCode> {
    let fits = |text: &str, key: &str| {
        (1..=MAX_TASK_TEXT_BYTES).contains(&text.len())
            && (1..=MAX_IDEMPOTENCY_KEY_CHARS).contains(&key.chars().count())
    };
    let valid = match &request.request {
        None => return Err(DenyCode::DENY_CODE_REQUEST_UNSUPPORTED),
        Some(Request::Targets(_) | Request::List(_)) => true,
        Some(Request::Start(start)) => {
            !start.alias.is_empty()
                && fits(&start.text, &start.idempotency_key)
                && fits_a_label(start)
        }
        Some(Request::Send(send)) => {
            !send.task_id.is_empty() && fits(&send.text, &send.idempotency_key)
        }
        Some(Request::Status(status)) => !status.task_id.is_empty(),
        Some(Request::Result(result)) => !result.task_id.is_empty(),
        Some(Request::Stop(stop)) => !stop.task_id.is_empty(),
    };
    if valid {
        Ok(())
    } else {
        Err(DenyCode::DENY_CODE_PROTOCOL_VIOLATION)
    }
}

fn fits_a_label(start: &StartTask) -> bool {
    let short = |text: &str| text.chars().count() <= MAX_AGENT_FIELD_CHARS;
    let named =
        |agent: &AgentChoice| short(&agent.provider) && short(&agent.model) && short(&agent.effort);
    start.title.chars().count() <= MAX_TASK_TITLE_CHARS && start.agent.as_option().is_none_or(named)
}

fn is_short(list: &TargetList) -> bool {
    list.aliases.len() <= MAX_LIST_ENTRIES && list.targets.len() <= MAX_LIST_ENTRIES
}

fn checked_response(response: TaskResponse) -> Result<TaskResponse, DenyCode> {
    match &response.response {
        Some(TaskReply::Denied(denied)) => Ok(Denied {
            code: task_code(denied).into(),
            retry_after_s: denied.retry_after_s,
            ..Denied::default()
        })
        .map(|denied| TaskResponse {
            response: denied.into(),
            ..TaskResponse::default()
        }),
        Some(TaskReply::Result(result)) if result.text.chars().count() > MAX_TASK_RESULT_CHARS => {
            Err(DenyCode::DENY_CODE_INTERNAL)
        }
        Some(TaskReply::Targets(list)) if !is_short(list) => Err(DenyCode::DENY_CODE_INTERNAL),
        Some(TaskReply::List(list)) if list.tasks.len() > MAX_LIST_ENTRIES => {
            Err(DenyCode::DENY_CODE_INTERNAL)
        }
        Some(_) => Ok(response),
        None => Err(DenyCode::DENY_CODE_INTERNAL),
    }
}

fn task_code(denied: &Denied) -> DenyCode {
    denied
        .code
        .as_known()
        .filter(|code| {
            matches!(
                code,
                DenyCode::DENY_CODE_TARGET_UNKNOWN
                    | DenyCode::DENY_CODE_AGENT_NOT_ALLOWED
                    | DenyCode::DENY_CODE_TASK_UNKNOWN
                    | DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER
                    | DenyCode::DENY_CODE_IDEMPOTENCY_CONFLICT
                    | DenyCode::DENY_CODE_RATE_LIMITED
                    | DenyCode::DENY_CODE_LIMIT_REACHED
                    | DenyCode::DENY_CODE_APP_UNAVAILABLE
                    | DenyCode::DENY_CODE_REQUEST_UNSUPPORTED
                    | DenyCode::DENY_CODE_PROTOCOL_VIOLATION
            )
        })
        .unwrap_or(DenyCode::DENY_CODE_INTERNAL)
}
