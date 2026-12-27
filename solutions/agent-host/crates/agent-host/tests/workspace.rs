use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use agent_host::InstanceConfig;
use agent_host::agents::Agents;
use agent_host::base::{Base, BuiltinTokens};
use agent_host::bb_tools::{BbTools, Bridge};
use agent_host::config::{Backend, BbDefaults, McpServer, WorkspaceConfig};
use agent_host::fake::FakeRunner;
use agent_host::host::Host;
use agent_host::overlay::{self, OverlayState};
use agent_host::reload::{ConfigReload, Decision};
use agent_host::runner::BoxFuture;
use agent_host::runtime::{self, Runtime};
use agent_host::store::Store;
use agent_host::workspace::Workspace;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "ws-token-0123456789";
const MCP_SECRET: &str = "mcp-secret-value-42";

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

struct Remote {
    _temp: tempfile::TempDir,
    bare: PathBuf,
    work: PathBuf,
}

impl Remote {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let bare = temp.path().join("ws-repo.git");
        let work = temp.path().join("author");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        git(&work, &["init", "-q", "-b", "main"]);
        git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        Self {
            _temp: temp,
            bare,
            work,
        }
    }

    fn url(&self) -> String {
        format!("file://{}", self.bare.display())
    }

    fn commit(&self, files: &[(&str, &str)], message: &str) {
        for (path, text) in files {
            let path = self.work.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        git(&self.work, &["add", "-A"]);
        git(&self.work, &["commit", "-q", "-m", message]);
        git(&self.work, &["push", "-q", "origin", "main"]);
    }
}

fn workspace_config(git_program: &str) -> WorkspaceConfig {
    serde_saphyr::from_str(&format!(
        "url_env: WS_URL\ntoken_env: WS_TOKEN\nbranch: main\ngit: {git_program}\n"
    ))
    .unwrap()
}

