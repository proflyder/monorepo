use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_work::{
    AgentWork, SendWork, Sent, StartWork, Started, Target, WorkError, WorkFuture, WorkResult,
    WorkState, WorkStatus,
};
use axum::Router;
use jiff::Timestamp;
use mcp_gateway::domain::clock::{Clock, FixedClock};
use mcp_gateway::domain::state::{AgentMode, KeyedStore, PendingStore};
use mcp_gateway::metrics::Metrics;
use mcp_gateway::server;
use mcp_gateway::spawn::SpawnAction;
use mcp_gateway::tools::{Deps, TimerScheduler, ToolGroup};
use mcp_gateway::voice;
use voice_contract::Route;
use voice_proxy::domain::profile::Profile;
use voice_proxy::services::Gateway;

struct StepClock {
    nanos: AtomicI64,
}

impl StepClock {
    fn new() -> Self {
        Self {
            nanos: AtomicI64::new(
                "2026-11-01T12:00:00Z"
                    .parse::<Timestamp>()
                    .expect("clock")
                    .as_nanosecond() as i64,
            ),
        }
    }
}

impl Clock for StepClock {
    fn now(&self) -> Timestamp {
        let previous = self.nanos.fetch_add(1_000_000_000, Ordering::SeqCst);
        Timestamp::from_nanosecond(i128::from(previous) + 1_000_000_000).expect("clock")
    }
}

struct OnceLimiter {
    remaining: AtomicUsize,
}

impl voice::Limiter for OnceLimiter {
    fn allow(&self) -> bool {
        self.remaining
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |value| {
                value.checked_sub(1)
            })
            .is_ok()
    }
}

#[derive(Default)]
struct FakeVoice {
    send_error: Mutex<Option<WorkError>>,
    turns: Mutex<VecDeque<WorkResult>>,
    turn_error: Mutex<Option<WorkError>>,
}

fn unused<T: Send + 'static>() -> WorkFuture<'static, T> {
    Box::pin(async { Err(WorkError::new("unused", "unused")) })
}

fn turn(state: WorkState) -> WorkResult {
    WorkResult {
        state,
        cursor: None,
        spoken: None,
        text: String::new(),
        detail: serde_json::Value::Null,
    }
}

fn finished_turn() -> WorkResult {
    WorkResult {
        cursor: Some(77),
        spoken: Some("Готово, тесты починены.".to_owned()),
        text: "details".to_owned(),
        ..turn(WorkState::Finished)
    }
}

fn unreachable_server() -> WorkError {
    WorkError::new("assistant_unavailable", "Сервер агентов недоступен.")
}

impl AgentWork for FakeVoice {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        unused()
    }

    fn start(&self, _request: StartWork) -> WorkFuture<'_, Started> {
        unused()
    }

    fn status<'a>(&'a self, _id: &'a str) -> WorkFuture<'a, WorkStatus> {
        unused()
    }

    fn result<'a>(&'a self, _id: &'a str, _after: i64) -> WorkFuture<'a, WorkResult> {
        Box::pin(async move {
            if let Some(error) = self.turn_error.lock().expect("turns").clone() {
                return Err(error);
            }
            let mut turns = self.turns.lock().expect("turns");
            Ok(turns
                .pop_front()
                .unwrap_or_else(|| turn(WorkState::Running)))
        })
    }

    fn send(&self, _request: SendWork) -> WorkFuture<'_, Sent> {
        Box::pin(async move {
            if let Some(error) = self.send_error.lock().expect("send").clone() {
                return Err(error);
            }
            Ok(Sent {
                cursor: 42,
                detail: serde_json::Value::Null,
            })
        })
    }

    fn stop<'a>(&'a self, _id: &'a str) -> WorkFuture<'a, serde_json::Value> {
        unused()
    }
}

struct VoiceWorld {
    fake: Arc<FakeVoice>,
    mode: Arc<AgentMode>,
}

type Worlds = Arc<Mutex<BTreeMap<String, Arc<VoiceWorld>>>>;

fn base_deps(clock: Arc<dyn Clock>) -> Arc<Deps> {
    Arc::new(Deps {
        catalog: None,
        prom: None,
        alerts: None,
        loki: None,
        kube: None,
        report: None,
        checks: None,
        pending: Arc::new(PendingStore::new(Duration::from_secs(90), clock.clone())),
        timers: Arc::new(TimerScheduler),
        metrics: Arc::new(Metrics::new()),
        clock: clock.clone(),
        location: jiff::tz::TimeZone::UTC,
        timezone_name: "Asia/Almaty".to_owned(),
        scheduler: None,
        push: None,
        cooldown: Duration::from_secs(300),
        self_restart_delay: Duration::from_secs(20),
        query_timeout: Duration::from_secs(1),
        status_timeout: Duration::from_secs(2),
        report_timeout: Duration::from_secs(2),
        log_byte_cap: Arc::new(AtomicUsize::new(64 << 10)),
        agent_names: None,
        pending_spawn: Arc::new(KeyedStore::<SpawnAction>::new(
            Duration::from_secs(90),
            clock,
        )),
        agent_mode: Arc::new(AgentMode::new()),
        agent_work: None,
        currency: None,
    })
}

fn voice_options(
    fake: Arc<FakeVoice>,
    mode: Arc<AgentMode>,
    limiter: Arc<dyn voice::Limiter>,
    clock: Arc<dyn Clock>,
) -> voice::Options {
    voice::Options {
        work: fake,
        routes: voice::ProfileRoutes::parse(voice::DEFAULT_PROFILE_ROUTES).expect("routes"),
        mode,
        metrics: Arc::new(Metrics::new()),
        clock,
        limiter,
        poll_interval: Duration::from_millis(1),
        max_wait: Duration::from_secs(1),
    }
}

