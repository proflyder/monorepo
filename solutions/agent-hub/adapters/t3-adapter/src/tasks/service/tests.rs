use std::sync::MutexGuard;

use hub_protocol::channel::__buffa::oneof::task_response::Response;
use hub_protocol::channel::{
    GetTaskResult, GetTaskStatus, ListTargets, ListTasks, StopTask, TaskRequest, TaskState,
};
use hub_testing::ManualClock;
use serde_json::{Value, json};

use super::super::{AllowList, AllowListError};
use super::*;
use crate::t3::{Answer, Mode, ProjectId, Scope, ThreadReader, ThreadState, WaitKind};

const HOME: &str = "home";
const CLIENT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const STRANGER: &str = "baaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LONGEST_RUN: Duration = Duration::from_hours(2);
const STARTS_A_DAY: usize = 20;

#[derive(Debug)]
struct Thread {
    request: String,
    scope: Scope,
    state: ThreadState,
}

#[derive(Debug, Default)]
struct World {
    threads: Vec<Thread>,
    launches: Vec<Launch>,
    sends: Vec<String>,
    stops: Vec<ThreadId>,
    fails: Option<T3Error>,
    lands_anyway: bool,
    session: i64,
}

#[derive(Debug, Default)]
struct Runner(Mutex<World>);

impl Runner {
    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, activity: Activity, waits: Option<WaitKind>) {
        for thread in &mut self.world().threads {
            thread.state.activity = activity;
            thread.state.waits = waits;
        }
    }

    fn fail(&self, error: T3Error, lands_anyway: bool) {
        let mut world = self.world();
        world.fails = Some(error);
        world.lands_anyway = lands_anyway;
    }
}

fn running(request: &str) -> Thread {
    Thread {
        request: request.to_owned(),
        scope: Scope {
            project: ProjectId::parse("p").expect("project"),
            mode: Some(Mode::Auto),
        },
        state: RUNNING,
    }
}

fn index(thread: &ThreadId) -> usize {
    thread.as_str()[1..].parse().expect("fake thread")
}

const RUNNING: ThreadState = ThreadState {
    activity: Activity::Running,
    waits: None,
    updated_at_ms: 0,
};

impl ThreadReader for Runner {
    async fn waiting(&self) -> Result<Vec<ThreadId>, T3Error> {
        Ok(Vec::new())
    }

    async fn state(&self, thread: &ThreadId) -> Result<ThreadState, T3Error> {
        Ok(self.world().threads[index(thread)].state)
    }
}

impl ThreadRunner for Runner {
    async fn launch(&self, launch: &Launch) -> Result<ThreadId, T3Error> {
        let mut world = self.world();
        world.launches.push(launch.clone());
        let failure = world.fails.take();
        if failure.is_none() || world.lands_anyway {
            world.threads.push(Thread {
                scope: Scope {
                    project: launch.project.clone(),
                    mode: Some(launch.mode),
                },
                ..running(&launch.request)
            });
        }
        let name = format!("t{}", world.threads.len().saturating_sub(1));
        drop(world);
        failure.map_or_else(|| Ok(ThreadId::parse(&name).expect("thread")), Err)
    }

    async fn find(&self, request: &str) -> Result<Option<ThreadId>, T3Error> {
        let position = self
            .world()
            .threads
            .iter()
            .position(|thread| thread.request == request);
        Ok(position.and_then(|number| ThreadId::parse(&format!("t{number}"))))
    }

    async fn scope(&self, thread: &ThreadId) -> Result<Scope, T3Error> {
        Ok(self.world().threads[index(thread)].scope.clone())
    }

    async fn answer(&self, _thread: &ThreadId) -> Result<Option<Answer>, T3Error> {
        Ok(Some(Answer {
            text: "the answer".to_owned(),
            truncated: false,
        }))
    }

    async fn stop(&self, thread: &ThreadId) -> Result<(), T3Error> {
        self.world().stops.push(thread.clone());
        Ok(())
    }

    async fn send(&self, thread: &ThreadId, _text: &Prompt, request: &str) -> Result<(), T3Error> {
        let mut world = self.world();
        world.sends.push(request.to_owned());
        let failure = world.fails.take();
        if failure.is_none() || world.lands_anyway {
            world.threads[index(thread)].state = RUNNING;
        }
        drop(world);
        failure.map_or(Ok(()), Err)
    }

    fn session(&self) -> Option<i64> {
        Some(self.world().session)
    }
}

struct SharedClock(Arc<ManualClock>);

impl Clock for SharedClock {
    fn boot_time(&self) -> BootTime {
        self.0.boot_time()
    }

