use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_host::InstanceConfig;
use agent_host::login::{FlowOutput, LoginFlow, LoginState, LoginStatus};

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata")
}

fn script(variable: &str, name: &str) -> PathBuf {
    let path = std::env::var(variable).map_or_else(|_| testdata().join(name), PathBuf::from);
    std::fs::canonicalize(path).expect("fake cli exists")
}

fn instance_dir() -> PathBuf {
    let dir =
        std::env::var("INSTANCE_DIR").map_or_else(|_| testdata().join("instance"), PathBuf::from);
    std::fs::canonicalize(dir).expect("instance fixture exists")
}

fn stream_config(state: &Path, program: &Path) -> InstanceConfig {
    let text = format!(
        "
instance: work
state_dir: {state}
cli:
  args: [[\"--strict-mcp\", \"--mcp-config\", \"{{mcp_config}}\"], [\"--model\", \"{{model}}\"], [\"--instance\", \"{{instance}}\"], [\"--allow\", \"{{allowed_tools}}\"], [\"--disallow\", \"{{denied_tools}}\"], [\"--system-file\", \"{{system_prompt_file}}\"]]
mcp_env_dir: {state}/mcp-env
persona_file: persona.md
mcp_servers:
  home:
    url: http://127.0.0.1:9/mcp
    token_env: HOME_TOKEN
toolsets:
  house: [\"mcp__home__*\"]
channels:
  app:
    toolsets: [house]
  voice: {{}}
api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  completions_channel: voice
  sessions_channel: app
runner:
  kind: cli-stream
  args:
    base: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"], [\"--mcp-config\", \"{{mcp_config}}\"]]
  guarantees:
    config_dir_env: CLI_CONFIG
    arg_groups: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]
  login:
    args: [[\"login\"]]
    credentials_file: {state}/cli/creds.json
  process:
    program: {program}
    default_deny_tools: [shell]
    env_passthrough: [HOME_TOKEN]
    env:
      HOME: {state}/home
      CLI_CONFIG: {state}/cli
      HTTPS_PROXY: http://127.0.0.1:3128
",
        state = state.display(),
        program = program.display(),
    );
    InstanceConfig::parse(&text, &instance_dir()).unwrap()
}

#[tokio::test]
async fn cli_runs_the_agent_with_the_turn_environment_and_channel_mcp_config() {
    let dir = tempfile::tempdir().unwrap();
    let state = std::fs::canonicalize(dir.path()).unwrap();
    let mut config = stream_config(
        &state,
        &script("FAKE_INTERACTIVE_CLI", "fake-interactive-cli.sh"),
    );
    std::fs::create_dir_all(state.join("mcp-env")).unwrap();
    std::fs::write(state.join("mcp-env/TRACKER_TOKEN"), "tracker-secret").unwrap();
    assert!(
        agent_host::base::load_secrets(&mut config)
            .unwrap()
            .is_empty()
    );
    let output = agent_host::cli::command(&config, None, Some("screen-256color"))
        .await
        .unwrap()
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let mcp_config = state.join("mcp/cli-app.json");
    assert!(lines.contains(&format!("cwd={}", state.display()).as_str()));
    let args: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("arg="))
        .collect();
    assert_eq!(
        args,
        [
            "--strict-mcp",
            "--mcp-config",
            mcp_config.to_str().unwrap(),
            "--instance",
            "work",
            "--allow",
            "mcp__home__*",
            "--disallow",
            "shell",
            "--system-file",
            state.join("prompts/app.md").to_str().unwrap()
        ]
    );
    for expected in [
        format!("env:HOME={}/home", state.display()),
        format!("env:CLI_CONFIG={}/cli", state.display()),
        "env:HTTPS_PROXY=http://127.0.0.1:3128".to_owned(),
        "env:TERM=screen-256color".to_owned(),
        "env:TRACKER_TOKEN=tracker-secret".to_owned(),
    ] {
        assert!(lines.contains(&expected.as_str()), "{expected} in {text}");
    }
    assert!(!lines.iter().any(|line| line.starts_with("env:HOME_TOKEN=")));
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&mcp_config).unwrap()).unwrap();
    assert_eq!(
        written["mcpServers"]["home"]["url"],
        "http://127.0.0.1:9/mcp"
    );
    assert_eq!(
        written["mcpServers"]["home"]["headers"]["Authorization"],
        "Bearer ${HOME_TOKEN}"
    );
    let login = agent_host::process::login_command(config.process().unwrap(), &[], &state);
    assert!(
        login
            .as_std()
            .get_envs()
            .all(|(name, _)| name != "TRACKER_TOKEN")
    );
}

#[tokio::test]
async fn cli_rejects_an_unknown_channel_and_bypass_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let state = std::fs::canonicalize(dir.path()).unwrap();
    let config = stream_config(
        &state,
        &script("FAKE_INTERACTIVE_CLI", "fake-interactive-cli.sh"),
    );
    assert!(
        agent_host::cli::command(&config, Some("nope"), None)
            .await
            .is_err()
    );
    let program = script("FAKE_INTERACTIVE_CLI", "fake-interactive-cli.sh");
    let bypass = format!(
        "instance: work\nstate_dir: {state}\npersona_file: persona.md\ncli:\n  args: [[\"--dangerously-skip-permissions\"]]\nchannels:\n  app: {{}}\nrunner:\n  kind: cli-stream\n  args:\n    base: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]\n  guarantees:\n    config_dir_env: CLI_CONFIG\n    arg_groups: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]\n  process:\n    program: {program}\n    env:\n      HOME: {state}/home\n      CLI_CONFIG: {state}/cli\n",
        state = state.display(),
        program = program.display(),
    );
    assert!(InstanceConfig::parse(&bypass, &instance_dir()).is_err());
    let unknown = bypass.replace("--dangerously-skip-permissions", "{denied_tool}");
    let error = InstanceConfig::parse(&unknown, &instance_dir()).unwrap_err();
    assert!(
        error.to_string().contains("unknown variable {denied_tool}"),
        "{error}"
    );
}