fn scenario_router(scenario: &str, worlds: &Worlds) -> Router {
    let fake = Arc::new(FakeVoice::default());
    let mode = Arc::new(AgentMode::new());
    let limiter: Arc<dyn voice::Limiter> = if scenario == "voice_rate_limit" {
        Arc::new(OnceLimiter {
            remaining: AtomicUsize::new(1),
        })
    } else {
        Arc::new(voice::AllowAll)
    };
    match scenario {
        "voice_result" => {
            let mut turns = fake.turns.lock().expect("turns");
            turns.push_back(finished_turn());
            turns.push_back(turn(WorkState::WaitsForOwner));
            turns.push_back(turn(WorkState::Failed));
        }
        "voice_result_errors" => {
            *fake.turn_error.lock().expect("turns") = Some(unreachable_server());
        }
        _ => {}
    }
    worlds.lock().expect("worlds").insert(
        scenario.to_owned(),
        Arc::new(VoiceWorld {
            fake: Arc::clone(&fake),
            mode: Arc::clone(&mode),
        }),
    );

    let clock: Arc<dyn Clock> = Arc::new(StepClock::new());
    let deps = base_deps(Arc::new(FixedClock::new(
        "2026-11-01T12:00:00Z".parse().expect("clock"),
    )));
    let options = voice_options(fake, mode, limiter, clock);
    let voice = voice::router(options);
    server::router(server::Options {
        system: None,
        access: None,
        assistants: None,
        chat_alerts: None,
        auth_token: "mcp-contract-token".to_owned(),
        voice_token: Some("voice-contract-token".to_owned()),
        voice: Some(voice),
        groups: group_list(deps.clone()),
        deps,
        metrics: Arc::new(Metrics::new()),
        version: "contract".to_owned(),
        ready: true,
    })
}

fn before_step(scenario: &str, step: usize, worlds: &Worlds) {
    let world = worlds.lock().expect("worlds").get(scenario).cloned();
    let Some(world) = world else {
        return;
    };
    match (scenario, step) {
        ("voice_utterance_routes", 7) | ("voice_state", 3) => {
            world.mode.enter("thr_agent");
        }
        ("voice_utterance_routes", 10) => {
            world.mode.enter("thr_agent");
            *world.fake.send_error.lock().expect("send") = Some(unreachable_server());
        }
        ("voice_state", 5) => world.mode.exit(),
        _ => {}
    }
}

fn fixture_dir(relative: &str) -> std::path::PathBuf {
    let candidate = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative);
    if candidate.is_dir() {
        return candidate;
    }
    std::path::Path::new("solutions/mcp-gateway").join(relative)
}

#[tokio::test]
async fn voice_contract_fixtures() {
    let worlds: Worlds = Arc::new(Mutex::new(BTreeMap::new()));
    let factory_worlds = Arc::clone(&worlds);
    let hook_worlds = Arc::clone(&worlds);
    let scenarios = home_contracttest::run(
        fixture_dir("testdata/contract/voice"),
        move |scenario| scenario_router(scenario, &factory_worlds),
        home_contracttest::Options::default().with_before_step(move |scenario, step| {
            before_step(scenario, step, &hook_worlds);
        }),
    )
    .await
    .expect("voice contract fixtures");
    assert_eq!(scenarios, 5, "replayed {scenarios} scenarios");
}

#[tokio::test]
async fn the_real_voice_proxy_client_sees_completed_seq() {
    let fake = Arc::new(FakeVoice::default());
    fake.turns.lock().expect("turns").push_back(finished_turn());
    let mode = Arc::new(AgentMode::new());
    mode.enter("thr_agent");
    let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(
        "2026-11-01T12:00:00Z".parse().expect("clock"),
    ));
    let deps = base_deps(Arc::clone(&clock));
    let voice = voice::router(voice_options(
        Arc::clone(&fake),
        Arc::clone(&mode),
        Arc::new(voice::AllowAll),
        clock,
    ));
    let app = server::router(server::Options {
        system: None,
        access: None,
        assistants: None,
        chat_alerts: None,
        auth_token: "mcp-contract-token".to_owned(),
        voice_token: Some("voice-contract-token".to_owned()),
        voice: Some(voice),
        groups: group_list(deps.clone()),
        deps,
        metrics: Arc::new(Metrics::new()),
        version: "contract".to_owned(),
        ready: true,
    });

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve");
    });

    let gateway = Gateway::new(
        &format!("http://{address}"),
        Arc::new(|| "voice-contract-token".to_owned()),
        Duration::from_secs(2),
    )
    .expect("client");
    let utterance = gateway
        .utterance("почини тесты", Profile::Personal)
        .await
        .expect("utterance");
    assert_eq!(utterance.route, Route::Agent);
    assert_eq!(utterance.thread_id.as_deref(), Some("thr_agent"));
    assert_eq!(utterance.after_seq, Some(42));
    assert_eq!(utterance.ok, Some(true));

    let result = gateway.result("thr_agent", 42, 1).await.expect("result");
    assert_eq!(result.status, "idle");
    assert_eq!(result.completed_seq, Some(77));
    assert_eq!(result.speech.as_deref(), Some("Готово, тесты починены."));
    assert_eq!(result.text.as_deref(), Some("details"));
}

fn group_list(deps: Arc<Deps>) -> Vec<Arc<dyn ToolGroup>> {
    vec![Arc::new(mcp_gateway::tools::infra_read::ReadGroup::new(
        deps,
    ))]
}