    fn wall_time(&self) -> std::time::SystemTime {
        self.0.wall_time()
    }
}

fn target(project: &str) -> Value {
    json!({
        "project": project, "mode": "auto",
        "agents": [{
            "provider": "v", "model": "m",
            "effort": { "option": "effort", "values": ["low", "high"] },
        }],
    })
}

fn list_for_both() -> Value {
    let rules = json!({ "targets": { HOME: target("p") } });
    json!({ "clients": { CLIENT: rules, STRANGER: rules } })
}

#[derive(Clone)]
struct SharedRules(Arc<Mutex<Option<AllowList>>>);

impl SharedRules {
    fn new() -> Self {
        let rules = Self(Arc::default());
        rules.set(&list_for_both());
        rules
    }

    fn set(&self, content: &Value) {
        let list = AllowList::parse(content.to_string().as_bytes()).expect("list");
        *self.0.lock().expect("rules") = Some(list);
    }

    fn damage(&self) {
        *self.0.lock().expect("rules") = None;
    }
}

impl Rules for SharedRules {
    fn read(&self) -> Result<AllowList, AllowListError> {
        let list = self.0.lock().expect("rules").clone();
        list.ok_or(AllowListError::Malformed)
    }
}

struct Fixture {
    runner: Arc<Runner>,
    clock: Arc<ManualClock>,
    rules: SharedRules,
    tasks: Tasks<Runner, SharedRules, SharedClock>,
}

impl Fixture {
    fn new() -> Self {
        Self::with(TaskStore::in_memory().expect("store"))
    }

    fn with(store: TaskStore) -> Self {
        let clock = Arc::new(ManualClock::default());
        clock.advance(DAY * 40);
        let runner = Arc::new(Runner::default());
        let rules = SharedRules::new();
        let tasks = Tasks::new(
            Arc::clone(&runner),
            store,
            rules.clone(),
            Arc::new(SharedClock(Arc::clone(&clock))),
            Metrics::new(),
        );
        tasks.set_access(clients(&[CLIENT, STRANGER]));
        Self {
            runner,
            clock,
            rules,
            tasks,
        }
    }

    async fn ask(&self, client: &str, request: impl Into<Request>) -> Response {
        let request = TaskRequest {
            request: Some(request.into()),
            ..TaskRequest::default()
        };
        let call = TaskCall {
            client_id: client.to_owned(),
            request: buffa::MessageField::some(request),
            ..TaskCall::default()
        };
        self.tasks.handle(call).await.response.expect("response")
    }

    async fn start(&self, key: &str) -> String {
        state_of(&self.ask(CLIENT, start(HOME, "do it", key)).await).0
    }

    async fn status(&self, id: &str) -> TaskState {
        state_of(&self.ask(CLIENT, status_of(id)).await).1
    }

    async fn finished(&self, key: &str) -> String {
        let id = self.start(key).await;
        self.runner.set(Activity::Finished, None);
        assert_eq!(self.status(&id).await, TaskState::TASK_STATE_FINISHED);
        id
    }
}

fn clients(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(ToString::to_string).collect()
}

fn start(alias: &str, text: &str, key: &str) -> StartTask {
    StartTask {
        alias: alias.to_owned(),
        text: text.to_owned(),
        idempotency_key: key.to_owned(),
        ..StartTask::default()
    }
}

fn send(id: &str, text: &str, key: &str) -> SendToTask {
    SendToTask {
        task_id: id.to_owned(),
        text: text.to_owned(),
        idempotency_key: key.to_owned(),
        ..SendToTask::default()
    }
}

fn status_of(id: &str) -> GetTaskStatus {
    GetTaskStatus {
        task_id: id.to_owned(),
        ..GetTaskStatus::default()
    }
}

fn result_of(id: &str) -> GetTaskResult {
    GetTaskResult {
        task_id: id.to_owned(),
        ..GetTaskResult::default()
    }
}

fn result_after(id: &str, after_turn: u64) -> GetTaskResult {
    GetTaskResult {
        after_turn,
        ..result_of(id)
    }
}

fn listed(response: Response) -> Vec<TaskStatus> {
    let Response::List(list) = response else {
        panic!("no list: {response:?}");
    };
    list.tasks
}

fn turn_of(response: &Response) -> u64 {
    let Response::Status(status) = response else {
        panic!("not a status: {response:?}");
    };
    status.turn
}

fn stop(id: &str) -> StopTask {
    StopTask {
        task_id: id.to_owned(),
        ..StopTask::default()
    }
}

fn state_of(response: &Response) -> (String, TaskState) {
    let Response::Status(status) = response else {
        panic!("not a status: {response:?}");
    };
    (
        status.task_id.clone(),
        status.state.as_known().expect("state"),
    )
}

