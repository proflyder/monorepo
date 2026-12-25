use hub_connector::agent::RouteState;
use hub_connector::duration::show_seconds;
use hub_connector::registry::Alias;
use hub_connector::report::{AppReport, NodeReport, NodeState, Report};
use hub_protocol::key::AppId;

const DURATIONS: [u32; 4] = [15 * 60, 60 * 60, 4 * 60 * 60, 8 * 60 * 60];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Open {
        node: Alias,
        app: AppId,
        seconds: u32,
    },
    Renew {
        node: Alias,
        app: AppId,
        seconds: u32,
    },
    Close {
        node: Alias,
        app: AppId,
    },
    Lock {
        node: Alias,
    },
    Refresh,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Text(String),
    Action { text: String, command: TrayCommand },
    Submenu { text: String, entries: Vec<Self> },
    Separator,
}

fn action(text: impl Into<String>, command: TrayCommand) -> Entry {
    Entry::Action {
        text: text.into(),
        command,
    }
}

#[must_use]
pub fn menu(report: Option<&Report>, routes: &[RouteState]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = match report {
        None => vec![Entry::Text("Looking for the nodes".to_owned())],
        Some(report) if report.nodes.is_empty() => vec![Entry::Text("No nodes yet".to_owned())],
        Some(report) => report
            .nodes
            .iter()
            .map(|node| node_menu(node, routes))
            .collect(),
    };
    entries.push(Entry::Separator);
    entries.push(action("Refresh", TrayCommand::Refresh));
    entries.push(action("Quit", TrayCommand::Quit));
    entries
}

#[must_use]
pub fn tooltip(report: Option<&Report>) -> String {
    let Some(report) = report else {
        return "Agent hub".to_owned();
    };
    let online = |node: &&NodeReport| matches!(node.state, NodeState::Online | NodeState::Locked);
    let open = report
        .nodes
        .iter()
        .flat_map(|node| &node.apps)
        .filter(|app| app.remaining_s.is_some())
        .count();
    let reachable = report.nodes.iter().filter(online).count();
    let total = report.nodes.len();
    format!("Agent hub: {reachable} of {total} nodes online, {open} open")
}

fn node_menu(node: &NodeReport, routes: &[RouteState]) -> Entry {
    let state = match node.state {
        NodeState::Online => "online",
        NodeState::Locked => "locked",
        NodeState::Offline => "offline",
        NodeState::Refused => "refused",
    };
    let problems = node.problem.iter().chain(&node.clock_problem);
    let mut entries: Vec<Entry> = problems.cloned().map(Entry::Text).collect();
    for app in &node.apps {
        entries.push(app_menu(node, app, routes));
    }
    for assistant in &node.assistant_apps {
        let longest = show_seconds(assistant.max_duration_s);
        let text = format!("{} for the assistant, up to {longest}", assistant.app);
        entries.push(Entry::Text(text));
    }
    if node.state == NodeState::Online {
        let node = node.alias.clone();
        entries.push(Entry::Separator);
        entries.push(action("Lock this node", TrayCommand::Lock { node }));
    }
    Entry::Submenu {
        text: format!("{} ({state})", node.alias),
        entries,
    }
}

