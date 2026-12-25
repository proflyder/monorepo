use std::fmt;

use hub_protocol::key::{AppId, ClientId, NodeId};
use serde::Serialize;

use crate::approval::role_name;
use crate::control::NodeView;
use crate::duration::show_seconds;
use crate::registry::{Alias, Node};
use crate::session::CallError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    Online,
    Locked,
    Offline,
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AppReport {
    #[serde(serialize_with = "as_text")]
    pub app: AppId,
    pub address: String,
    pub running: Option<bool>,
    pub max_duration_s: Option<u32>,
    pub remaining_s: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AssistantReport {
    #[serde(serialize_with = "as_text")]
    pub app: AppId,
    pub max_duration_s: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeReport {
    #[serde(serialize_with = "as_text")]
    pub alias: Alias,
    #[serde(serialize_with = "as_text")]
    pub node_id: NodeId,
    pub state: NodeState,
    pub problem: Option<String>,
    pub clock_problem: Option<String>,
    pub role: Option<&'static str>,
    pub apps: Vec<AppReport>,
    pub assistant_apps: Vec<AssistantReport>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    #[serde(serialize_with = "as_text")]
    pub client_id: ClientId,
    pub nodes: Vec<NodeReport>,
}

fn as_text<S: serde::Serializer>(value: &impl fmt::Display, to: S) -> Result<S::Ok, S::Error> {
    to.collect_str(value)
}

impl NodeReport {
    #[must_use]
    pub fn new(node: &Node, view: &Result<NodeView, CallError>) -> Self {
        let state = match view {
            Ok(view) if view.locked => NodeState::Locked,
            Ok(_) => NodeState::Online,
            Err(error) if error.is_temporary() || *error == CallError::Timeout => {
                NodeState::Offline
            }
            Err(_) => NodeState::Refused,
        };
        let known = view.as_ref().ok();
        let apps = node
            .apps
            .iter()
            .map(|route| {
                let seen = known.and_then(|view| view.apps.iter().find(|app| app.app == route.app));
                AppReport {
                    app: route.app.clone(),
                    address: format!("{}:{}", node.host, route.port),
                    running: seen.map(|app| app.running),
                    max_duration_s: seen.map(|app| app.max_duration_s),
                    remaining_s: seen.and_then(|app| app.remaining_s),
                }
            })
            .collect();
        let assistant_apps = known
            .iter()
            .flat_map(|view| &view.assistant)
            .map(|assistant| AssistantReport {
                app: assistant.app.clone(),
                max_duration_s: assistant.max_duration_s,
            })
            .collect();
        Self {
            alias: node.alias.clone(),
            node_id: node.endpoint.node(),
            state,
            problem: view.as_ref().err().map(ToString::to_string),
            clock_problem: known
                .and_then(|view| view.clock)
                .map(|problem| problem.to_string()),
            role: known.map(|view| role_name(view.role)),
            apps,
            assistant_apps,
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(formatter, "client {}", self.client_id)?;
        for node in &self.nodes {
            let state = match node.state {
                NodeState::Online => "online",
                NodeState::Locked => "locked",
                NodeState::Offline => "offline",
                NodeState::Refused => "refused",
            };
            write!(formatter, "{} {state}", node.alias)?;
            if let Some(role) = node.role {
                write!(formatter, ", {role}")?;
            }
            if let Some(problem) = &node.problem {
                write!(formatter, ": {problem}")?;
            }
            writeln!(formatter)?;
            if let Some(problem) = &node.clock_problem {
                writeln!(formatter, "  clock: {problem}")?;
            }
            for app in &node.apps {
                writeln!(formatter, "  {} {} {}", app.app, app.address, access(app))?;
            }
            for assistant in &node.assistant_apps {
                let longest = show_seconds(assistant.max_duration_s);
                writeln!(
                    formatter,
                    "  {} for the assistant, up to {longest}",
                    assistant.app
                )?;
            }
        }
        Ok(())
    }
}

fn access(app: &AppReport) -> String {
    match (app.running, app.remaining_s) {
        (None, _) => "unknown".to_owned(),
        (Some(_), None) => "closed".to_owned(),
        (Some(true), Some(seconds)) => format!("open for {}", show_seconds(seconds)),
        (Some(false), Some(seconds)) => {
            format!("open for {}, not running", show_seconds(seconds))
        }
    }
}