fn code(response: &Response) -> DenyCode {
    let Response::Denied(denied) = response else {
        panic!("not a denial: {response:?}");
    };
    denied.code.as_known().expect("code")
}

#[tokio::test]
async fn a_task_runs_from_the_allow_list_and_gives_its_answer_at_the_end() {
    let fixture = Fixture::new();
    let Response::Targets(list) = fixture.ask(CLIENT, ListTargets::default()).await else {
        panic!("no targets");
    };
    assert_eq!(list.aliases, [HOME]);
    let id = fixture.start("k").await;
    let launched = fixture.runner.world().launches[0].clone();
    assert_eq!(launched.project.as_str(), "p");
    assert_eq!(
        (launched.request.as_str(), launched.title.expose()),
        (id.as_str(), "do it")
    );
    let Response::Result(early) = fixture.ask(CLIENT, result_of(&id)).await else {
        panic!("no result");
    };
    assert_eq!(early.text, "");
    fixture.runner.set(Activity::Finished, None);
    let Response::Result(done) = fixture.ask(CLIENT, result_of(&id)).await else {
        panic!("no result");
    };
    assert_eq!(done.text, "the answer");
}

#[tokio::test]
async fn bad_requests_never_reach_the_app() {
    let fixture = Fixture::new();
    let long = "a".repeat(MAX_TASK_TEXT_BYTES + 1);
    for (alias, text, key, expected) in [
        ("other", "x", "k", DenyCode::DENY_CODE_TARGET_UNKNOWN),
        (HOME, "", "k", DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
        (HOME, " \n", "k", DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
        (HOME, &long, "k", DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
        (HOME, "x", "", DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
        (HOME, "x", "a b", DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
    ] {
        let answer = fixture.ask(CLIENT, start(alias, text, key)).await;
        assert_eq!(code(&answer), expected);
    }
    let answer = fixture.ask("client", start(HOME, "x", "k")).await;
    assert_eq!(code(&answer), DenyCode::DENY_CODE_PROTOCOL_VIOLATION);
    let empty = fixture.tasks.handle(TaskCall {
        client_id: CLIENT.to_owned(),
        ..TaskCall::default()
    });
    assert_eq!(
        code(&empty.await.response.expect("response")),
        DenyCode::DENY_CODE_REQUEST_UNSUPPORTED
    );
    assert!(fixture.runner.world().launches.is_empty());
}

#[tokio::test]
async fn a_client_sees_only_its_own_tasks() {
    let fixture = Fixture::new();
    let id = fixture.start("k").await;
    for request in [
        Request::from(status_of(&id)),
        result_of(&id).into(),
        stop(&id).into(),
        send(&id, "x", "k2").into(),
    ] {
        let answer = fixture.ask(STRANGER, request).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_TASK_UNKNOWN);
    }
    assert!(fixture.runner.world().stops.is_empty());
    assert!(fixture.runner.world().sends.is_empty());
}

#[tokio::test]
async fn the_list_has_only_the_tasks_of_the_client_newest_first() {
    let fixture = Fixture::new();
    let first = fixture.finished("k1").await;
    fixture.clock.advance(Duration::from_secs(1));
    let second = fixture.finished("k2").await;
    fixture.clock.advance(Duration::from_secs(1));
    let foreign = fixture.ask(STRANGER, start(HOME, "x", "k1")).await;
    let foreign = state_of(&foreign).0;
    let all = listed(fixture.ask(CLIENT, ListTasks::default()).await);
    let ids: Vec<&str> = all.iter().map(|task| task.task_id.as_str()).collect();
    assert_eq!(ids, [second.as_str(), first.as_str()]);
    let one = ListTasks {
        page_size: 1,
        ..ListTasks::default()
    };
    let newest = listed(fixture.ask(CLIENT, one).await);
    assert_eq!(newest.len(), 1);
    assert_eq!(newest[0].task_id, second);
    fixture.runner.set(Activity::Finished, None);
    let theirs = listed(fixture.ask(STRANGER, ListTasks::default()).await);
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0].task_id, foreign);
    assert_eq!(theirs[0].state, TaskState::TASK_STATE_FINISHED);
}

#[tokio::test]
async fn the_list_is_never_longer_than_the_contract_allows() {
    let fixture = Fixture::new();
    for number in 0..=MAX_LIST_ENTRIES {
        fixture.finished(&format!("k{number}")).await;
        fixture.clock.advance(DAY);
    }
    for page_size in [0, u32::MAX] {
        let request = ListTasks {
            page_size,
            ..ListTasks::default()
        };
        let tasks = listed(fixture.ask(CLIENT, request).await);
        assert!(tasks.len() <= MAX_LIST_ENTRIES && tasks.len() > 20);
    }
}

#[tokio::test]
async fn a_result_of_an_older_turn_is_not_given_for_a_newer_one() {
    let fixture = Fixture::new();
    let id = fixture.finished("k1").await;
    let Response::Result(first) = fixture.ask(CLIENT, result_after(&id, 0)).await else {
        panic!("no result");
    };
    assert_eq!(
        (first.completed_turn, first.text.as_str()),
        (1, "the answer")
    );
    let sent = fixture.ask(CLIENT, send(&id, "more", "k2")).await;
    assert_eq!(turn_of(&sent), 2);
    for activity in [Activity::Running, Activity::Finished] {
        fixture.runner.set(activity, None);
        let Response::Result(second) = fixture.ask(CLIENT, result_after(&id, 1)).await else {
            panic!("no result");
        };
        let is_done = activity == Activity::Finished;
        assert_eq!(second.completed_turn, if is_done { 2 } else { 0 });
        assert_eq!(second.text.is_empty(), !is_done);
    }
    let Response::Result(later) = fixture.ask(CLIENT, result_after(&id, 2)).await else {
        panic!("no result");
    };
    assert_eq!(later.status.state, TaskState::TASK_STATE_RUNNING);
    assert_eq!((later.completed_turn, later.text.as_str()), (0, ""));
}

#[tokio::test]
async fn only_accepted_messages_count_as_turns() {
    let fixture = Fixture::new();
    let id = fixture.finished("k1").await;
    fixture.runner.fail(T3Error::Refused, false);
    let refused = fixture.ask(CLIENT, send(&id, "more", "k2")).await;
    assert_eq!(code(&refused), DenyCode::DENY_CODE_INTERNAL);
    assert_eq!(turn_of(&fixture.ask(CLIENT, status_of(&id)).await), 1);
    let second = fixture.ask(CLIENT, send(&id, "more", "k3")).await;
    let third = fixture.ask(CLIENT, send(&id, "more", "k4")).await;
    assert_eq!((turn_of(&second), turn_of(&third)), (2, 3));
    let again = fixture.ask(CLIENT, send(&id, "more", "k3")).await;
    assert_eq!(turn_of(&again), 2);
    let started = fixture.ask(CLIENT, start(HOME, "do it", "k1")).await;
    assert_eq!(turn_of(&started), 1);
}

#[tokio::test]
async fn a_repeated_start_gives_the_first_answer_and_other_content_a_conflict() {
    let fixture = Fixture::new();
    let first = fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
    fixture.clock.advance(Duration::from_mins(5));
    fixture.runner.set(Activity::Finished, None);
    let again = fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
    assert_eq!(first, again);
    let other = fixture.ask(CLIENT, start(HOME, "do more", "k")).await;
    assert_eq!(code(&other), DenyCode::DENY_CODE_IDEMPOTENCY_CONFLICT);
    assert_eq!(fixture.runner.world().launches.len(), 1);
}

#[tokio::test]
async fn two_tasks_run_at_once_even_when_one_waits() {
    let fixture = Fixture::new();
    fixture.start("k1").await;
    fixture.start("k2").await;
    fixture
        .runner
        .set(Activity::Running, Some(WaitKind::Approval));
    let third = fixture.ask(CLIENT, start(HOME, "x", "k3")).await;
    assert_eq!(code(&third), DenyCode::DENY_CODE_LIMIT_REACHED);
    fixture.runner.set(Activity::Finished, None);
    fixture.start("k3").await;
}

#[tokio::test]
async fn twenty_starts_a_day_count_restarts_too() {
    let fixture = Fixture::new();
    let id = fixture.finished("k0").await;
    for number in 1..STARTS_A_DAY {
        let answer = fixture
            .ask(CLIENT, send(&id, "more", &format!("k{number}")))
            .await;
        state_of(&answer);
        fixture.runner.set(Activity::Finished, None);
    }
    for request in [
        Request::from(start(HOME, "x", "last")),
        send(&id, "x", "last").into(),
    ] {
        let answer = fixture.ask(CLIENT, request).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_LIMIT_REACHED);
        let Response::Denied(denied) = answer else {
            unreachable!()
        };
        assert_eq!(denied.retry_after_s, 24 * 3600 + 1);
    }
    fixture.clock.advance(DAY);
    fixture.start("last").await;
}

#[tokio::test]
async fn nothing_is_sent_while_the_owner_is_asked() {
    let fixture = Fixture::new();
    let id = fixture.start("k").await;
    for (waits, expected) in [
        (WaitKind::Approval, TaskState::TASK_STATE_NEEDS_APPROVAL),
        (WaitKind::Question, TaskState::TASK_STATE_NEEDS_ANSWER),
    ] {
        fixture.runner.set(Activity::Running, Some(waits));
        assert_eq!(fixture.status(&id).await, expected);
        let answer = fixture.ask(CLIENT, send(&id, "yes", "k2")).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER);
    }
    assert!(fixture.runner.world().sends.is_empty());
}