fn base_text(state: &Path) -> String {
    let state = state.display();
    format!(
        "
instance: work
state_dir: {state}
persona_file: {state}/persona.md
mcp_env_dir: {state}/mcp-env
toolsets:
  base-read: [\"mcp__docs__get_*\"]
mcp_servers:
  docs:
    url: https://docs.example.com/mcp
channels:
  telegram:
    toolsets: [base-read]
  api: {{}}
workspace:
  url_env: WS_URL
  token_env: WS_TOKEN
  branch: main
bb:
  listen: 127.0.0.1:0
  address_env: BB_ADDR
  key_file: /run/secrets/bb/id_ed25519
  known_hosts_file: /run/secrets/bb/known_hosts
  defaults:
    provider: provider-a
runner:
  kind: cli-stream
  args:
    base:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{{builtin_tools}}\"]
      - [\"--tool-config\", \"{{mcp_config}}\"]
  guarantees:
    config_dir_env: CLI_CONFIG
    arg_groups:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{{builtin_tools}}\"]
  process:
    program: /bin/cli
    env:
      HOME: {state}/home
      CLI_CONFIG: {state}/cli
      HTTPS_PROXY: http://127.0.0.1:3128
      HTTP_PROXY: http://127.0.0.1:3128
    default_deny_tools: [shell, edit]
egress:
  listen: 127.0.0.1:3128
  allow_hosts: [api.example.com]
"
    )
}

fn base_config(state: &Path) -> InstanceConfig {
    std::fs::write(state.join("persona.md"), "Base persona.").unwrap();
    InstanceConfig::parse(&base_text(state), Path::new("/")).unwrap()
}

fn prepared_base(state: &Path, secrets: &[(&str, &str)]) -> InstanceConfig {
    let mut config = base_config(state);
    let dir = state.join("mcp-env");
    std::fs::create_dir_all(dir.join("..data")).unwrap();
    for (name, value) in secrets {
        std::fs::write(dir.join(name), value).unwrap();
    }
    let files = runtime::read_secret_dir(&dir).unwrap();
    let skipped = runtime::add_secret_env(&mut config, files);
    assert!(skipped.is_empty(), "{skipped:?}");
    agent_host::agents::register(&mut config, "bb-test-token");
    config.validate().unwrap();
    config
}

fn started(config: InstanceConfig) -> Base {
    Base {
        config,
        tokens: BuiltinTokens::default(),
        skipped_secrets: Vec::new(),
    }
}

const VALID_OVERLAY: &str = "
persona_file: persona.md
mcp_servers:
  tracker:
    url: https://mcp.example.com/mcp
    headers:
      Authorization: Bearer ${TRACKER_TOKEN}
      X-Workspace: ws-repo
toolsets:
  tracker-read: [\"mcp__tracker__get_*\", \"mcp__agents__agent_threads\"]
channels:
  telegram:
    prompt_file: prompts/telegram.md
    toolsets: [tracker-read]
skills:
  dir: skills
  enabled: [summary]
egress_hosts: [mcp.example.com]
bb:
  project: ws-project
";

fn valid_workspace_files() -> Vec<(&'static str, &'static str)> {
    vec![
        (".agent-host/instance.yaml", VALID_OVERLAY),
        ("persona.md", "Workspace persona."),
        ("prompts/telegram.md", "Workspace telegram prompt."),
        ("skills/summary/SKILL.md", "summary skill"),
        ("AGENTS.md", "workspace instructions"),
    ]
}

fn local_workspace(state: &Path, remote: &Remote) -> Workspace {
    Workspace::new(
        &workspace_config("git"),
        state,
        remote.url(),
        None,
        PathBuf::from("/bin/false"),
    )
    .unwrap()
}

#[tokio::test]
async fn clones_and_resets_to_the_remote_branch() {
    let remote = Remote::new();
    remote.commit(&[("AGENTS.md", "v1")], "first");
    let state = tempfile::tempdir().unwrap();
    let workspace = local_workspace(state.path(), &remote);
    let first = workspace.sync().await.unwrap();
    let root = workspace.dir().to_path_buf();
    assert_eq!(
        std::fs::read_to_string(root.join("AGENTS.md")).unwrap(),
        "v1"
    );

    std::fs::write(root.join("AGENTS.md"), "local edit").unwrap();
    std::fs::write(root.join("scratch.txt"), "untracked").unwrap();
    remote.commit(&[("AGENTS.md", "v2"), ("CLAUDE.md", "added")], "second");
    let second = workspace.sync().await.unwrap();

    assert_ne!(first, second);
    assert_eq!(
        std::fs::read_to_string(root.join("AGENTS.md")).unwrap(),
        "v2"
    );
    assert!(root.join("CLAUDE.md").is_file());
    assert!(!root.join("scratch.txt").exists());
    let status = workspace.status();
    assert_eq!(status["commit"], json!(second));
    assert_eq!(status["error"], Value::Null);
    assert_eq!(status["stale"], json!(false));
}

#[tokio::test]
async fn token_reaches_git_only_through_the_askpass_environment() {
    let temp = tempfile::tempdir().unwrap();
    let fake = temp.path().join("git");
    let source = std::env::var("FAKE_GIT").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/fake-git.sh"),
        PathBuf::from,
    );
    std::fs::copy(source, &fake).unwrap();
    let state = temp.path().join("state");
    let askpass = temp.path().join("askpass");
    let workspace = Workspace::new(
        &workspace_config(fake.to_str().unwrap()),
        &state,
        "https://git.example.com/ws-repo.git".into(),
        Some(TOKEN.into()),
        askpass.clone(),
    )
    .unwrap();

    let error = workspace.sync().await.unwrap_err();
    assert!(error.contains("[redacted]"), "{error}");
    assert!(!error.contains(TOKEN));
    let status = workspace.status().to_string();
    assert!(!status.contains(TOKEN));

    let log = std::fs::read_to_string(temp.path().join("git.log")).unwrap();
    let argv: Vec<&str> = log
        .lines()
        .filter(|line| line.starts_with("argv:"))
        .collect();
    assert!(argv.iter().any(|line| line.contains(" fetch ")));
    assert!(argv.iter().all(|line| !line.contains(TOKEN)), "{argv:?}");
    assert!(argv.iter().all(|line| !line.contains('@')));
    assert!(argv.iter().any(|line| line.contains("credential.helper=")));
    assert!(log.contains(&format!("env:AGENT_HOST_ASKPASS_TOKEN={TOKEN}")));
    assert!(log.contains(&format!("env:GIT_ASKPASS={}", askpass.display())));
    assert!(log.contains("env:GIT_TERMINAL_PROMPT=0"));
    assert!(!log.contains("env:WS_TOKEN="));
}

#[tokio::test]
async fn valid_overlay_extends_the_instance() {
    let remote = Remote::new();
    remote.commit(&valid_workspace_files(), "workspace");
    let state = tempfile::tempdir().unwrap();
    let base = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    let workspace = local_workspace(state.path(), &remote);
    let (runtime, config) = Runtime::start(started(base), Some(workspace)).await;

    assert_eq!(runtime.overlay_state(), &OverlayState::Applied);
    let root = state.path().join("workspace");
    let process = config.process().unwrap();
    assert_eq!(process.working_dir.as_deref(), Some(root.as_path()));
    assert_eq!(
        process
            .secret_env
            .0
            .get("TRACKER_TOKEN")
            .map(String::as_str),
        Some(MCP_SECRET)
    );
    let tracker = &config.mcp_servers["tracker"];
    assert_eq!(tracker.bearer_env(), Some("TRACKER_TOKEN"));
    assert!(config.mcp_servers.contains_key("docs"));
    assert!(config.mcp_servers.contains_key("agents"));
    let telegram = &config.channels["telegram"];
    assert_eq!(telegram.toolsets, ["base-read", "tracker-read"]);
    assert_eq!(
        telegram.extra_prompt_files,
        [root.join("prompts/telegram.md")]
    );
    assert_eq!(config.context_files, [root.join("persona.md")]);
    assert_eq!(
        config.skills.dir.as_deref(),
        Some(root.join("skills").as_path())
    );
    assert!(
        config
            .egress
            .as_ref()
            .unwrap()
            .allow_hosts
            .contains(&"mcp.example.com".to_owned())
    );
    assert_eq!(
        config.bb.as_ref().unwrap().defaults.project.as_deref(),
        Some("ws-project")
    );
    assert_eq!(
        config.bb.as_ref().unwrap().defaults.provider.as_deref(),
        Some("provider-a")
    );

    let debug = format!("{config:?}");
    assert!(!debug.contains(MCP_SECRET));
    let health = runtime.status();
    assert_eq!(health["overlay"]["state"], "applied");
    assert!(!health.to_string().contains(MCP_SECRET));

    let prompts = agent_host::cli_stream::prepare_prompts(&config).unwrap();
    let telegram_prompt = std::fs::read_to_string(&prompts["telegram"]).unwrap();
    assert!(telegram_prompt.contains("Workspace persona."));
    assert!(telegram_prompt.contains("Workspace telegram prompt."));
}

fn invalid_overlays() -> Vec<(&'static str, String)> {
    vec![
        (
            "runner override",
            format!("{VALID_OVERLAY}runner:\n  kind: fake\n"),
        ),
        (
            "built-in tools",
            VALID_OVERLAY.replace(
                "    toolsets: [tracker-read]\n",
                "    toolsets: [tracker-read]\n    builtin_tools: [shell]\n",
            ),
        ),
        (
            "missing secret",
            VALID_OVERLAY.replace("${TRACKER_TOKEN}", "${OTHER_TOKEN}"),
        ),
        (
            "token inline",
            VALID_OVERLAY.replace("Bearer ${TRACKER_TOKEN}", "Bearer literal-$token"),
        ),
        (
            "escaping path",
            VALID_OVERLAY.replace("prompts/telegram.md", "../escape.md"),
        ),
        (
            "duplicate server",
            VALID_OVERLAY.replace("  tracker:\n", "  docs:\n"),
        ),
        (
            "reserved agents server",
            VALID_OVERLAY.replace("  tracker:\n", "  agents:\n"),
        ),
        (
            "unknown toolset",
            VALID_OVERLAY.replace("toolsets: [tracker-read]", "toolsets: [missing]"),
        ),
        (
            "credentials in url",
            VALID_OVERLAY.replace("https://mcp.example.com", "https://u:p@mcp.example.com"),
        ),
        (
            "bad egress host",
            VALID_OVERLAY.replace("egress_hosts: [mcp.example.com]", "egress_hosts: [\"*\"]"),
        ),
    ]
}

#[test]
fn invalid_overlays_leave_the_base_configuration() {
    for (case, text) in invalid_overlays() {
        let state = tempfile::tempdir().unwrap();
        let base = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
        let root = state.path().join("workspace");
        for (path, content) in valid_workspace_files() {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, content).unwrap();
        }
        std::fs::write(root.join(".agent-host/instance.yaml"), &text).unwrap();
        let outcome = overlay::apply(&base, Some(&root), Path::new(".agent-host/instance.yaml"));
        assert!(
            matches!(outcome.state, OverlayState::Invalid(_)),
            "{case}: {:?}",
            outcome.state
        );
        assert!(
            !outcome.config.mcp_servers.contains_key("tracker"),
            "{case}"
        );
        assert_eq!(
            outcome.config.channels["telegram"].toolsets,
            ["base-read"],
            "{case}"
        );
        assert_eq!(
            outcome.config.process().unwrap().working_dir.as_deref(),
            Some(root.as_path()),
            "{case}"
        );
        if let OverlayState::Invalid(error) = &outcome.state {
            assert!(!error.contains(MCP_SECRET), "{case}");
        }
    }
}

const FUTURE_WATCH: &str = "watches:
  - id: inbox
    schedule: 30m
    session_title: Inbox watch
    prompt: Check the inbox.
    priority_from_the_future: high
    followup:
      after: 2h
      prompt: Re-check the inbox.
      jitter_from_the_future: 5m
    actions:
      - id: draft
        label: Draft a reply
        prompt: Draft a reply.
        icon_from_the_future: pen
";

fn apply_overlay(text: &str) -> overlay::Outcome {
    let state = tempfile::tempdir().unwrap();
    let base = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    let root = state.path().join("workspace");
    for (path, content) in valid_workspace_files() {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
    std::fs::write(root.join(".agent-host/instance.yaml"), text).unwrap();
    overlay::apply(&base, Some(&root), Path::new(".agent-host/instance.yaml"))
}

#[test]
fn unknown_watch_fields_in_the_overlay_are_ignored_and_reported() {
    let outcome = apply_overlay(&format!("{VALID_OVERLAY}{FUTURE_WATCH}"));
    assert_eq!(outcome.state, OverlayState::Applied);
    assert_eq!(outcome.config.watches.len(), 1);
    assert_eq!(outcome.config.watches[0].actions.len(), 1);
    assert!(outcome.config.watches[0].followup.is_some());
    assert_eq!(
        outcome.config.ignored_fields,
        [
            "overlay.watches.0.actions.0.icon_from_the_future",
            "overlay.watches.0.followup.jitter_from_the_future",
            "overlay.watches.0.priority_from_the_future",
        ]
    );
}

#[test]
fn unknown_top_level_overlay_fields_still_fail() {
    let outcome = apply_overlay(&format!(
        "{VALID_OVERLAY}{FUTURE_WATCH}runner_from_the_future: on\n"
    ));
    assert!(
        matches!(outcome.state, OverlayState::Invalid(_)),
        "{:?}",
        outcome.state
    );
}

#[test]
fn overlay_bb_machine_lands_in_the_defaults() {
    let outcome = apply_overlay(&format!("{VALID_OVERLAY}  machine: work-mac\n"));
    assert_eq!(outcome.state, OverlayState::Applied);
    let defaults = &outcome.config.bb.as_ref().unwrap().defaults;
    assert_eq!(defaults.machine.as_deref(), Some("work-mac"));
    assert_eq!(defaults.project.as_deref(), Some("ws-project"));
    assert_eq!(defaults.provider.as_deref(), Some("provider-a"));
}

fn apply_locked_overlay(text: &str) -> (InstanceConfig, overlay::Outcome) {
    let state = tempfile::tempdir().unwrap();
    let mut base = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    base.bb.as_mut().unwrap().locked = true;
    let root = state.path().join("workspace");
    for (path, content) in valid_workspace_files() {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
    std::fs::write(root.join(".agent-host/instance.yaml"), text).unwrap();
    let outcome = overlay::apply(&base, Some(&root), Path::new(".agent-host/instance.yaml"));
    (base, outcome)
}

#[test]
fn the_backend_is_one_line_and_a_locked_instance_needs_its_target() {
    let state = tempfile::tempdir().unwrap();
    let mut config = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    assert_eq!(config.agents.backend, Backend::Bb);
    config.agents.backend = Backend::Hub;
    let error = config.validate().unwrap_err().to_string();
    assert!(error.contains("agents.hub_state_dir"), "{error}");
    config.agents.hub_state_dir = Some(state.path().join("hub"));
    config.validate().unwrap();
    for relay in [
        "",
        "relay",
        ":7444",
        "relay:0",
        "relay:x",
        "http://relay:7444",
        "a b:1",
    ] {
        config.agents.relay = Some(relay.into());
        let error = config.validate().unwrap_err().to_string();
        assert!(error.contains("agents.relay"), "{relay}: {error}");
    }
    config.agents.relay = Some("hub-relay.agent-hub.svc.cluster.local:7444".into());
    config.validate().unwrap();
    let bb = config.bb.as_mut().unwrap();
    bb.locked = true;
    bb.defaults.project = Some("ws-project".into());
    let problem = config.lock_problem().unwrap();
    assert!(problem.contains("agents.target"), "{problem}");
    config.agents.target = Some("lab".into());
    assert_eq!(config.lock_problem(), None);
}

#[test]
fn the_overlay_names_the_target_and_cannot_choose_the_backend_or_the_relay() {
    let overlay = format!("{VALID_OVERLAY}\nagents:\n  target: lab\n");
    let (_, outcome) = apply_locked_overlay(&overlay);
    assert_eq!(outcome.state, OverlayState::Applied);
    assert_eq!(outcome.config.agents.target.as_deref(), Some("lab"));
    assert_eq!(outcome.config.agents.backend, Backend::Bb);
    for (field, value) in [("backend", "hub"), ("relay", "relay.example:7444")] {
        let (_, outcome) = apply_locked_overlay(&format!("{overlay}  {field}: {value}\n"));
        let refused = format!("agents.{field}");
        assert!(
            matches!(&outcome.state, OverlayState::Invalid(error) if error.contains(&refused)),
            "{:?}",
            outcome.state
        );
    }
}

#[test]
fn locked_bb_is_validated_after_the_overlay_merge() {
    let (base, outcome) = apply_locked_overlay(VALID_OVERLAY);
    base.validate().unwrap();
    assert_eq!(outcome.state, OverlayState::Applied);
    let bb = outcome.config.bb.as_ref().unwrap();
    assert!(bb.locked);
    assert_eq!(bb.defaults.project.as_deref(), Some("ws-project"));

    let without_project = VALID_OVERLAY.replace("bb:\n  project: ws-project\n", "");
    let (_, outcome) = apply_locked_overlay(&without_project);
    assert!(
        matches!(&outcome.state, OverlayState::Invalid(error) if error.contains("bb.locked needs bb.defaults.project")),
        "{:?}",
        outcome.state
    );

    let mut standalone = base;
    standalone.workspace = None;
    assert!(standalone.validate().is_err());
}

#[test]
fn missing_overlay_keeps_the_base_and_the_workspace_directory() {
    let state = tempfile::tempdir().unwrap();
    let base = prepared_base(state.path(), &[]);
    let root = state.path().join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let outcome = overlay::apply(&base, Some(&root), Path::new(".agent-host/instance.yaml"));
    assert_eq!(outcome.state, OverlayState::Absent);
    assert_eq!(
        outcome.config.process().unwrap().working_dir.as_deref(),
        Some(root.as_path())
    );
}

#[test]
fn secret_keys_cannot_override_the_cli_environment() {
    let state = tempfile::tempdir().unwrap();
    let mut config = base_config(state.path());
    let dir = state.path().join("mcp-env");
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "HOME",
        "CLI_CONFIG",
        "HTTPS_PROXY",
        "LD_PRELOAD",
        "lower",
        "GOOD_TOKEN",
    ] {
        std::fs::write(dir.join(name), "value").unwrap();
    }
    let files = runtime::read_secret_dir(&dir).unwrap();
    let mut skipped = runtime::add_secret_env(&mut config, files);
    skipped.sort();
    assert_eq!(
        skipped,
        ["CLI_CONFIG", "HOME", "HTTPS_PROXY", "LD_PRELOAD", "lower"]
    );
    let secrets = &config.process().unwrap().secret_env.0;
    assert_eq!(secrets.keys().collect::<Vec<_>>(), ["GOOD_TOKEN"]);
}

#[tokio::test]
async fn invalid_update_notifies_once_and_valid_update_requests_a_restart() {
    let remote = Remote::new();
    remote.commit(&valid_workspace_files(), "workspace");
    let state = tempfile::tempdir().unwrap();
    let base = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    let workspace = local_workspace(state.path(), &remote);
    let (runtime, _) = Runtime::start(started(base), Some(workspace)).await;
    let messages = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&messages);
    runtime
        .set_notifier(Arc::new(move |text: String| {
            let sink = Arc::clone(&sink);
            Box::pin(async move { sink.lock().unwrap().push(text) })
        }))
        .await;

    remote.commit(
        &[(
            ".agent-host/instance.yaml",
            &format!("{VALID_OVERLAY}runner: {{}}\n"),
        )],
        "broken",
    );
    runtime.workspace().unwrap().sync().await.unwrap();
    runtime.check().await;
    runtime.check().await;
    let health = runtime.status();
    assert_eq!(health["overlay"]["state"], "applied");
    assert_eq!(health["overlay"]["restart_pending"], false);
    assert!(health["overlay"]["pending_error"].is_string());
    assert_eq!(messages.lock().unwrap().len(), 1);
    assert!(messages.lock().unwrap()[0].contains("overlay is invalid"));

    remote.commit(
        &[(
            ".agent-host/instance.yaml",
            &VALID_OVERLAY.replace("ws-project", "ws-other"),
        )],
        "fixed",
    );
    runtime.workspace().unwrap().sync().await.unwrap();
    runtime.check().await;
    let health = runtime.status();
    assert_eq!(health["overlay"]["restart_pending"], true);
    assert_eq!(health["overlay"]["pending_error"], Value::Null);
    assert_eq!(messages.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn unreachable_workspace_runs_on_the_base_and_reports_it() {
    let state = tempfile::tempdir().unwrap();
    let base = prepared_base(state.path(), &[]);
    let workspace = Workspace::new(
        &workspace_config("git"),
        state.path(),
        format!("file://{}/missing.git", state.path().display()),
        None,
        PathBuf::from("/bin/false"),
    )
    .unwrap();
    let (runtime, config) = Runtime::start(started(base), Some(workspace)).await;
    assert!(
        matches!(runtime.overlay_state(), OverlayState::Invalid(error) if error.contains("workspace is not available"))
    );
    assert!(!config.mcp_servers.contains_key("tracker"));
    assert!(runtime.status()["workspace"]["error"].is_string());
}

#[derive(Default)]
struct FakeBridge {
    requests: Mutex<Vec<Value>>,
}

impl Bridge for FakeBridge {
    fn call(&self, request: Value) -> BoxFuture<'_, Result<Value, String>> {
        self.requests.lock().unwrap().push(request.clone());
        Box::pin(async move {
            let result = match request["method"].as_str().unwrap() {
                "targets" => json!({ "projects": [{
                    "projectId": "proj_1",
                    "name": "ws-project",
                    "profile": "work",
                    "providers": [
                        { "providerId": "provider-a", "models": [
                            { "model": "model-x", "defaultReasoningLevel": "medium", "reasoningLevels": ["low", "medium"] }
                        ]},
                        { "providerId": "provider-b", "models": [
                            { "model": "model-y", "defaultReasoningLevel": "high", "reasoningLevels": ["high"] }
                        ]}
                    ]
                }]}),
                "status" => json!({ "threads": [{ "threadId": "thr_1", "status": "idle" }] }),
                "stop" => {
                    return Ok(
                        json!({ "ok": false, "code": "thread_not_allowed", "speech": "no" }),
                    );
                }
                _ => json!({ "threadId": "thr_1", "afterSeq": 7 }),
            };
            Ok(json!({ "ok": true, "result": result, "speech": "ok" }))
        })
    }
}

fn tools(bridge: Arc<FakeBridge>) -> Agents {
    let threads = BbTools::new(
        bridge,
        BbDefaults {
            project: Some("ws-project".into()),
            provider: Some("provider-a".into()),
            model: None,
            reasoning_level: Some("low".into()),
            machine: None,
        },
    );
    Agents::new(threads, "bb-test-token".into())
}

fn locked_tools(bridge: Arc<FakeBridge>) -> Agents {
    let threads = BbTools::with_lock(
        bridge,
        BbDefaults {
            project: Some("ws-project".into()),
            provider: Some("provider-b".into()),
            model: Some("model-y".into()),
            reasoning_level: None,
            machine: Some("work-mac".into()),
        },
        true,
    );
    Agents::new(threads, "bb-test-token".into())
}

fn spawns(bridge: &FakeBridge) -> Vec<Value> {
    bridge
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|row| row["method"] == "spawn")
        .cloned()
        .collect()
}

#[tokio::test]
async fn locked_thread_start_rejects_other_targets_and_pins_the_machine() {
    let bridge = Arc::new(FakeBridge::default());
    let tools = locked_tools(Arc::clone(&bridge));
    for (key, value) in [
        ("project", "other"),
        ("provider", "provider-a"),
        ("model", "model-x"),
        ("reasoning_level", "low"),
        ("machine", "server"),
    ] {
        let error = tools
            .call_tool("agent_thread_start", &json!({ "prompt": "x", key: value }))
            .await
            .unwrap_err();
        assert!(error.contains(&format!("{key} is locked")), "{error}");
    }
    assert!(spawns(&bridge).is_empty());
    tools
        .call_tool(
            "agent_thread_start",
            &json!({ "prompt": "x", "provider": "provider-b", "machine": "WORK-MAC" }),
        )
        .await
        .unwrap();
    let spawn = &spawns(&bridge)[0]["params"];
    assert_eq!(spawn["providerId"], "provider-b");
    assert_eq!(spawn["model"], "model-y");
    assert_eq!(spawn["reasoningLevel"], "high");
    assert_eq!(spawn["machine"], "work-mac");
    let listed = agent_host::agents::tool_list(Backend::Bb, true);
    let start = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "agent_thread_start")
        .unwrap();
    assert!(start["description"].as_str().unwrap().contains("locked"));
    assert!(start["inputSchema"]["properties"].get("model").is_none());
}

