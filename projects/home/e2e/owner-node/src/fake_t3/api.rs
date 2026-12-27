use std::collections::HashMap;
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;

use serde_json::{Value, json};

const PROJECT: &str = "p-1";
const TIME: &str = "2026-01-01T00:00:00.000Z";

pub fn data() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("T3CODE_HOME").expect("T3CODE_HOME"));
    home.join("userdata")
}

pub fn answer(path: &str, port: u16, body: &str) -> Option<Value> {
    match path {
        "/oauth/mcp/register" => Some(json!({ "client_id": "client-1" })),
        "/oauth/mcp/decision" => Some(decide(port, &parsed(body))),
        "/oauth/mcp/token" => Some(token(body)),
        "/oauth/mcp/revoke" => Some(json!({})),
        "/mcp" => called(&parsed(body)),
        _ => None,
    }
}

fn parsed(body: &str) -> Value {
    serde_json::from_str(body).expect("JSON")
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().expect("text")
}

fn decide(port: u16, request: &Value) -> Value {
    let (asked, decision) = (&request["authorization"], &request["decision"]);
    assert_eq!(decision["code"], "fake-code");
    let redirect = format!(
        "{}?code={}&state={}&iss=http://127.0.0.1:{port}",
        text(asked, "redirect_uri"),
        text(decision, "access"),
        text(asked, "state"),
    );
    json!({ "redirectTo": redirect })
}

fn token(body: &str) -> Value {
    let fields: HashMap<_, _> = body
        .split('&')
        .filter_map(|field| field.split_once('='))
        .collect();
    let scope = match fields["code"] {
        "read-only" => "orchestration:read",
        _ => "orchestration:read orchestration:operate",
    };
    json!({
        "access_token": "token", "token_type": "Bearer", "expires_in": 2_592_000, "scope": scope,
    })
}

fn called(request: &Value) -> Option<Value> {
    if request["method"] != "tools/call" {
        return None;
    }
    let params = &request["params"];
    let content = use_tool(text(params, "name"), &params["arguments"]);
    Some(json!({
        "jsonrpc": "2.0", "id": request["id"],
        "result": { "content": [], "structuredContent": content },
    }))
}

fn use_tool(tool: &str, arguments: &Value) -> Value {
    match tool {
        "t3_project_list" => json!({
            "projects": [{ "id": PROJECT, "title": "Project", "workspaceRoot": data() }],
            "nextCursor": null,
        }),
        "t3_thread_list" => json!({ "projectId": null, "threads": [], "nextCursor": null }),
        "t3_thread_launch" => {
            note(tool, arguments);
            json!({ "threadId": "thread-1", "runId": "run-1", "status": "running" })
        }
        "t3_thread_send" | "t3_thread_interrupt" => {
            note(tool, arguments);
            page()
        }
        "t3_thread_read" => page(),
        _ => panic!("the node must not call {tool}"),
    }
}

fn note(tool: &str, arguments: &Value) {
    let mut calls = File::options()
        .create(true)
        .append(true)
        .open(data().join("calls"))
        .expect("calls");
    writeln!(calls, "{tool} {arguments}").expect("note");
}

fn page() -> Value {
    let calls = std::fs::read_to_string(data().join("calls")).expect("calls");
    let calls: Vec<_> = calls
        .lines()
        .filter_map(|line| line.split_once(' '))
        .collect();
    let launch = calls.iter().rfind(|(tool, _)| *tool == "t3_thread_launch");
    let launch = parsed(launch.expect("a launch").1);
    let is_stopped = calls
        .last()
        .is_some_and(|(tool, _)| *tool == "t3_thread_interrupt");
    json!({
        "thread": {
            "threadId": "thread-1", "projectId": PROJECT, "title": launch["title"],
            "runtimeMode": launch["runtimeMode"], "runCount": 1, "pendingRequestCount": 0,
            "status": if is_stopped { "interrupted" } else { "running" }, "updatedAt": TIME,
        },
        "items": [],
    })
}