#[tokio::test]
async fn a_task_is_stopped_after_two_hours_and_a_message_opens_a_new_window() {
    let fixture = Fixture::new();
    let id = fixture.start("k").await;
    fixture.tasks.look_after().await.expect("watch");
    fixture.clock.advance(LONGEST_RUN - Duration::from_secs(1));
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_RUNNING);
    fixture
        .clock
        .set_wall_time(std::time::SystemTime::UNIX_EPOCH);
    fixture.clock.advance(Duration::from_secs(1));
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.runner.world().stops.len(), 1);
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_STOPPED);
    fixture.runner.set(Activity::Stopped, None);
    state_of(&fixture.ask(CLIENT, send(&id, "go on", "k2")).await);
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_RUNNING);
}

#[tokio::test]
async fn a_restart_does_not_extend_a_task() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("tasks.db");
    let before = Fixture::with(TaskStore::open(&path).expect("store"));
    let id = before.start("k").await;
    let after = Fixture::with(TaskStore::open(&path).expect("store"));
    after.runner.world().threads.push(running(&id));
    after.clock.advance(LONGEST_RUN);
    after.tasks.look_after().await.expect("watch");
    assert_eq!(after.runner.world().stops.len(), 1);
}

#[tokio::test]
async fn a_stopped_task_stays_stopped() {
    let fixture = Fixture::new();
    let id = fixture.start("k").await;
    for _ in 0..2 {
        let answer = fixture.ask(CLIENT, stop(&id)).await;
        assert_eq!(state_of(&answer).1, TaskState::TASK_STATE_STOPPED);
    }
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_STOPPED);
    assert_eq!(fixture.runner.world().stops.len(), 1);
}

