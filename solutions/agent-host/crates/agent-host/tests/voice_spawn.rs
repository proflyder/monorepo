use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_host::InstanceConfig;
use agent_host::agents::Agents;
use agent_host::config::AgentsConfig;
use agent_work::{
    AgentOption, AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkError,
    WorkFuture, WorkList, WorkResult, WorkStatus,
};
use serde_json::{Value, json};

const OPUS: &str = "claude-opus-5-6";
const SONNET: &str = "claude-sonnet-5-6";
const DEEPSEEK: &str = "opencode-go/deepseek-v4.1-flash";

fn repo_file(variable: &str, relative: &str) -> PathBuf {
    std::env::var(variable).map_or_else(
        |_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../..")
                .join(relative)
        },
        PathBuf::from,
    )
}

fn personal() -> AgentsConfig {
    let config = InstanceConfig::load(&repo_file(
        "PERSONAL_INSTANCE_CONFIG",
        "projects/home/kubernetes/agent-host/personal/instance/agent.yaml",
    ))
    .expect("personal config");
    let mut agents = config.agents.expect("agents block");
    agents.names_file = Some(repo_file(
        "AGENT_NAMES_FILE",
        "projects/home/kubernetes/mcp-gateway/manifests/agent-names.yaml",
    ));
    agents
}

#[derive(Default)]
struct LiveNode {
    starts: Mutex<Vec<StartWork>>,
}

fn unused<'a, T>() -> WorkFuture<'a, T> {
    Box::pin(async { Err(WorkError::new("unused", "unused")) })
}

fn offer(provider: &str, model: &str, efforts: &[&str]) -> AgentOption {
    AgentOption {
        provider: provider.to_owned(),
        model: model.to_owned(),
        efforts: efforts.iter().map(|level| (*level).to_owned()).collect(),
    }
}

fn project(alias: &str) -> Target {
    Target {
        id: alias.to_owned(),
        name: alias.to_owned(),
        agents: vec![
            offer("claude-code", OPUS, &["low", "medium", "high"]),
            offer("claude-code", SONNET, &["low", "medium", "high"]),
            offer("codex", "gpt-default", &["low", "medium"]),
            offer("acp-opencode", DEEPSEEK, &["low", "high"]),
        ],
    }
}

impl AgentWork for LiveNode {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        Box::pin(async { Ok(["desktop", "monorepo", "site"].map(project).to_vec()) })
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        self.starts.lock().expect("starts").push(request);
        Box::pin(async {
            Ok(Started {
                id: "task-1".to_owned(),
                repeated: false,
                detail: Value::Null,
            })
        })
    }

    fn status<'a>(&'a self, _: &'a str) -> WorkFuture<'a, WorkStatus> {
        unused()
    }

    fn result<'a>(&'a self, _: &'a str, _: i64) -> WorkFuture<'a, WorkResult> {
        unused()
    }

    fn send(&self, _: SendWork) -> WorkFuture<'_, Sent> {
        unused()
    }

    fn stop<'a>(&'a self, _: &'a str) -> WorkFuture<'a, Value> {
        unused()
    }
}

impl WorkList for LiveNode {
    fn list(&self, _: ListWork) -> WorkFuture<'_, Value> {
        unused()
    }
}

async fn start_with(settings: &AgentsConfig, args: Value) -> Result<StartWork, String> {
    let node = Arc::new(LiveNode::default());
    let hub = Arc::clone(&node) as Arc<dyn WorkList>;
    Agents::new(Some(hub), settings, "token".into())
        .call_tool("agent_thread_start", &args)
        .await?;
    let mut starts = node.starts.lock().expect("starts");
    assert_eq!(starts.len(), 1);
    Ok(starts.remove(0))
}

async fn start(args: Value) -> Result<StartWork, String> {
    start_with(&personal(), args).await
}

#[tokio::test]
async fn a_voice_request_reaches_the_right_target_with_the_worker_rules() {
    let started = start(json!({
        "project": "монорепе",
        "prompt": "проверь ридми",
        "title": "Проверить ридми",
    }))
    .await
    .expect("start");
    assert_eq!(started.target.as_deref(), Some("monorepo"));
    assert_eq!(started.title.as_deref(), Some("Проверить ридми"));
    let prompt = started.text;
    assert!(prompt.starts_with("проверь ридми\n\nПравила:"), "{prompt}");
    assert!(prompt.contains("запуск других агентов"), "{prompt}");
    assert_eq!(prompt.matches("Правила:").count(), 1, "{prompt}");
}

#[tokio::test]
async fn instance_rules_replace_the_shared_ones() {
    let settings = AgentsConfig {
        prompt_rules: Some(" own rules\n".into()),
        ..personal()
    };
    let order = json!({ "project": "monorepo", "prompt": "x" });
    let started = start_with(&settings, order).await.expect("start");
    assert_eq!(started.text, "x\n\nown rules");
}

#[tokio::test]
async fn spoken_projects_resolve_or_are_refused_with_the_available_names() {
    for (spoken, id) in [
        ("монорепа", "monorepo"),
        ("манарепу", "monorepo"),
        ("станции", "monorepo"),
        ("блямбу", "monorepo"),
        ("сайте", "site"),
        ("компе", "desktop"),
    ] {
        let started = start(json!({ "project": spoken, "prompt": "x" }))
            .await
            .expect(spoken);
        assert_eq!(started.target.as_deref(), Some(id), "{spoken}");
    }
    for absent in ["погода", "английские заметки"] {
        let refused = start(json!({ "project": absent, "prompt": "x" }))
            .await
            .expect_err("refused");
        assert!(
            refused.contains("not available") && refused.contains("desktop, monorepo, site"),
            "{refused}"
        );
    }
}

#[tokio::test]
async fn spoken_agents_and_efforts_pick_what_the_node_offers() {
    let order = |mut args: Value| {
        args["project"] = json!("монорепа");
        args["prompt"] = json!("x");
        args
    };
    for (args, provider, model, effort) in [
        (json!({ "model": "сонетом" }), "claude-code", SONNET, None),
        (json!({ "model": "клод" }), "claude-code", OPUS, None),
        (json!({ "model": "кодексом" }), "codex", "gpt-default", None),
        (json!({ "provider": "codex" }), "codex", "gpt-default", None),
        (
            json!({ "provider": "дипсик", "reasoning_level": "серьёзно" }),
            "acp-opencode",
            DEEPSEEK,
            Some("high"),
        ),
        (
            json!({ "model": OPUS, "reasoning_level": "на среднем" }),
            "claude-code",
            OPUS,
            Some("medium"),
        ),
    ] {
        let agent = start(order(args.clone())).await.expect("start").agent;
        assert_eq!(agent.provider.as_deref(), Some(provider), "{args}");
        assert_eq!(agent.model.as_deref(), Some(model), "{args}");
        assert_eq!(agent.effort.as_deref(), effort, "{args}");
    }
    for args in [
        json!({ "provider": "codex", "model": "опус" }),
        json!({ "model": "чайник" }),
        json!({ "provider": "codex", "reasoning_level": "high" }),
    ] {
        assert!(start(order(args.clone())).await.is_err(), "{args}");
    }
}

#[tokio::test]
async fn a_missing_names_file_keeps_exact_names_working() {
    let settings = AgentsConfig {
        names_file: Some("/nonexistent/agent-names.yaml".into()),
        ..personal()
    };
    let order = json!({ "project": "Monorepo", "prompt": "x" });
    let started = start_with(&settings, order).await.expect("exact name");
    assert_eq!(started.text, "x");
}