async fn collect_until_prompt(
    outputs: &mut tokio::sync::mpsc::UnboundedReceiver<FlowOutput>,
) -> String {
    let mut seen = String::new();
    while !seen.contains("Paste code here") {
        match tokio::time::timeout(Duration::from_secs(10), outputs.recv()).await {
            Ok(Some(FlowOutput::Text(text))) => seen.push_str(&text),
            other => panic!("unexpected {other:?} after {seen:?}"),
        }
    }
    seen
}

async fn finished(outputs: &mut tokio::sync::mpsc::UnboundedReceiver<FlowOutput>) -> bool {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), outputs.recv()).await {
            Ok(Some(FlowOutput::Finished(success))) => return success,
            Ok(Some(FlowOutput::Text(_))) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[tokio::test]
async fn login_flow_relays_the_link_and_takes_the_code_from_the_owner() {
    let dir = tempfile::tempdir().unwrap();
    let state = std::fs::canonicalize(dir.path()).unwrap();
    let config = stream_config(&state, &script("FAKE_LOGIN_CLI", "fake-login-cli.sh"));
    let login = LoginState::new(&config);
    assert_eq!(login.status(), LoginStatus::Required);
    let groups = config.login().unwrap().args.clone();
    let (flow, mut outputs) = LoginFlow::spawn(&config, &groups, Duration::from_secs(30)).unwrap();
    let seen = collect_until_prompt(&mut outputs).await;
    assert!(seen.contains("Open https://login.example.test/device and enter code ABCD-1234"));
    assert!(!seen.contains('\u{1b}'));
    assert!(flow.answer("good-code").await);
    assert!(finished(&mut outputs).await);
    assert_eq!(login.status(), LoginStatus::Ok);
}

#[tokio::test]
async fn login_flow_reports_a_rejected_code() {
    let dir = tempfile::tempdir().unwrap();
    let state = std::fs::canonicalize(dir.path()).unwrap();
    let config = stream_config(&state, &script("FAKE_LOGIN_CLI", "fake-login-cli.sh"));
    let groups = config.login().unwrap().args.clone();
    let (flow, mut outputs) = LoginFlow::spawn(&config, &groups, Duration::from_secs(30)).unwrap();
    collect_until_prompt(&mut outputs).await;
    assert!(flow.answer("bad-code").await);
    assert!(!finished(&mut outputs).await);
    assert_eq!(LoginState::new(&config).status(), LoginStatus::Required);
}