#[tokio::test]
async fn a_launch_without_an_answer_is_found_by_its_request() {
    let fixture = Fixture::new();
    fixture.runner.fail(T3Error::Interrupted, true);
    let id = fixture.start("k").await;
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_RUNNING);
    assert_eq!(fixture.runner.world().launches.len(), 1);
}

#[tokio::test]
async fn a_lost_launch_holds_its_slot_and_is_repeated_only_when_it_is_surely_gone() {
    let fixture = Fixture::new();
    fixture.runner.fail(T3Error::Interrupted, false);
    for _ in 0..2 {
        let answer = fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_APP_UNAVAILABLE);
    }
    assert_eq!(fixture.runner.world().launches.len(), 1);
    assert_eq!(fixture.tasks.store.active().await.expect("active").len(), 1);
    fixture.clock.advance(UNCERTAIN);
    fixture.start("k").await;
    assert_eq!(fixture.runner.world().launches.len(), 2);
    assert_eq!(fixture.tasks.store.active().await.expect("active").len(), 1);
}

#[tokio::test]
async fn the_watch_finds_a_launch_nobody_asks_about() {
    let fixture = Fixture::new();
    fixture.runner.fail(T3Error::Interrupted, false);
    fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
    let lost = fixture.tasks.store.active().await.expect("active");
    fixture.runner.world().threads.push(running(&lost[0].id));
    fixture.tasks.look_after().await.expect("watch");
    fixture.clock.advance(LONGEST_RUN);
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.runner.world().stops.len(), 1);
}

#[tokio::test]
async fn a_refused_launch_costs_nothing() {
    let fixture = Fixture::new();
    for (error, expected) in [
        (T3Error::NotSent, DenyCode::DENY_CODE_APP_UNAVAILABLE),
        (T3Error::Unauthorized, DenyCode::DENY_CODE_APP_UNAVAILABLE),
        (T3Error::Refused, DenyCode::DENY_CODE_INTERNAL),
    ] {
        fixture.runner.fail(error, false);
        let answer = fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
        assert_eq!(code(&answer), expected);
    }
    let usage = fixture.tasks.store.usage(CLIENT, fixture.tasks.now()).await;
    assert_eq!(usage.expect("usage"), super::super::store::Usage::default());
    fixture.start("k").await;
}