#[tokio::test]
async fn unlocked_thread_start_keeps_overrides() {
    let bridge = Arc::new(FakeBridge::default());
    let tools = tools(Arc::clone(&bridge));
    tools
        .call_tool(
            "agent_thread_start",
            &json!({ "prompt": "x", "provider": "provider-b", "machine": "laptop" }),
        )
        .await
        .unwrap();
    let spawn = &spawns(&bridge)[0]["params"];
    assert_eq!(spawn["providerId"], "provider-b");
    assert_eq!(spawn["machine"], "laptop");
}

#[test]
fn thread_start_description_requires_a_prior_confirmation() {
    for locked in [true, false] {
        let listed = agent_host::agents::tool_list(Backend::Bb, locked);
        let start = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "agent_thread_start")
            .unwrap();
        assert!(
            start["description"]
                .as_str()
                .unwrap()
                .contains("only after the owner explicitly confirmed")
        );
    }
}

#[derive(Default)]
struct OfflineBridge;

impl Bridge for OfflineBridge {
    fn call(&self, request: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(if request["method"] == "spawn" {
                json!({ "ok": false, "code": "machine_offline", "speech": "offline" })
            } else {
                json!({ "ok": true, "result": { "projects": [{
                    "projectId": "proj_1", "name": "ws-project", "profile": "work",
                    "providers": [{ "providerId": "provider-b", "models": [
                        { "model": "model-y", "defaultReasoningLevel": "high", "reasoningLevels": ["high"] }
                    ]}]
                }]}})
            })
        })
    }
}

