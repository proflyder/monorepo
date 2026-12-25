use std::time::SystemTime;

use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    AppState, AppStatus, CloseGrant, EnrolledClient, GetNodeStatus, Grant, GrantList, ListClients,
    ListGrants, Lock, NodeStatus, Role,
};
use hub_protocol::contract::MAX_LIST_ENTRIES;
use hub_protocol::key::{AppId, ClientId};
use hub_transport::ByteStream;

use crate::clock::ClockProblem;
use crate::enrolment::{is_name, parse_apps};
use crate::session::{CallError, Session};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppView {
    pub app: AppId,
    pub running: bool,
    pub max_duration_s: u32,
    pub remaining_s: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantView {
    pub app: AppId,
    pub max_duration_s: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeView {
    pub name: String,
    pub locked: bool,
    pub role: Role,
    pub apps: Vec<AppView>,
    pub assistant: Vec<AssistantView>,
    pub clock: Option<ClockProblem>,
}

pub async fn view<S: ByteStream>(
    session: &mut Session<S>,
    own: &ClientId,
) -> Result<NodeView, CallError> {
    let Response::NodeStatus(status) = session.call(GetNodeStatus::default()).await? else {
        return Err(CallError::Protocol);
    };
    let Response::Grants(grants) = session.call(ListGrants::default()).await? else {
        return Err(CallError::Protocol);
    };
    let node_id = hub_protocol::key::NodeId::from(session.node_key().digest());
    if status.node_id != node_id.as_str() || !is_name(&status.node_name) {
        return Err(CallError::Protocol);
    }
    merged(*status, &grants, own)
}

fn assistant(apps: &[AppStatus]) -> Result<Vec<AssistantView>, CallError> {
    let ids = parse_apps(apps.iter().map(|app| app.app_id.as_str()))?;
    let view = |(app, status): (AppId, &AppStatus)| AssistantView {
        app,
        max_duration_s: status.max_duration_s,
    };
    Ok(ids.into_iter().zip(apps).map(view).collect())
}

fn merged(status: NodeStatus, grants: &GrantList, own: &ClientId) -> Result<NodeView, CallError> {
    let apps = parse_apps(status.apps.iter().map(|app| app.app_id.as_str()))?;
    let remaining = |app: &AppId| {
        let mine = |grant: &&Grant| grant.client_id == own.as_str() && grant.app_id == app.as_str();
        grants
            .grants
            .iter()
            .find(mine)
            .map(|grant| grant.remaining_s)
    };
    let apps = apps
        .into_iter()
        .zip(&status.apps)
        .map(|(app, state)| AppView {
            running: state.state.as_known() == Some(AppState::APP_STATE_RUNNING),
            max_duration_s: state.max_duration_s,
            remaining_s: remaining(&app),
            app,
        })
        .collect();
    Ok(NodeView {
        assistant: assistant(&status.assistant_apps)?,
        clock: ClockProblem::find(&status, SystemTime::now()),
        name: status.node_name,
        locked: status.locked,
        role: status.role.as_known().unwrap_or(Role::ROLE_UNSPECIFIED),
        apps,
    })
}

pub async fn close<S: ByteStream>(
    session: &mut Session<S>,
    app: &AppId,
) -> Result<bool, CallError> {
    let request = CloseGrant {
        app_id: app.to_string(),
        ..CloseGrant::default()
    };
    match session.call(request).await? {
        Response::CloseGrant(result) => Ok(result.was_open),
        _ => Err(CallError::Protocol),
    }
}

pub async fn lock<S: ByteStream>(session: &mut Session<S>) -> Result<u32, CallError> {
    match session.call(Lock::default()).await? {
        Response::Lock(result) => Ok(result.closed_grants),
        _ => Err(CallError::Protocol),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientView {
    pub client: ClientId,
    pub name: String,
    pub role: Role,
}

pub async fn clients<S: ByteStream>(
    session: &mut Session<S>,
) -> Result<Vec<ClientView>, CallError> {
    let Response::Clients(list) = session.call(ListClients::default()).await? else {
        return Err(CallError::Protocol);
    };
    if list.clients.len() > MAX_LIST_ENTRIES {
        return Err(CallError::Protocol);
    }
    list.clients.into_iter().map(client_view).collect()
}

fn client_view(client: EnrolledClient) -> Result<ClientView, CallError> {
    if !is_name(&client.name) {
        return Err(CallError::Protocol);
    }
    Ok(ClientView {
        client: ClientId::parse(&client.client_id).map_err(|_| CallError::Protocol)?,
        name: client.name,
        role: client.role.as_known().unwrap_or(Role::ROLE_UNSPECIFIED),
    })
}