#[tokio::test]
async fn a_message_without_an_answer_is_repeated_with_the_same_request() {
    let fixture = Fixture::new();
    let id = fixture.finished("k").await;
    fixture.runner.fail(T3Error::Interrupted, false);
    let lost = fixture.ask(CLIENT, send(&id, "more", "k2")).await;
    assert_eq!(code(&lost), DenyCode::DENY_CODE_APP_UNAVAILABLE);
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_RUNNING);
    state_of(&fixture.ask(CLIENT, send(&id, "more", "k2")).await);
    let sends = fixture.runner.world().sends.clone();
    assert_eq!(sends.len(), 2);
    assert_eq!(sends[0], sends[1]);
}

#[tokio::test]
async fn a_lost_message_is_not_repeated_in_another_session() {
    let fixture = Fixture::new();
    let id = fixture.finished("k").await;
    fixture.runner.fail(T3Error::Interrupted, false);
    fixture.ask(CLIENT, send(&id, "more", "k2")).await;
    fixture.runner.world().session = 1;
    let answer = fixture.ask(CLIENT, send(&id, "more", "k2")).await;
    assert_eq!(code(&answer), DenyCode::DENY_CODE_INTERNAL);
    assert_eq!(fixture.runner.world().sends.len(), 1);
}

#[tokio::test]
async fn a_refused_message_that_began_anyway_stays_supervised() {
    let fixture = Fixture::new();
    let id = fixture.finished("k").await;
    fixture.runner.fail(T3Error::Refused, false);
    let refused = fixture.ask(CLIENT, send(&id, "more", "k2")).await;
    assert_eq!(code(&refused), DenyCode::DENY_CODE_INTERNAL);
    assert!(
        fixture
            .tasks
            .store
            .active()
            .await
            .expect("active")
            .is_empty()
    );
    fixture.runner.fail(T3Error::Refused, true);
    state_of(&fixture.ask(CLIENT, send(&id, "more", "k3")).await);
    assert_eq!(fixture.tasks.store.active().await.expect("active").len(), 1);
}

#[tokio::test]
async fn the_end_of_access_stops_the_tasks_of_that_client_only() {
    let fixture = Fixture::new();
    let ended = fixture.start("k").await;
    let answer = fixture.ask(STRANGER, start(HOME, "do it", "other")).await;
    let kept = state_of(&answer).0;
    fixture.tasks.set_access(clients(&[STRANGER]));
    assert!(fixture.tasks.look_after().await.expect("watch"));
    assert_eq!(fixture.runner.world().stops.len(), 1);
    assert_eq!(fixture.status(&ended).await, TaskState::TASK_STATE_STOPPED);
    let answer = fixture.ask(STRANGER, status_of(&kept)).await;
    assert_eq!(state_of(&answer).1, TaskState::TASK_STATE_RUNNING);
    for request in [
        Request::from(start(HOME, "again", "k2")),
        start(HOME, "do it", "k").into(),
        send(&ended, "go on", "k3").into(),
    ] {
        let answer = fixture.ask(CLIENT, request).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_APP_UNAVAILABLE);
    }
    assert_eq!(fixture.runner.world().launches.len(), 2);
}

#[tokio::test]
async fn a_task_that_waits_for_the_owner_is_stopped_too() {
    let fixture = Fixture::new();
    let id = fixture.start("k").await;
    fixture
        .runner
        .set(Activity::Running, Some(WaitKind::Approval));
    assert_eq!(
        fixture.status(&id).await,
        TaskState::TASK_STATE_NEEDS_APPROVAL
    );
    fixture.tasks.set_access(clients(&[]));
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_STOPPED);
}

#[tokio::test]
async fn an_adapter_that_does_not_know_the_access_stops_and_starts_nothing() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("tasks.db");
    let before = Fixture::with(TaskStore::open(&path).expect("store"));
    let id = before.start("k").await;
    let after = Tasks::new(
        Arc::clone(&before.runner),
        TaskStore::open(&path).expect("store"),
        before.rules.clone(),
        Arc::new(SharedClock(Arc::clone(&before.clock))),
        Metrics::new(),
    );
    assert!(after.look_after().await.expect("watch"));
    assert!(before.runner.world().stops.is_empty());
    let refused = after.start(CLIENT, &start(HOME, "do it", "k2")).await;
    assert!(refused.is_err());
    after.set_access(clients(&[]));
    assert!(after.look_after().await.expect("watch"));
    assert_eq!(before.runner.world().stops.len(), 1);
    assert_eq!(before.status(&id).await, TaskState::TASK_STATE_STOPPED);
}