#[tokio::test]
async fn an_offline_machine_fails_without_fallback() {
    let tools = BbTools::with_lock(
        Arc::new(OfflineBridge),
        BbDefaults {
            project: Some("ws-project".into()),
            machine: Some("work-mac".into()),
            ..BbDefaults::default()
        },
        true,
    );
    let target = tools.pinned_target().await.unwrap();
    let error = tools
        .spawn_target(&target, "T", "p", "k")
        .await
        .unwrap_err();
    assert!(
        error.starts_with(agent_host::bb_tools::MACHINE_UNAVAILABLE),
        "{error}"
    );
}

#[tokio::test]
async fn thread_tools_resolve_defaults_and_forward_to_the_plugin() {
    let bridge = Arc::new(FakeBridge::default());
    let tools = tools(Arc::clone(&bridge));
    let started = tools
        .call_tool(
            "agent_thread_start",
            &json!({ "prompt": "Summarize the open work" }),
        )
        .await
        .unwrap();
    assert_eq!(started["threadId"], "thr_1");
    let requests = bridge.requests.lock().unwrap().clone();
    let spawn = requests
        .iter()
        .find(|row| row["method"] == "spawn")
        .unwrap();
    assert_eq!(spawn["params"]["projectId"], "proj_1");
    assert_eq!(spawn["params"]["profile"], "work");
    assert_eq!(spawn["params"]["providerId"], "provider-a");
    assert_eq!(spawn["params"]["model"], "model-x");
    assert_eq!(spawn["params"]["reasoningLevel"], "low");
    assert_eq!(spawn["params"]["title"], "Summarize the open work");
    assert!(spawn["params"]["idempotencyKey"].is_string());

    let missing = tools
        .call_tool(
            "agent_thread_start",
            &json!({ "prompt": "x", "project": "other" }),
        )
        .await
        .unwrap_err();
    assert!(missing.contains("not available"));
    let stop = tools
        .call_tool("agent_thread_stop", &json!({ "thread_id": "thr_1" }))
        .await
        .unwrap_err();
    assert!(stop.contains("thread_not_allowed"));
    let status = tools
        .call_tool("agent_thread_status", &json!({ "thread_id": "thr_1" }))
        .await
        .unwrap();
    assert_eq!(status["status"], "idle");
}

