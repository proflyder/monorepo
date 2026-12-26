use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_host::InstanceConfig;
use agent_host::agents::Agents;
use agent_host::bb_tools::{BbTools, Bridge};
use agent_host::config::BbDefaults;
use agent_host::runner::BoxFuture;
use serde_json::{Value, json};

const OPUS: &str = "claude-opus-5-6";
const SONNET: &str = "claude-sonnet-5-6";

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

fn personal() -> InstanceConfig {
    let mut config = InstanceConfig::load(&repo_file(
        "PERSONAL_INSTANCE_CONFIG",
        "projects/home/kubernetes/agent-host/personal/instance/agent.yaml",
    ))
    .expect("personal config");
    config.bb_spawn.targets_file = Some(repo_file(
        "BB_TARGETS_FILE",
        "projects/home/kubernetes/mcp-gateway/manifests/bb-targets.yaml",
    ));
    config
}

#[derive(Default)]
struct LiveBridge {
    spawns: Mutex<Vec<Value>>,
}

fn model(name: &str, levels: &[&str]) -> Value {
    json!({ "model": name, "defaultReasoningLevel": levels[0], "reasoningLevels": levels })
}

fn project(id: &str, name: &str) -> Value {
    json!({
        "projectId": id,
        "name": name,
        "profile": "personal",
        "providers": [
            { "providerId": "codex", "models": [model("gpt-default", &["medium", "low"])] },
            { "providerId": "claude-code", "models": [
                model(SONNET, &["high", "medium", "low"]),
                model(OPUS, &["high", "medium", "low"]),
            ] },
            { "providerId": "acp-opencode", "models": [
                model("opencode-go/other", &["low"]),
                model("opencode-go/deepseek-v4.1-flash", &["low", "high"]),
            ] },
        ],
    })
}

impl Bridge for LiveBridge {
    fn call(&self, request: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let result = if request["method"] == "targets" {
                json!({ "projects": [
                    project("proj_desktop", "Desktop"),
                    project("${BB_PROJECT_STATION_LAB}", "Monorepo"),
                    project("proj_site", "someone.github.io"),
                ] })
            } else {
                self.spawns
                    .lock()
                    .expect("spawns")
                    .push(request["params"].clone());
                json!({ "threadId": "thr_1" })
            };
            Ok(json!({ "ok": true, "result": result }))
        })
    }
}

fn tools(bridge: &Arc<LiveBridge>) -> Agents {
    let config = personal();
    let bb = config.bb.expect("bb block");
    let threads = BbTools::with_lock(
        Arc::clone(bridge) as Arc<dyn Bridge>,
        bb.defaults,
        bb.locked,
    )
    .with_spawn(&config.bb_spawn);
    Agents::new(threads, "token".into())
}

async fn start(args: Value) -> Result<Value, String> {
    let bridge = Arc::new(LiveBridge::default());
    tools(&bridge)
        .call_tool("agent_thread_start", &args)
        .await?;
    let mut spawns = bridge.spawns.lock().expect("spawns");
    assert_eq!(spawns.len(), 1);
    Ok(spawns.remove(0))
}

fn target(spawn: &Value) -> [&str; 4] {
    ["projectId", "providerId", "model", "reasoningLevel"]
        .map(|key| spawn[key].as_str().unwrap_or_default())
}

#[tokio::test]
async fn the_failed_voice_request_now_reaches_the_right_target() {
    let spawn = start(json!({
        "project": "монорепе",
        "prompt": "проверь ридми",
        "title": "Проверить ридми",
    }))
    .await
    .expect("spawn");
    assert_eq!(
        target(&spawn),
        ["${BB_PROJECT_STATION_LAB}", "claude-code", OPUS, "low"]
    );
    assert_eq!(spawn["title"], "Проверить ридми");
    let prompt = spawn["prompt"].as_str().expect("prompt");
    assert!(prompt.starts_with("проверь ридми\n\nПравила:"), "{prompt}");
    assert!(prompt.contains("запуск других агентов"), "{prompt}");
    assert_eq!(prompt.matches("Правила:").count(), 1, "{prompt}");
}