#[tokio::test]
async fn a_launch_without_an_answer_is_stopped_once_it_is_found() {
    let fixture = Fixture::new();
    fixture.runner.fail(T3Error::Interrupted, false);
    fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
    let lost = fixture.tasks.store.active().await.expect("active");
    fixture.tasks.set_access(clients(&[]));
    assert!(!fixture.tasks.look_after().await.expect("watch"));
    fixture.runner.world().threads.push(running(&lost[0].id));
    assert!(fixture.tasks.look_after().await.expect("watch"));
    assert_eq!(fixture.runner.world().stops.len(), 1);
}

#[tokio::test]
async fn the_watch_reacts_to_the_end_of_access_at_once() {
    let fixture = Fixture::new();
    fixture.start("k").await;
    let runner = Arc::clone(&fixture.runner);
    let tasks = Arc::new(fixture.tasks);
    let watched = Arc::clone(&tasks);
    let watch = tokio::spawn(async move { watched.watch().await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    tasks.set_access(clients(&[]));
    tokio::time::timeout(Duration::from_secs(5), async {
        while runner.world().stops.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("stopped soon");
    watch.abort();
}

fn titled(title: &str, key: &str) -> StartTask {
    StartTask {
        title: title.to_owned(),
        ..start(HOME, "first line\nsecond line", key)
    }
}

fn with_agent(provider: &str, effort: &str, key: &str) -> StartTask {
    let agent = AgentChoice {
        provider: provider.to_owned(),
        effort: effort.to_owned(),
        ..AgentChoice::default()
    };
    StartTask {
        agent: buffa::MessageField::some(agent),
        ..start(HOME, "do it", key)
    }
}

#[tokio::test]
async fn a_client_knows_only_its_own_targets() {
    let fixture = Fixture::new();
    fixture.rules.set(&json!({ "clients": {
        CLIENT: { "targets": { HOME: target("p") } },
        STRANGER: { "targets": { "lab": target("q") } },
    } }));
    let aliases = async |client: &str| {
        let Response::Targets(list) = fixture.ask(client, ListTargets::default()).await else {
            panic!("no targets");
        };
        assert_eq!(list.aliases.len(), list.targets.len());
        list.aliases
    };
    assert_eq!(aliases(CLIENT).await, [HOME]);
    assert_eq!(aliases(STRANGER).await, ["lab"]);
    let unknown = CLIENT.replace('a', "c");
    assert!(aliases(&unknown).await.is_empty());
    fixture
        .tasks
        .set_access(clients(&[CLIENT, STRANGER, &unknown]));
    for (client, alias) in [(CLIENT, "lab"), (STRANGER, HOME), (&unknown, HOME)] {
        let answer = fixture.ask(client, start(alias, "x", "k")).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_TARGET_UNKNOWN);
    }
    assert!(fixture.runner.world().launches.is_empty());
}

#[tokio::test]
async fn each_client_has_its_own_limits() {
    let fixture = Fixture::new();
    let rules = |running: u32, hours: u32| {
        json!({
            "limits": { "running": running, "hours_per_task": hours },
            "targets": { HOME: target("p") },
        })
    };
    let content = json!({ "clients": { CLIENT: rules(1, 1), STRANGER: rules(3, 6) } });
    fixture.rules.set(&content);
    let short = fixture.start("k1").await;
    let second = fixture.ask(CLIENT, start(HOME, "x", "k2")).await;
    assert_eq!(code(&second), DenyCode::DENY_CODE_LIMIT_REACHED);
    for key in ["k1", "k2", "k3"] {
        state_of(&fixture.ask(STRANGER, start(HOME, "x", key)).await);
    }
    fixture.tasks.look_after().await.expect("watch");
    fixture.clock.advance(Duration::from_hours(1));
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.runner.world().stops.len(), 1);
    assert_eq!(fixture.status(&short).await, TaskState::TASK_STATE_STOPPED);
    fixture.clock.advance(Duration::from_hours(5));
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.runner.world().stops.len(), 4);
}

#[tokio::test]
async fn a_changed_or_damaged_list_counts_at_once() {
    let fixture = Fixture::new();
    let id = fixture.finished("k1").await;
    fixture.rules.damage();
    for request in [
        Request::from(ListTargets::default()),
        start(HOME, "x", "k2").into(),
        send(&id, "x", "k2").into(),
    ] {
        let answer = fixture.ask(CLIENT, request).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_APP_UNAVAILABLE);
    }
    let mut narrow = target("p");
    narrow["mode"] = json!("auto-accept-edits");
    for targets in [
        json!({}),
        json!({ HOME: target("q") }),
        json!({ HOME: narrow }),
    ] {
        fixture
            .rules
            .set(&json!({ "clients": { CLIENT: { "targets": targets } } }));
        let answer = fixture.ask(CLIENT, send(&id, "x", "k2")).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_TARGET_UNKNOWN);
    }
    assert!(fixture.runner.world().sends.is_empty());
    assert_eq!(fixture.status(&id).await, TaskState::TASK_STATE_FINISHED);
    fixture.rules.set(&list_for_both());
    state_of(&fixture.ask(CLIENT, send(&id, "x", "k2")).await);
}