#[tokio::test]
async fn thread_tools_require_the_instance_token() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let router = Arc::new(tools(Arc::new(FakeBridge::default()))).router();
    let request = |token: &str| {
        axum::http::Request::post("/mcp")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string(),
            ))
            .unwrap()
    };
    let denied = router.clone().oneshot(request("wrong")).await.unwrap();
    assert_eq!(denied.status(), 401);
    let allowed = router.oneshot(request("bb-test-token")).await.unwrap();
    assert_eq!(allowed.status(), 200);
    let body: Value =
        serde_json::from_slice(&allowed.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let names: Vec<&str> = body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "agent_threads",
            "agent_thread_start",
            "agent_thread_status",
            "agent_thread_send",
            "agent_thread_result",
            "agent_thread_stop"
        ]
    );
}

#[test]
fn rpc_runners_need_header_arguments_for_overlay_headers() {
    let server: McpServer = serde_saphyr::from_str(
        "url: https://mcp.example.com/mcp\nheaders:\n  X-Key: ${KEY}\n  X-Mode: read\n",
    )
    .unwrap();
    let plain = vec![vec!["--config".to_owned(), "s.{name}.url={url}".to_owned()]];
    assert!(
        server
            .check_rpc_args(&plain)
            .unwrap_err()
            .contains("{env_http_headers}")
    );
    let mut full = plain;
    full.push(vec![
        "--config".into(),
        "s.{name}.env_http_headers={env_http_headers}".into(),
    ]);
    assert!(
        server
            .check_rpc_args(&full)
            .unwrap_err()
            .contains("{http_headers}")
    );
    full.push(vec![
        "--config".into(),
        "s.{name}.http_headers={http_headers}".into(),
    ]);
    server.check_rpc_args(&full).unwrap();
}