fn app_menu(node: &NodeReport, app: &AppReport, routes: &[RouteState]) -> Entry {
    let problem = routes
        .iter()
        .find(|state| state.route.node == node.alias && state.route.app == app.app)
        .and_then(|state| state.problem);
    let mut entries = vec![Entry::Text(format!("http://{}", app.address))];
    entries.extend(problem.map(|problem| Entry::Text(problem.to_string())));
    let longest = app.max_duration_s.unwrap_or(0);
    let offered = DURATIONS
        .into_iter()
        .filter(|seconds| node.state == NodeState::Online && *seconds <= longest);
    let of = |seconds| (node.alias.clone(), app.app.clone(), show_seconds(seconds));
    for seconds in offered {
        let (node, app_id, time) = of(seconds);
        entries.push(match app.remaining_s {
            None => action(
                format!("Open for {time}"),
                TrayCommand::Open {
                    node,
                    app: app_id,
                    seconds,
                },
            ),
            Some(_) => action(
                format!("Extend to {time} from now"),
                TrayCommand::Renew {
                    node,
                    app: app_id,
                    seconds,
                },
            ),
        });
    }
    let text = app.remaining_s.map_or_else(
        || format!("{}: closed", app.app),
        |seconds| {
            let (node, app_id, time) = of(seconds);
            entries.push(action(
                "Close access",
                TrayCommand::Close { node, app: app_id },
            ));
            format!("{}: open for {time}", app.app)
        },
    );
    Entry::Submenu { text, entries }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddrV4;
    use std::sync::Arc;

    use hub_connector::channels::Endpoint;
    use hub_connector::forward::{BindError, Route};
    use hub_connector::report::AssistantReport;
    use hub_identity::signer::Signer as _;
    use hub_testing::signer;

    use super::*;

    fn report(state: NodeState, remaining_s: Option<u32>) -> Report {
        let key = signer(1).public_key().digest();
        Report {
            client_id: key.into(),
            nodes: vec![NodeReport {
                alias: Alias::parse("shop").expect("alias"),
                node_id: key.into(),
                state,
                problem: None,
                clock_problem: None,
                assistant_apps: Vec::new(),
                role: Some("owner"),
                apps: vec![AppReport {
                    app: AppId::parse("terminal").expect("application"),
                    address: "127.0.0.2:41000".to_owned(),
                    running: Some(true),
                    max_duration_s: Some(3600),
                    remaining_s,
                }],
            }],
        }
    }

    fn commands(entries: &[Entry]) -> Vec<TrayCommand> {
        entries
            .iter()
            .flat_map(|entry| match entry {
                Entry::Action { command, .. } => vec![command.clone()],
                Entry::Submenu { entries, .. } => commands(entries),
                Entry::Text(_) | Entry::Separator => vec![],
            })
            .collect()
    }

    #[test]
    fn only_durations_the_node_allows_are_offered() {
        let commands = commands(&menu(Some(&report(NodeState::Online, None)), &[]));
        let opened: Vec<u32> = commands
            .iter()
            .filter_map(|command| match command {
                TrayCommand::Open { seconds, .. } => Some(*seconds),
                _ => None,
            })
            .collect();
        assert_eq!(opened, [900, 3600]);
        assert!(!commands.iter().any(is_close));
        assert!(commands.contains(&TrayCommand::Lock {
            node: Alias::parse("shop").expect("alias")
        }));
    }

    fn is_close(command: &TrayCommand) -> bool {
        matches!(command, TrayCommand::Close { .. })
    }

    #[test]
    fn open_access_can_be_extended_and_closed() {
        let commands = commands(&menu(Some(&report(NodeState::Online, Some(60))), &[]));
        assert!(commands.iter().any(is_close));
        let extends = |command: &TrayCommand| matches!(command, TrayCommand::Renew { .. });
        assert!(commands.iter().any(extends));
    }

    #[test]
    fn a_node_that_is_not_online_offers_nothing_to_open() {
        for state in [NodeState::Locked, NodeState::Offline, NodeState::Refused] {
            let commands = commands(&menu(Some(&report(state, None)), &[]));
            assert_eq!(commands, [TrayCommand::Refresh, TrayCommand::Quit]);
        }
    }

    #[test]
    fn a_taken_port_is_visible() {
        let report = report(NodeState::Online, None);
        let route = Route {
            node: report.nodes[0].alias.clone(),
            endpoint: Endpoint {
                node_key: signer(1).public_key().digest(),
                relay_address: "192.0.2.10:7443".to_owned(),
            },
            app: report.nodes[0].apps[0].app.clone(),
            address: SocketAddrV4::new([127, 0, 0, 2].into(), 41_000),
        };
        let state = RouteState {
            route: Arc::new(route),
            problem: Some(BindError::Taken),
        };
        let shown = format!("{:?}", menu(Some(&report), &[state]));
        assert!(shown.contains("the port is taken by another program"));
    }

    #[test]
    fn a_clock_problem_and_the_limit_of_the_assistant_are_visible() {
        let mut report = report(NodeState::Online, None);
        report.nodes[0].clock_problem = Some("the date on the node is wrong".to_owned());
        report.nodes[0].assistant_apps = vec![AssistantReport {
            app: AppId::parse("tasks").expect("application"),
            max_duration_s: 7200,
        }];
        let shown = format!("{:?}", menu(Some(&report), &[]));
        assert!(shown.contains("the date on the node is wrong"));
        assert!(shown.contains("tasks for the assistant, up to 2 h"));
    }

    #[test]
    fn the_tooltip_counts_nodes_and_open_access() {
        assert_eq!(
            tooltip(Some(&report(NodeState::Online, Some(5)))),
            "Agent hub: 1 of 1 nodes online, 1 open"
        );
        assert_eq!(tooltip(None), "Agent hub");
    }
}