#[tokio::test]
async fn instance_rules_replace_the_shared_ones() {
    let mut spawn = personal().bb_spawn;
    spawn.prompt_rules = Some(" own rules\n".into());
    let bridge = Arc::new(LiveBridge::default());
    let threads = BbTools::new(
        Arc::clone(&bridge) as Arc<dyn Bridge>,
        BbDefaults::default(),
    )
    .with_spawn(&spawn);
    Agents::new(threads, "token".into())
        .call_tool(
            "agent_thread_start",
            &json!({ "project": "monorepo", "prompt": "x" }),
        )
        .await
        .expect("spawn");
    let spawns = bridge.spawns.lock().expect("spawns");
    assert_eq!(spawns[0]["prompt"], "x\n\nown rules");
}

#[tokio::test]
async fn spoken_projects_resolve_or_are_refused_with_the_available_names() {
    for (spoken, id) in [
        ("монорепа", "${BB_PROJECT_STATION_LAB}"),
        ("манарепу", "${BB_PROJECT_STATION_LAB}"),
        ("станции", "${BB_PROJECT_STATION_LAB}"),
        ("блямбу", "${BB_PROJECT_STATION_LAB}"),
        ("сайте", "proj_site"),
        ("компе", "proj_desktop"),
    ] {
        let spawn = start(json!({ "project": spoken, "prompt": "x" }))
            .await
            .expect(spoken);
        assert_eq!(spawn["projectId"], id, "{spoken}");
    }
    let refused = start(json!({ "project": "погода", "prompt": "x" }))
        .await
        .expect_err("refused");
    assert!(
        refused.contains("not available")
            && refused.contains("Desktop, Monorepo, someone.github.io"),
        "{refused}"
    );
}

#[tokio::test]
async fn spoken_agents_and_efforts_pick_the_provider_and_its_own_model() {
    for (args, expected) in [
        (
            json!({ "model": "сонетом" }),
            ["claude-code", SONNET, "low"],
        ),
        (json!({ "model": "клод" }), ["claude-code", OPUS, "low"]),
        (
            json!({ "model": "кодексом" }),
            ["codex", "gpt-default", "low"],
        ),
        (
            json!({ "provider": "codex" }),
            ["codex", "gpt-default", "low"],
        ),
        (
            json!({ "provider": "дипсик", "reasoning_level": "серьёзно" }),
            ["acp-opencode", "opencode-go/deepseek-v4.1-flash", "high"],
        ),
        (
            json!({ "provider": "acp-opencode" }),
            ["acp-opencode", "opencode-go/deepseek-v4.1-flash", "low"],
        ),
        (
            json!({ "model": OPUS, "reasoning_level": "на среднем" }),
            ["claude-code", OPUS, "medium"],
        ),
    ] {
        let mut request = args.clone();
        request["project"] = json!("монорепа");
        request["prompt"] = json!("x");
        let spawn = start(request).await.expect("spawn");
        assert_eq!(target(&spawn)[1..], expected, "{args}");
    }
    for args in [
        json!({ "provider": "codex", "model": "опус" }),
        json!({ "model": "чайник" }),
        json!({ "provider": "codex", "reasoning_level": "high" }),
    ] {
        let mut request = args.clone();
        request["project"] = json!("монорепа");
        request["prompt"] = json!("x");
        assert!(start(request).await.is_err(), "{args}");
    }
}

#[tokio::test]
async fn a_configured_project_is_never_matched_by_sound() {
    let tools = BbTools::new(
        Arc::new(LiveBridge::default()),
        BbDefaults {
            project: Some("монорепа".into()),
            ..BbDefaults::default()
        },
    )
    .with_spawn(&personal().bb_spawn);
    let error = tools.pinned_target().await.expect_err("exact names only");
    assert!(error.contains("not available"), "{error}");
}

#[tokio::test]
async fn a_missing_names_file_keeps_exact_names_working() {
    let mut spawn = personal().bb_spawn;
    spawn.targets_file = Some("/nonexistent/bb-targets.yaml".into());
    let bridge = Arc::new(LiveBridge::default());
    let threads = BbTools::new(
        Arc::clone(&bridge) as Arc<dyn Bridge>,
        BbDefaults::default(),
    )
    .with_spawn(&spawn);
    let tools = Agents::new(threads, "token".into());
    tools
        .call_tool(
            "agent_thread_start",
            &json!({ "project": "monorepo", "prompt": "x" }),
        )
        .await
        .expect("exact name");
}