#[tokio::test]
async fn overlay_restart_does_not_wait_forever_for_busy_turns() {
    let remote = Remote::new();
    remote.commit(&valid_workspace_files(), "workspace");
    let state = tempfile::tempdir().unwrap();
    let base = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    let workspace = local_workspace(state.path(), &remote);
    let (runtime, _) = Runtime::start(started(base), Some(workspace)).await;
    remote.commit(
        &[(
            ".agent-host/instance.yaml",
            &VALID_OVERLAY.replace("ws-project", "ws-other"),
        )],
        "changed",
    );
    runtime.workspace().unwrap().sync().await.unwrap();
    let restart = runtime.restart_token();
    let stop = CancellationToken::new();
    let policy = runtime::RestartPolicy {
        poll: std::time::Duration::from_millis(10),
        wait_limit: std::time::Duration::from_millis(300),
    };
    let started = std::time::Instant::now();
    let task = tokio::spawn(Arc::clone(&runtime).run(|| 2, policy, stop.clone()));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!restart.is_cancelled());
    assert_eq!(runtime.status()["overlay"]["restart_pending"], true);
    tokio::time::timeout(std::time::Duration::from_secs(5), restart.cancelled())
        .await
        .expect("restart fires after the wait limit");
    assert!(started.elapsed() >= policy.wait_limit);
    task.await.unwrap();
}