#[tokio::test]
async fn a_thread_with_full_access_gets_no_messages() {
    let fixture = Fixture::new();
    let id = fixture.finished("k1").await;
    fixture.runner.world().threads[0].scope.mode = None;
    let answer = fixture.ask(CLIENT, send(&id, "x", "k2")).await;
    assert_eq!(code(&answer), DenyCode::DENY_CODE_TARGET_UNKNOWN);
}

#[tokio::test]
async fn a_damaged_list_does_not_change_the_time_of_a_running_task() {
    let fixture = Fixture::new();
    let limits = json!({ "hours_per_task": 5 });
    let rules = json!({ "limits": limits, "targets": { HOME: target("p") } });
    fixture.rules.set(&json!({ "clients": { CLIENT: rules } }));
    fixture.start("k").await;
    fixture.tasks.look_after().await.expect("watch");
    fixture.rules.damage();
    fixture.clock.advance(Duration::from_hours(4));
    fixture.tasks.look_after().await.expect("watch");
    assert!(fixture.runner.world().stops.is_empty());
    fixture.clock.advance(Duration::from_hours(1));
    fixture.tasks.look_after().await.expect("watch");
    assert_eq!(fixture.runner.world().stops.len(), 1);
}

#[tokio::test]
async fn only_a_listed_agent_starts() {
    let fixture = Fixture::new();
    for (provider, effort) in [("other", ""), ("v", "max"), ("", "max")] {
        let answer = fixture.ask(CLIENT, with_agent(provider, effort, "k")).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_AGENT_NOT_ALLOWED);
    }
    let long = "a".repeat(MAX_AGENT_FIELD_CHARS + 1);
    let answer = fixture.ask(CLIENT, with_agent(&long, "", "k")).await;
    assert_eq!(code(&answer), DenyCode::DENY_CODE_PROTOCOL_VIOLATION);
    state_of(&fixture.ask(CLIENT, with_agent("v", "high", "k")).await);
    let launched = fixture.runner.world().launches[0].clone();
    let effort = Some(("effort".to_owned(), "high".to_owned()));
    assert_eq!((launched.provider.as_str(), launched.effort), ("v", effort));
    let other = fixture.ask(CLIENT, with_agent("v", "low", "k")).await;
    assert_eq!(code(&other), DenyCode::DENY_CODE_IDEMPOTENCY_CONFLICT);
}

#[tokio::test]
async fn a_thread_is_called_as_the_caller_wishes() {
    let fixture = Fixture::new();
    for (number, (given, shown)) in [
        ("Fix  the\nbuild\u{7}", "Fix the build"),
        ("", "first line second line"),
    ]
    .into_iter()
    .enumerate()
    {
        let answer = fixture
            .ask(CLIENT, titled(given, &format!("k{number}")))
            .await;
        state_of(&answer);
        let launched = fixture.runner.world().launches[number].clone();
        assert_eq!(launched.title.expose(), shown);
    }
    let long = "a".repeat(MAX_TASK_TITLE_CHARS + 1);
    let answer = fixture.ask(CLIENT, titled(&long, "k")).await;
    assert_eq!(code(&answer), DenyCode::DENY_CODE_PROTOCOL_VIOLATION);
}

#[tokio::test]
async fn a_launch_lost_with_its_session_is_never_repeated() {
    let fixture = Fixture::new();
    fixture.runner.fail(T3Error::Interrupted, true);
    let runner = &fixture.runner;
    runner.world().session = 1;
    fixture.start("found").await;
    runner.fail(T3Error::Interrupted, false);
    fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
    runner.world().session = 2;
    for _ in 0..2 {
        fixture.clock.advance(UNCERTAIN);
        let answer = fixture.ask(CLIENT, start(HOME, "do it", "k")).await;
        assert_eq!(code(&answer), DenyCode::DENY_CODE_INTERNAL);
    }
    assert_eq!(runner.world().launches.len(), 2);
    let tasks = listed(fixture.ask(CLIENT, ListTasks::default()).await);
    let failed = |task: &&TaskStatus| task.state == TaskState::TASK_STATE_FAILED;
    assert_eq!(tasks.iter().filter(failed).count(), 1);
    fixture.start("k2").await;
}
