use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_host::cli_rpc::CliRpcRunner;
use agent_host::cli_stream::CliStreamRunner;
use agent_host::config::RunnerConfig;
use agent_host::contract::{self, Fixture};
use agent_host::mcp_catalog::ToolCatalog;
use agent_host::{Event, FailureKind, InstanceConfig, Runner, SessionSpec, TurnInput};

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata")
}

fn script(variable: &str, name: &str) -> PathBuf {
    let path = std::env::var(variable).map_or_else(|_| testdata().join(name), PathBuf::from);
    std::fs::canonicalize(path).expect("fake cli exists")
}

fn instance_dir() -> PathBuf {
    std::env::var("INSTANCE_DIR").map_or_else(|_| testdata().join("instance"), PathBuf::from)
}

struct Setup {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_path_buf();
        let source = std::fs::canonicalize(instance_dir()).expect("instance dir");
        for name in [
            "persona.md",
            "prompts/chat.md",
            "prompts/voice.md",
            "skills/report/SKILL.md",
        ] {
            let target = root.join(name);
            std::fs::create_dir_all(target.parent().expect("parent")).expect("mkdir");
            std::fs::copy(source.join(name), target).expect("copy");
        }
        Self { _dir: dir, root }
    }

    fn log(&self) -> PathBuf {
        self.root.join("cli.log")
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(self.log()).unwrap_or_default()
    }

    fn config(&self, runner: &str, extra_process: &str, mode: &str) -> InstanceConfig {
        let text = format!(
            "
instance: test
state_dir: state
persona_file: persona.md
skills:
  dir: skills
  enabled: [report]
mcp_servers:
  home:
    url: http://home.example.invalid/mcp
    token_env: HOME_MCP_TOKEN
  infra:
    url: http://infra.example.invalid/mcp
toolsets:
  home: [\"mcp__home__*\"]
  infra: [\"mcp__infra__status\"]
channels:
  chat:
    prompt_file: prompts/chat.md
    toolsets: [home, infra]
    deny_tools: [\"mcp__infra__restart*\"]
    skills: [report]
    process: {mode}
    quote_context: true
  voice:
    prompt_file: prompts/voice.md
    toolsets: [home]
    mcp_servers: [home]
    process: warm
    reply_budget_ms: 6000
{runner}
      FAKE_CLI_LOG: {log}
      HOME: {state}/home
      AGENT_CONFIG_DIR: {state}/agent
{extra_process}
",
            log = self.log().display(),
            state = self.root.join("state").display(),
        );
        InstanceConfig::parse(&text, &self.root).expect("config parses")
    }

    fn stream(&self, extra_process: &str, mode: &str) -> InstanceConfig {
        let runner = format!(
            "runner:
  kind: cli-stream
  skills_link: state/agent/skills
  args:
    base:
      - [\"--print-stream\"]
      - [\"--strict-tools\", \"--tool-config\", \"{{mcp_config}}\"]
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{{builtin_tools}}\"]
      - [\"--allow\", \"{{allowed_tools}}\"]
      - [\"--deny\", \"{{denied_tools}}\"]
      - [\"--system-file\", \"{{system_prompt_file}}\"]
      - [\"--model\", \"{{model}}\"]
    new_session: [[\"--new-session\", \"{{session_id}}\"]]
    resume_session: [[\"--resume-session\", \"{{session_id}}\"]]
    warm: [[\"--stream-input\"]]
  login:
    args: [[\"--interactive-login\"]]
    credentials_file: {state}/agent/credentials.json
  guarantees:
    config_dir_env: AGENT_CONFIG_DIR
    arg_groups:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{{builtin_tools}}\"]
      - [\"--strict-tools\", \"--tool-config\", \"{{mcp_config}}\"]
  process:
    program: {}
    model: test-model
    default_deny_tools: [shell, edit]
    env_passthrough: [HOME_MCP_TOKEN]
    env:",
            script("FAKE_STREAM_CLI", "fake-stream-cli.sh").display(),
            state = self.root.join("state").display(),
        );
        self.config(&runner, extra_process, mode)
    }

    fn rpc(&self, extra_process: &str, mode: &str) -> InstanceConfig {
        let runner = format!(
            "runner:
  kind: cli-rpc
  args: [[\"serve-rpc\"]]
  mcp_server_args:
    - [\"--tool-server\", \"{{name}}={{url}}\"]
    - [\"--tool-server-token-env\", \"{{name}}={{token_env}}\"]
    - [\"--tool-server-tools\", \"{{name}}={{server_tools}}\"]
  thread_params:
    model: \"{{model}}\"
    instructions: \"{{system_prompt}}\"
    approvals: on-request
  guarantees:
    config_dir_env: AGENT_CONFIG_DIR
    params:
      approvals: on-request
  process:
    program: {}
    model: test-model
    env:",
            script("FAKE_RPC_CLI", "fake-rpc-cli.sh").display()
        );
        self.config(&runner, extra_process, mode)
    }
}

fn stream_runner(config: &InstanceConfig) -> Arc<CliStreamRunner> {
    let RunnerConfig::CliStream(runner) = &config.runner else {
        panic!("cli-stream config")
    };
    CliStreamRunner::new(config, runner).expect("runner")
}

fn rpc_runner(config: &InstanceConfig) -> Arc<CliRpcRunner> {
    let RunnerConfig::CliRpc(runner) = &config.runner else {
        panic!("cli-rpc config")
    };
    CliRpcRunner::new(config, runner).expect("runner")
}

async fn one_turn(
    runner: &dyn Runner,
    conversation: &str,
    channel: &str,
    text: &str,
) -> Vec<Event> {
    let handle = runner
        .start(SessionSpec::new(conversation, channel))
        .await
        .expect("start");
    turn(runner, &handle.id, text).await
}

async fn turn(runner: &dyn Runner, id: &agent_host::SessionId, text: &str) -> Vec<Event> {
    let stream = runner
        .turn(id.clone(), TurnInput::text(text))
        .await
        .expect("turn");
    tokio::time::timeout(Duration::from_secs(20), stream.collect())
        .await
        .expect("turn ends")
}

fn contract_fixture(runner: Arc<dyn Runner>) -> Fixture {
    Fixture {
        runner,
        instance: "test".into(),
        channel: "chat".into(),
        hold_prompt: "hold".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_cold_satisfies_the_contract() {
    let setup = Setup::new();
    let config = setup.stream("", "cold");
    contract::run_all(&|| contract_fixture(stream_runner(&config))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_warm_satisfies_the_contract() {
    let setup = Setup::new();
    let config = setup.stream("", "warm");
    contract::run_all(&|| contract_fixture(stream_runner(&config))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_warm_satisfies_the_contract() {
    let setup = Setup::new();
    let config = setup.rpc("", "warm");
    contract::run_all(&|| contract_fixture(rpc_runner(&config))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_cold_satisfies_the_contract() {
    let setup = Setup::new();
    let config = setup.rpc("", "cold");
    contract::run_all(&|| contract_fixture(rpc_runner(&config))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_translates_the_neutral_config() {
    let setup = Setup::new();
    let runner = stream_runner(&setup.stream("", "cold"));
    let handle = runner
        .start(SessionSpec::new("args", "chat"))
        .await
        .expect("start");
    turn(runner.as_ref(), &handle.id, "first").await;
    turn(runner.as_ref(), &handle.id, "second").await;
    let log = setup.log_text();
    let spawns: Vec<&str> = log
        .lines()
        .filter(|line| line.starts_with("spawn "))
        .collect();
    assert_eq!(spawns.len(), 2, "{log}");
    let id = handle.id.as_str();
    assert!(
        spawns[0].contains(&format!("--new-session {id}")),
        "{}",
        spawns[0]
    );
    assert!(
        spawns[1].contains(&format!("--resume-session {id}")),
        "{}",
        spawns[1]
    );
    assert!(
        spawns[0].contains("--allow mcp__home__*,mcp__infra__status"),
        "{}",
        spawns[0]
    );
    assert!(
        spawns[0].contains("--deny shell,edit,mcp__infra__restart*"),
        "{}",
        spawns[0]
    );
    assert!(spawns[0].contains("--deny-unlisted"));
    assert!(
        spawns[0].contains("--builtin  --allow"),
        "empty built-in set is still passed: {}",
        spawns[0]
    );
    assert!(setup.root.join("state/agent").is_dir());
    assert!(setup.root.join("state/home").is_dir());
    assert!(spawns[0].contains("--model test-model"));
    assert!(!spawns[0].contains("--stream-input"));

    let state = setup.root.join("state");
    let mcp: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("mcp/chat.json")).expect("mcp"))
            .expect("json");
    assert_eq!(
        mcp["mcpServers"]["home"]["headers"]["Authorization"],
        "Bearer ${HOME_MCP_TOKEN}"
    );
    assert_eq!(
        mcp["mcpServers"]["infra"]["url"],
        "http://infra.example.invalid/mcp"
    );
    let voice: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("mcp/voice.json")).expect("mcp"))
            .expect("json");
    assert!(voice["mcpServers"].get("infra").is_none());
    let prompt = std::fs::read_to_string(state.join("prompts/voice.md")).expect("prompt");
    assert_eq!(
        prompt,
        "You are a test persona.\n\nKeep answers under two sentences for voice.\n"
    );
    assert!(state.join("agent/skills/report/SKILL.md").exists());
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_warm_reuses_one_process_and_reaps_it_when_idle() {
    let setup = Setup::new();
    let runner = stream_runner(&setup.stream("    idle_timeout_ms: 300", "warm"));
    let handle = runner
        .start(SessionSpec::new("warm", "chat"))
        .await
        .expect("start");
    turn(runner.as_ref(), &handle.id, "one").await;
    let events = turn(runner.as_ref(), &handle.id, "two").await;
    assert!(
        matches!(events.last(), Some(Event::Completed { text, .. }) if text == "resumed: ok"),
        "{events:?}"
    );
    assert_eq!(
        setup
            .log_text()
            .lines()
            .filter(|line| line.starts_with("spawn "))
            .count(),
        1
    );
    assert!(setup.log_text().contains("--stream-input"));
    assert_eq!(runner.warm_processes().await, 1);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(runner.warm_processes().await, 0);
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_reports_tools_denials_and_failures() {
    let setup = Setup::new();
    let runner = stream_runner(&setup.stream("    turn_timeout_ms: 700", "cold"));
    let events = one_turn(runner.as_ref(), "tools", "chat", "use a tool").await;
    assert!(events.contains(&Event::ToolStarted {
        id: "t1".into(),
        name: "mcp__home__state".into()
    }));
    assert!(events.contains(&Event::ToolCompleted {
        id: "t1".into(),
        name: "mcp__home__state".into(),
        ok: true
    }));

    let events = one_turn(runner.as_ref(), "deny", "chat", "run a forbidden command").await;
    assert!(
        events.contains(&Event::ToolDenied {
            name: "shell".into()
        }),
        "{events:?}"
    );
    assert!(matches!(events.last(), Some(Event::Completed { .. })));

    let cases = [
        ("ratelimit", FailureKind::RateLimited),
        ("crash", FailureKind::Crash),
        ("expired", FailureKind::Auth),
        ("hold", FailureKind::Timeout),
    ];
    for (prompt, expected) in cases {
        let events = one_turn(runner.as_ref(), prompt, "chat", prompt).await;
        assert!(
            matches!(events.last(), Some(Event::Failed { kind, .. }) if *kind == expected),
            "{prompt}: {events:?}"
        );
    }
    let events = one_turn(runner.as_ref(), "crash-tail", "chat", "crash").await;
    assert!(
        matches!(events.last(), Some(Event::Failed { message, .. }) if message.contains("fake agent crashed"))
    );
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_sends_quoted_alert_context() {
    let setup = Setup::new();
    let runner = stream_runner(&setup.stream("", "cold"));
    let handle = runner
        .start(SessionSpec::new("quote", "chat"))
        .await
        .expect("start");
    let input = TurnInput {
        text: "why?".into(),
        quoted: Some(agent_host::QuotedMessage {
            author: Some("alerts".into()),
            text: "FIRING use a tool".into(),
        }),
        channel: None,
    };
    let stream = runner.turn(handle.id.clone(), input).await.expect("turn");
    let events = stream.collect().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::ToolStarted { .. })),
        "{events:?}"
    );
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_translates_config_and_declines_unlisted_tools() {
    let setup = Setup::new();
    let runner = rpc_runner(&setup.rpc("", "warm"));
    let events = one_turn(runner.as_ref(), "approval", "chat", "needs approval").await;
    assert!(
        events.contains(&Event::ToolDenied {
            name: "shell".into()
        }),
        "{events:?}"
    );
    assert!(
        matches!(events.last(), Some(Event::Completed { text, .. }) if text == "new: declined"),
        "{events:?}"
    );
    let log = setup.log_text();
    let spawn = log
        .lines()
        .find(|line| line.starts_with("spawn "))
        .expect("spawn");
    assert!(spawn.contains("serve-rpc"));
    assert!(
        spawn.contains("--tool-server home=http://home.example.invalid/mcp"),
        "{spawn}"
    );
    assert!(
        spawn.contains("--tool-server-token-env home=HOME_MCP_TOKEN"),
        "{spawn}"
    );
    assert!(!spawn.contains("--tool-server-token-env infra"), "{spawn}");
    assert!(
        spawn.contains("--tool-server-tools infra=[\"status\"]"),
        "{spawn}"
    );
    assert!(!spawn.contains("--tool-server-tools home="), "{spawn}");
    let start = log
        .lines()
        .find(|line| line.contains("thread/start"))
        .expect("thread/start");
    let start: serde_json::Value = serde_json::from_str(start).expect("json");
    assert_eq!(start["params"]["model"], "test-model");
    assert_eq!(start["params"]["approvals"], "on-request");
    assert!(
        start["params"]["instructions"]
            .as_str()
            .expect("instructions")
            .contains("test persona")
    );

    let events = one_turn(runner.as_ref(), "failing", "chat", "failing").await;
    assert!(
        matches!(
            events.last(),
            Some(Event::Failed {
                kind: FailureKind::RateLimited,
                ..
            })
        ),
        "{events:?}"
    );
    let events = one_turn(runner.as_ref(), "crash", "chat", "crash").await;
    assert!(
        matches!(
            events.last(),
            Some(Event::Failed {
                kind: FailureKind::Crash,
                ..
            })
        ),
        "{events:?}"
    );
    runner.shutdown().await;
}

async fn tool_server(tools: &'static [&'static str]) -> String {
    switched_tool_server(tools, Arc::new(AtomicBool::new(true))).await
}

async fn switched_tool_server(tools: &'static [&'static str], up: Arc<AtomicBool>) -> String {
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    let handler = move |headers: HeaderMap, body: String| {
        let up = Arc::clone(&up);
        async move {
            if !up.load(Ordering::SeqCst) {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let request: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let session_kept = request["method"] == "initialize"
                || headers
                    .get("mcp-session-id")
                    .and_then(|value| value.to_str().ok())
                    == Some("s1");
            if !session_kept {
                return StatusCode::BAD_REQUEST.into_response();
            }
            let id = request["id"].clone();
            let result = match request["method"].as_str() {
                Some("initialize") => {
                    serde_json::json!({"protocolVersion": "2025-06-18", "capabilities": {}})
                }
                Some("tools/list") => serde_json::json!({
                    "tools": tools.iter().map(|name| serde_json::json!({
                        "name": name,
                        "inputSchema": { "type": "object", "properties": { "area": { "type": "string" } } },
                    })).collect::<Vec<_>>()
                }),
                _ => return StatusCode::ACCEPTED.into_response(),
            };
            let reply = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
            (
                [
                    ("mcp-session-id", "s1"),
                    ("content-type", "text/event-stream"),
                ],
                format!("event: message\ndata: {reply}\n\n"),
            )
                .into_response()
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        let app = axum::Router::new().route("/mcp", axum::routing::post(handler));
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}/mcp")
}

fn spawned_tools(setup: &Setup) -> String {
    setup
        .log_text()
        .lines()
        .find(|line| line.starts_with("spawn "))
        .expect("spawn")
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_expands_partial_patterns_from_the_server_tool_list() {
    let url = tool_server(&["GetLiveContext", "HassTurnOn", "StationAlarmSet"]).await;
    let setup = Setup::new();
    let mut config = setup.rpc("", "warm");
    let home = config.mcp_servers.get_mut("home").expect("home");
    home.url = url;
    home.token_env = None;
    config
        .channels
        .get_mut("voice")
        .expect("voice")
        .deny_tools
        .push("mcp__home__Station*".into());
    let runner = rpc_runner(&config);
    one_turn(runner.as_ref(), "discover", "voice", "hello").await;
    let spawn = spawned_tools(&setup);
    assert!(
        spawn.contains("--tool-server-tools home=[\"GetLiveContext\",\"HassTurnOn\"]"),
        "{spawn}"
    );
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_closes_a_server_whose_tool_list_is_unavailable() {
    let setup = Setup::new();
    let mut config = setup.rpc("", "warm");
    config.mcp_servers.get_mut("home").expect("home").url = "http://127.0.0.1:9/mcp".into();
    config
        .channels
        .get_mut("voice")
        .expect("voice")
        .deny_tools
        .push("mcp__home__Station*".into());
    let runner = rpc_runner(&config);
    one_turn(runner.as_ref(), "closed", "voice", "hello").await;
    let spawn = spawned_tools(&setup);
    assert!(spawn.contains("--tool-server-tools home=[]"), "{spawn}");
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_records_the_native_thread_for_resume() {
    let setup = Setup::new();
    let runner = rpc_runner(&setup.rpc("", "cold"));
    let handle = runner
        .start(SessionSpec::new("native", "chat"))
        .await
        .expect("start");
    turn(runner.as_ref(), &handle.id, "first").await;
    let stored = runner.session(&handle.id).expect("session");
    let thread = stored.native_id.clone().expect("native thread id");
    turn(runner.as_ref(), &handle.id, "second").await;
    let resume = setup
        .log_text()
        .lines()
        .find(|line| line.contains("thread/resume"))
        .map(str::to_owned)
        .expect("resume");
    assert!(resume.contains(&thread), "{resume}");
    runner.shutdown().await;
}

#[test]
fn example_configs_are_valid() {
    let examples = [
        ("EXAMPLE_CONFIG", "config.example.yaml", "work", "telegram"),
        (
            "HOME_EXAMPLE_CONFIG",
            "config.home.example.yaml",
            "home",
            "voice",
        ),
        (
            "WORK_INSTANCE_CONFIG",
            "../../projects/home/kubernetes/agent-host/work/instance/agent.yaml",
            "work",
            "telegram",
        ),
        (
            "PERSONAL_INSTANCE_CONFIG",
            "../../projects/home/kubernetes/agent-host/personal/instance/agent.yaml",
            "personal",
            "voice",
        ),
    ];
    for (variable, name, instance, channel) in examples {
        let path = std::env::var(variable)
            .map_or_else(|_| testdata().join("../../..").join(name), PathBuf::from);
        let mut config = InstanceConfig::load(Path::new(&path)).expect("example config");
        assert_eq!(config.instance, instance);
        assert!(config.channels.contains_key(channel), "{name}");
        if config.bb.is_some() {
            agent_host::bb_tools::register(&mut config, "token");
            config.validate().expect("instance with built-in bb tools");
            assert!(config.mcp_servers["bb"].builtin, "{name}");
        }
        if config.tracks.is_some() {
            agent_host::tracks::register(&mut config, "token");
            config
                .validate()
                .expect("instance with built-in track tools");
            assert!(
                config
                    .channels
                    .contains_key(agent_host::tracks::REPLY_CHANNEL)
            );
        }
        if variable == "WORK_INSTANCE_CONFIG" {
            assert!(config.tracks.is_some());
            assert!(config.chat.speaker.is_some());
            let sessions = agent_host::conversations::system_sessions(&config);
            assert!(sessions.contains(&agent_host::tracks::SESSION.to_owned()));
            assert!(sessions.contains(&agent_host::conversations::SPEAKER_SESSION.to_owned()));
        }
        if variable == "PERSONAL_INSTANCE_CONFIG" {
            assert!(config.chat.speaker.is_some());
            let sessions = agent_host::conversations::system_sessions(&config);
            for kept in [
                agent_host::conversations::SPEAKER_SESSION,
                agent_host::conversations::ALERTS_SESSION,
                "watch-digest",
            ] {
                assert!(sessions.contains(&kept.to_owned()), "{kept}: {sessions:?}");
            }
        }
        if variable == "PERSONAL_INSTANCE_CONFIG" {
            assert_eq!(config.bb_profile.as_deref(), Some("personal"));
            let voice = &config.channels["voice"];
            assert!(voice.toolsets.iter().any(|name| name == "bb-threads"));
            let deny = config
                .process()
                .map(|process| process.default_deny_tools.clone())
                .unwrap_or_default();
            let policies = agent_host::policy::resolve(&config, &deny).expect("policies");
            let voice_policy = &policies["voice"];
            assert!(voice_policy.allows("mcp__bb__bb_thread_start"));
            for card_tool in [
                "mcp__infra__bb_prepare_spawn",
                "mcp__infra__bb_confirm",
                "mcp__infra__bb_cancel",
            ] {
                assert!(!voice_policy.allows(card_tool), "voice: {card_tool}");
                for channel in ["app", "telegram"] {
                    assert!(
                        policies[channel].allows(card_tool),
                        "{channel}: {card_tool}"
                    );
                }
            }
            assert_eq!(voice.skills.as_deref(), Some(&[][..]));
            assert!(config.skills.inline);
            assert!(config.tool_hints.is_some());
            assert!(config.missing_skills().is_empty());
            config.skills.enabled.push("absent".to_owned());
            assert_eq!(config.missing_skills(), ["absent"]);
            let digest = config
                .watches
                .iter()
                .find(|watch| watch.id == "digest")
                .expect("daily digest watch");
            assert_eq!(digest.session_title, "Дайджест");
            assert_eq!(digest.timezone.as_deref(), Some("Asia/Almaty"));
            assert!(digest.connectors.is_empty());
            assert_eq!(
                config.channels["watch-digest"].mcp_servers.as_deref(),
                Some(&[][..])
            );
        }
        if agent_host::watch::mcp::enabled(&config) {
            agent_host::watch::mcp::register(&mut config, "token");
            config
                .validate()
                .expect("instance with built-in watch tools");
            let deny = config
                .process()
                .map(|process| process.default_deny_tools.clone())
                .unwrap_or_default();
            let policies = agent_host::policy::resolve(&config, &deny).expect("policies");
            for (channel, policy) in &policies {
                assert!(
                    policy
                        .mcp_servers
                        .iter()
                        .any(|server| server == agent_host::watch::mcp::SERVER),
                    "{name}: channel {channel} lacks the built-in watch tools"
                );
            }
        }
        if config.tracks.is_some() {
            let deny = config
                .process()
                .map(|process| process.default_deny_tools.clone())
                .unwrap_or_default();
            let policies = agent_host::policy::resolve(&config, &deny).expect("policies");
            for (channel, policy) in &policies {
                assert!(
                    policy
                        .mcp_servers
                        .iter()
                        .any(|server| server == agent_host::tracks::SERVER),
                    "{name}: channel {channel} lacks the built-in track tools"
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn login_runs_the_cli_sign_in_with_the_turn_environment() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let setup = Setup::new();
    let config = setup.stream("", "cold");
    let state = agent_host::login::LoginState::new(&config);
    assert_eq!(state.status(), agent_host::login::LoginStatus::Required);
    let mut command = agent_host::login::command(&config).expect("login command");
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn login");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"pasted-code\n").await.unwrap();
    drop(stdin);
    let mut output = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .await
        .unwrap();
    assert!(child.wait().await.unwrap().success());
    assert!(
        output.contains("https://login.example.invalid/authorize"),
        "{output}"
    );
    let credentials = setup.root.join("state/agent/credentials.json");
    assert!(
        std::fs::read_to_string(credentials)
            .unwrap()
            .contains("pasted-code")
    );
    assert_eq!(state.status(), agent_host::login::LoginStatus::Ok);
    let runner = stream_runner(&config);
    let handle = runner
        .start(SessionSpec::new("after-login", "chat"))
        .await
        .expect("start");
    let events = turn(runner.as_ref(), &handle.id, "hello").await;
    assert!(matches!(events.last(), Some(Event::Completed { .. })));
    runner.shutdown().await;
}

#[tokio::test]
async fn cli_stream_runs_headless_slash_commands_within_the_channel_policy() {
    let setup = Setup::new();
    let config = setup.stream("", "cold");
    let runner = stream_runner(&config);
    let names: Vec<String> = runner
        .commands("chat")
        .into_iter()
        .map(|command| command.name)
        .collect();
    assert_eq!(names, ["compact", "context", "usage"]);
    let handle = runner.start(SessionSpec::new("c1", "chat")).await.unwrap();
    let usage = runner
        .command(handle.id.clone(), "usage".into(), String::new())
        .await
        .unwrap();
    assert_eq!(usage, "Current session: 43% used");
    let compact = runner
        .command(handle.id.clone(), "compact".into(), String::new())
        .await
        .unwrap();
    assert_eq!(compact, "/compact: выполнено");
    assert!(
        runner
            .command(handle.id, "login".into(), String::new())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn cli_rpc_commands_use_app_server_methods() {
    let setup = Setup::new();
    let config = setup.rpc("", "warm");
    let runner = rpc_runner(&config);
    let handle = runner.start(SessionSpec::new("c1", "chat")).await.unwrap();
    let id = handle.id.clone();
    let compacted = runner
        .command(id.clone(), "compact".into(), String::new())
        .await
        .unwrap();
    assert_eq!(compacted, "Контекст сжат.");
    assert!(setup.log_text().contains("thread/compact/start"));
    let models = runner
        .command(id.clone(), "model".into(), String::new())
        .await
        .unwrap();
    assert!(models.contains("fast-model (Fast)") && !models.contains("hidden-model"));
    let switched = runner
        .command(id.clone(), "model".into(), "deep-model".into())
        .await
        .unwrap();
    assert_eq!(switched, "Модель переключена: deep-model");
    assert!(
        runner
            .command(id.clone(), "model".into(), "missing".into())
            .await
            .is_err()
    );
    let status = runner
        .command(id.clone(), "status".into(), String::new())
        .await
        .unwrap();
    assert!(status.starts_with("Модель: deep-model"));
    assert!(status.contains("Лимит за 5 ч: 12%") && status.contains("Лимит за 7 дн: 40%"));
    turn(runner.as_ref(), &id, "hello").await;
    let last_turn = setup
        .log_text()
        .lines()
        .rev()
        .find(|line| line.contains("turn/start"))
        .unwrap()
        .to_owned();
    assert!(last_turn.contains("\"model\":\"deep-model\""));
}

#[test]
fn channel_policy_limits_runner_commands() {
    let setup = Setup::new();
    let mut config = setup.rpc("", "warm");
    let chat = config.channels.get_mut("chat").unwrap();
    chat.allow_commands = Some(vec!["compact".into(), "status".into()]);
    chat.deny_commands = vec!["status".into()];
    let runner = rpc_runner(&config);
    let names: Vec<String> = runner
        .commands("chat")
        .into_iter()
        .map(|command| command.name)
        .collect();
    assert_eq!(names, ["compact"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn watches_run_on_the_rpc_runner_with_the_watch_model() {
    let setup = Setup::new();
    let config = setup.rpc(
        "api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  completions_channel: voice
  sessions_channel: chat
watches:
  - id: digest
    schedule: \"0 9 * * *\"
    timezone: Asia/Almaty
    session_title: Digest
    prompt: digest-report of the day
    model: deep-model
    future_field: ignored
",
        "cold",
    );
    assert!(
        config
            .ignored_fields
            .contains(&"watches.0.future_field".to_owned()),
        "{:?}",
        config.ignored_fields
    );
    assert_eq!(config.watches[0].poll_channel(), "watch-digest.poll");
    let config = Arc::new(config);
    let runner: Arc<dyn Runner> = rpc_runner(&config);
    let host = Arc::new(agent_host::host::Host::new(
        Arc::clone(&config),
        runner,
        Arc::new(agent_host::store::Store::in_memory().expect("store")),
    ));
    let chat = agent_host::conversations::start(
        &host,
        Arc::new(home_chat::store::Store::in_memory().expect("chat store")),
        None,
    )
    .expect("chat");
    let watches = agent_host::watch::Watches::start(
        Arc::clone(&host),
        Arc::clone(&chat),
        agent_host::watch::system_clock(),
    )
    .expect("watches");
    let outcome = watches.run_now("digest").await.expect("run");
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.delivered, 1);
    let posted = chat.recent("watch-digest", 5).expect("session");
    assert!(
        posted
            .iter()
            .any(|message| message.text.starts_with("**IT digest**"))
    );
    let log = setup.log_text();
    let start = log
        .lines()
        .find(|line| line.contains("thread/start"))
        .expect("thread started");
    assert!(start.contains("deep-model"), "{start}");
}

async fn restarted_turn(
    setup: &Setup,
    config: &InstanceConfig,
    handle: Option<agent_host::SessionHandle>,
) -> agent_host::SessionHandle {
    let runner = rpc_runner(config);
    let handle = match handle {
        Some(handle) => runner.resume(handle).await.expect("resume"),
        None => runner
            .start(SessionSpec::new("prompt", "chat"))
            .await
            .expect("start"),
    };
    let events = turn(runner.as_ref(), &handle.id, "hello").await;
    assert!(
        matches!(events.last(), Some(Event::Completed { .. })),
        "{events:?} {}",
        setup.log_text()
    );
    let stored = runner.session(&handle.id).expect("session");
    runner.shutdown().await;
    stored
}

fn injections(setup: &Setup) -> Vec<serde_json::Value> {
    setup
        .log_text()
        .lines()
        .filter(|line| line.contains("thread/inject_items"))
        .map(|line| serde_json::from_str(line).expect("json"))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_prompt_reaches_a_resumed_rpc_thread_once() {
    let setup = Setup::new();
    let config = setup.rpc("", "cold");
    let first = restarted_turn(&setup, &config, None).await;
    let same = restarted_turn(&setup, &config, Some(first.clone())).await;
    assert_eq!(first, same);
    assert!(injections(&setup).is_empty());

    std::fs::write(setup.root.join("prompts/chat.md"), "Fresh rules.").expect("prompt");
    let updated = restarted_turn(&setup, &config, Some(same)).await;
    assert_ne!(first.prompt, updated.prompt);
    assert_eq!(first.native_id, updated.native_id);
    let sent = injections(&setup);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["params"]["threadId"],
        first.native_id.as_deref().expect("thread")
    );
    let item = &sent[0]["params"]["items"][0];
    assert_eq!(item["role"], "developer");
    assert!(
        item["content"][0]["text"].as_str().is_some_and(|text| text
            .contains("replace every earlier")
            && text.contains("Fresh rules.")),
        "{item}"
    );
    restarted_turn(&setup, &config, Some(updated)).await;
    assert_eq!(injections(&setup).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_from_an_older_release_is_updated_and_a_refusal_is_retried() {
    let setup = Setup::new();
    let config = setup.rpc("      FAKE_REFUSE_INJECT: \"1\"", "cold");
    let mut old = restarted_turn(&setup, &config, None).await;
    old.prompt = None;
    let text = serde_json::to_string(&old).expect("json");
    assert!(!text.contains("prompt"), "{text}");
    let old = serde_json::from_str(&text).expect("handle without a fingerprint");
    let refused = restarted_turn(&setup, &config, Some(old)).await;
    assert_eq!(refused.prompt, None);
    let accepting = setup.rpc("", "cold");
    let updated = restarted_turn(&setup, &accepting, Some(refused)).await;
    assert!(updated.prompt.is_some());
    assert_eq!(injections(&setup).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_hints_follow_the_policy_and_never_change_the_fingerprint() {
    let url = tool_server(&["GetLiveContext", "HassTurnOn", "StationAlarmSet"]).await;
    let setup = Setup::new();
    let mut config = setup.rpc("", "cold");
    config.tool_hints = Some(
        serde_saphyr::from_str(
            "intro: Call directly.\ncall: \"tools.mcp__{server}__{tool}({args})\"\n",
        )
        .expect("hints"),
    );
    config.channels.get_mut("chat").expect("chat").deny_tools =
        vec!["mcp__home__StationAlarm*".into()];
    let down = config.clone();
    let home = config.mcp_servers.get_mut("home").expect("home");
    home.url = url;
    home.token_env = None;
    let first = restarted_turn(&setup, &config, None).await;
    let log = setup.log_text();
    let start = log
        .lines()
        .find(|line| line.contains("thread/start"))
        .expect("start");
    let start: serde_json::Value = serde_json::from_str(start).expect("json");
    let prompt = start["params"]["instructions"].as_str().expect("prompt");
    assert!(
        prompt.ends_with(
            "Call directly.\ntools.mcp__home__GetLiveContext({area?: string})\ntools.mcp__home__HassTurnOn({area?: string})\n"
        ),
        "{prompt}"
    );
    let later = restarted_turn(&setup, &down, Some(first.clone())).await;
    assert_eq!(first.prompt, later.prompt);
    assert!(injections(&setup).is_empty());
}

#[test]
fn inline_skills_land_in_the_prompt_and_the_link_points_at_an_empty_directory() {
    let setup = Setup::new();
    let mut config = setup.stream("", "cold");
    config.skills.inline = true;
    config.channels.get_mut("voice").expect("voice").skills = Some(Vec::new());
    let _runner = stream_runner(&config);
    let skill = std::fs::read_to_string(setup.root.join("skills/report/SKILL.md")).expect("skill");
    let body = skill.rsplit("---\n").next().expect("body").trim();
    let prompt = |channel: &str| {
        std::fs::read_to_string(setup.root.join(format!("state/prompts/{channel}.md")))
            .expect("prompt")
    };
    assert!(prompt("chat").contains("# Skill report: "));
    assert!(prompt("chat").contains(body));
    assert!(!prompt("chat").contains("name: report"));
    assert!(!prompt("voice").contains(body));
    let link = std::fs::canonicalize(setup.root.join("state/agent/skills")).expect("link");
    assert_eq!(std::fs::read_dir(link).expect("dir").count(), 0);
    let _again = stream_runner(&config);
}

fn partial_home(setup: &Setup, url: String) -> InstanceConfig {
    let mut config = setup.rpc("", "warm");
    let home = config.mcp_servers.get_mut("home").expect("home");
    home.url = url;
    home.token_env = None;
    config
        .channels
        .get_mut("voice")
        .expect("voice")
        .deny_tools
        .push("mcp__home__Station*".into());
    config
}

fn completed(events: &[Event], expected: &str) {
    assert!(
        matches!(events.last(), Some(Event::Completed { text, .. }) if text == expected),
        "{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_reopens_a_process_started_without_a_tool_list() {
    let up = Arc::new(AtomicBool::new(false));
    let url = switched_tool_server(&["GetLiveContext"], Arc::clone(&up)).await;
    let setup = Setup::new();
    let runner = rpc_runner(&partial_home(&setup, url));
    let handle = runner
        .start(SessionSpec::new("recovering", "voice"))
        .await
        .expect("start");
    completed(&turn(runner.as_ref(), &handle.id, "one").await, "new: ok");
    up.store(true, Ordering::SeqCst);
    completed(
        &turn(runner.as_ref(), &handle.id, "two").await,
        "resumed: ok",
    );
    turn(runner.as_ref(), &handle.id, "three").await;
    let log = setup.log_text();
    let spawns: Vec<&str> = log
        .lines()
        .filter(|line| line.starts_with("spawn "))
        .collect();
    assert_eq!(spawns.len(), 2, "{log}");
    assert!(spawns[0].contains("--tool-server-tools home=[]"), "{log}");
    assert!(
        spawns[1].contains("--tool-server-tools home=[\"GetLiveContext\"]"),
        "{log}"
    );
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tool_catalog_keeps_the_last_known_list_while_a_server_is_down() {
    let up = Arc::new(AtomicBool::new(true));
    let url = switched_tool_server(&["GetLiveContext"], Arc::clone(&up)).await;
    let setup = Setup::new();
    let config = partial_home(&setup, url);
    let secrets = config.process().expect("process").secret_env.clone();
    let catalog = ToolCatalog::new(Duration::ZERO).expect("catalog");
    let server = &config.mcp_servers["home"];
    let first = catalog.tools("home", server, &secrets).await.expect("list");
    up.store(false, Ordering::SeqCst);
    let second = catalog.tools("home", server, &secrets).await.expect("list");
    assert_eq!(first, ["GetLiveContext"]);
    assert_eq!(second, ["GetLiveContext"]);
    assert!(catalog.tools("other", server, &secrets).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_replaces_a_warm_process_that_died_while_idle() {
    let setup = Setup::new();
    let runner = rpc_runner(&setup.rpc("", "warm"));
    let handle = runner
        .start(SessionSpec::new("died", "chat"))
        .await
        .expect("start");
    turn(runner.as_ref(), &handle.id, "one").await;
    let native = runner
        .session(&handle.id)
        .and_then(|session| session.native_id)
        .expect("native id");
    let pid = native.strip_prefix("thread-").expect("pid");
    let killed = std::process::Command::new("kill")
        .args(["-9", pid])
        .status()
        .expect("kill runs");
    assert!(killed.success());
    tokio::time::sleep(Duration::from_millis(200)).await;
    completed(
        &turn(runner.as_ref(), &handle.id, "two").await,
        "resumed: ok",
    );
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_interrupts_a_turn_cancelled_before_it_was_acknowledged() {
    let setup = Setup::new();
    let runner = rpc_runner(&setup.rpc("", "warm"));
    let handle = runner
        .start(SessionSpec::new("late", "chat"))
        .await
        .expect("start");
    let stream = runner
        .turn(handle.id.clone(), TurnInput::text("late"))
        .await
        .expect("turn");
    for _ in 0..200 {
        if setup.log_text().contains("turn/start") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    runner.cancel(handle.id.clone()).await.expect("cancel");
    let events = tokio::time::timeout(Duration::from_secs(20), stream.collect())
        .await
        .expect("turn ends");
    assert!(
        matches!(
            events.last(),
            Some(Event::Failed {
                kind: FailureKind::Cancelled,
                ..
            })
        ),
        "{events:?}"
    );
    let interrupt = setup
        .log_text()
        .lines()
        .find(|line| line.contains("turn/interrupt"))
        .map(str::to_owned)
        .expect("interrupt");
    assert!(interrupt.contains("\"turnId\":\"turn-1\""), "{interrupt}");
    completed(
        &turn(runner.as_ref(), &handle.id, "next").await,
        "resumed: ok",
    );
    runner.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_records_the_context_of_the_last_step() {
    let setup = Setup::new();
    let runner = stream_runner(&setup.stream("", "cold"));
    let events = one_turn(runner.as_ref(), "steps", "chat", "steps").await;
    let Some(Event::Completed {
        usage: Some(usage), ..
    }) = events.last()
    else {
        panic!("{events:?}")
    };
    assert_eq!(usage.context_tokens(), 31_020);
    assert_eq!(usage.cache_read_tokens, 61_000);
    runner.shutdown().await;
}