#[tokio::test]
async fn overlay_restart_is_immediate_when_no_turn_is_in_flight() {
    let remote = Remote::new();
    remote.commit(&valid_workspace_files(), "workspace");
    let state = tempfile::tempdir().unwrap();
    let base = prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    let workspace = local_workspace(state.path(), &remote);
    let (runtime, _) = Runtime::start(started(base), Some(workspace)).await;
    remote.commit(
        &[(
            ".agent-host/instance.yaml",
            &VALID_OVERLAY.replace("ws-project", "ws-other"),
        )],
        "changed",
    );
    runtime.workspace().unwrap().sync().await.unwrap();
    let restart = runtime.restart_token();
    let policy = runtime::RestartPolicy {
        poll: std::time::Duration::from_millis(10),
        wait_limit: std::time::Duration::from_secs(600),
    };
    tokio::spawn(Arc::clone(&runtime).run(|| 0, policy, CancellationToken::new()));
    tokio::time::timeout(std::time::Duration::from_secs(5), restart.cancelled())
        .await
        .expect("idle restart");
}

#[tokio::test]
async fn locked_thread_start_without_a_project_is_refused() {
    let bridge = Arc::new(FakeBridge::default());
    let threads = BbTools::with_lock(
        Arc::clone(&bridge) as Arc<dyn Bridge>,
        BbDefaults::default(),
        true,
    );
    let tools = Agents::new(threads, "bb-test-token".into());
    let error = tools
        .call_tool("agent_thread_start", &json!({ "prompt": "x" }))
        .await
        .unwrap_err();
    assert!(
        error.contains("locked without a configured project"),
        "{error}"
    );
    assert!(spawns(&bridge).is_empty());
}

#[tokio::test]
async fn reload_accepts_an_overlay_that_uses_an_instance_secret() {
    let remote = Remote::new();
    remote.commit(&valid_workspace_files(), "workspace");
    let state = tempfile::tempdir().unwrap();
    prepared_base(state.path(), &[("TRACKER_TOKEN", MCP_SECRET)]);
    let path = state.path().join("agent.yaml");
    std::fs::write(&path, base_text(state.path())).unwrap();
    let base = Base::load(
        InstanceConfig::load(&path).unwrap(),
        BuiltinTokens::default(),
    )
    .unwrap();
    let workspace = local_workspace(state.path(), &remote);
    let (runtime, config) = Runtime::start(base, Some(workspace)).await;
    assert_eq!(runtime.overlay_state(), &OverlayState::Applied);
    let mut host = Host::new(
        Arc::new(config),
        FakeRunner::new(),
        Arc::new(Store::in_memory().unwrap()),
    );
    host.runtime = Some(runtime);
    let reload = ConfigReload::new(
        Arc::new(host),
        path.clone(),
        Arc::new(|| 0),
        CancellationToken::new(),
    );
    assert!(matches!(reload.check(), Decision::Unchanged));
    let changed = base_text(state.path()).replace("provider-a", "provider-b");
    std::fs::write(&path, changed).unwrap();
    let decision = reload.check();
    assert!(matches!(decision, Decision::Restart(_)), "{decision:?}");
}
