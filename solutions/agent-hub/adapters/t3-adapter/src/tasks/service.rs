use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use home_sqlite::SqliteError;
use hub_protocol::adapter::TaskCall;
use hub_protocol::channel::__buffa::oneof::task_request::Request;
use hub_protocol::channel::{
    AgentChoice, DenyCode, GetTaskResult, SendToTask, StartTask, TaskResponse, TaskStatus,
};
use hub_protocol::contract::{
    MAX_AGENT_FIELD_CHARS, MAX_IDEMPOTENCY_KEY_CHARS, MAX_LIST_ENTRIES, MAX_TASK_TEXT_BYTES,
    MAX_TASK_TITLE_CHARS,
};
use hub_protocol::key::ClientId;
use hub_protocol::port::{BootTime, Clock};
use sha2::{Digest as _, Sha256};
use tracing::{info, warn};

use super::access::Access;
use super::allow_list::ChosenAgent;
use super::answer::{Refusal, ended_turn, list, result, status, targets, unfinished};
use super::store::{Call, Phase, Task, TaskStore, UNCERTAIN};
use super::{ClientRules, Limits, Rules, Target, Workspace};
use crate::clock::{millis, unix_ms};
use crate::guard::{TaskHandler, respond};
use crate::metrics::Metrics;
use crate::random;
use crate::t3::{Activity, Launch, Prompt, T3Error, ThreadId, ThreadRunner};

const DAY: Duration = Duration::from_hours(24);
const FALLBACK_TITLE_CHARS: usize = 80;
const WATCH_EVERY: Duration = Duration::from_secs(30);
const STOP_AGAIN: Duration = Duration::from_secs(5);

type Answered<T> = Result<T, Refusal>;

impl From<SqliteError> for Refusal {
    fn from(error: SqliteError) -> Self {
        warn!(%error, "the task store failed");
        Self::new(DenyCode::DENY_CODE_INTERNAL)
    }
}

impl From<T3Error> for Refusal {
    fn from(error: T3Error) -> Self {
        warn!(%error, "T3 Code did not carry out a call");
        match error {
            T3Error::NotSent | T3Error::Unauthorized | T3Error::Interrupted => Self::UNAVAILABLE,
            T3Error::Refused | T3Error::Unexpected => Self::new(DenyCode::DENY_CODE_INTERNAL),
        }
    }
}

#[derive(Debug)]
struct Order {
    client: String,
    key: String,
    digest: [u8; 32],
    prompt: Prompt,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    window_from_ms: i64,
    seen_at: BootTime,
    used: Duration,
    longest: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery {
    Bound,
    Pending,
    Dropped,
    Lost,
}

#[derive(Debug)]
pub struct Tasks<R, L, C> {
    runner: Arc<R>,
    store: TaskStore,
    rules: L,
    clock: Arc<C>,
    metrics: Metrics,
    access: Access,
    admission: tokio::sync::Mutex<()>,
    runs: Mutex<HashMap<String, Run>>,
}

impl<R: ThreadRunner, L: Rules, C: Clock> TaskHandler for Tasks<R, L, C> {
    fn set_access(&self, clients: BTreeSet<String>) {
        self.access.set(clients);
    }

    async fn handle(&self, call: TaskCall) -> TaskResponse {
        let request = call
            .request
            .into_option()
            .and_then(|request| request.request);
        let verb = request.as_ref().map_or("unknown", verb);
        let answer = match ClientId::parse(&call.client_id) {
            Ok(client) => self.dispatch(client.as_str(), request).await,
            Err(_) => Err(Refusal::new(DenyCode::DENY_CODE_PROTOCOL_VIOLATION)),
        };
        let label = answer
            .as_ref()
            .map_or_else(|refusal| refusal.label(), |_| "done");
        self.metrics.task_call(verb, label);
        info!(verb, answer = label, "task call");
        answer.unwrap_or_else(Into::into)
    }
}

const fn verb(request: &Request) -> &'static str {
    match request {
        Request::Targets(_) => "targets",
        Request::Start(_) => "start",
        Request::Status(_) => "status",
        Request::Result(_) => "result",
        Request::Stop(_) => "stop",
        Request::Send(_) => "send",
        Request::List(_) => "list",
    }
}

impl<R: ThreadRunner, L: Rules, C: Clock> Tasks<R, L, C> {
    pub fn new(
        runner: Arc<R>,
        store: TaskStore,
        rules: L,
        clock: Arc<C>,
        metrics: Metrics,
    ) -> Self {
        Self {
            runner,
            store,
            rules,
            clock,
            metrics,
            access: Access::default(),
            admission: tokio::sync::Mutex::new(()),
            runs: Mutex::new(HashMap::new()),
        }
    }

    pub async fn watch(&self) {
        loop {
            let pause = match self.look_after().await {
                Ok(true) => WATCH_EVERY,
                Ok(false) => STOP_AGAIN,
                Err(refusal) => {
                    warn!(
                        reason = refusal.label(),
                        "the running tasks were not checked"
                    );
                    STOP_AGAIN
                }
            };
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = self.access.changed() => {}
            }
        }
    }

    async fn dispatch(&self, client: &str, request: Option<Request>) -> Answered<TaskResponse> {
        match request {
            Some(Request::Targets(_)) => self.rules(client).map(|rules| targets(&rules)),
            Some(Request::Start(start)) => self.start(client, &start).await.map(respond),
            Some(Request::Status(status)) => self.status(client, &status.task_id).await,
            Some(Request::Result(result)) => self.result(client, &result).await,
            Some(Request::Stop(stop)) => self.stop(client, &stop.task_id).await,
            Some(Request::Send(send)) => self.send(client, &send).await.map(respond),
            Some(Request::List(list)) => self.list(client, list.page_size).await,
            None => Err(Refusal::new(DenyCode::DENY_CODE_REQUEST_UNSUPPORTED)),
        }
    }

    async fn start(&self, client: &str, start: &StartTask) -> Answered<TaskStatus> {
        let agent = start.agent.as_option().cloned().unwrap_or_default();
        let title = title(&start.title)?;
        check_agent(&agent)?;
        let mut content = vec!["start", &start.alias, &start.text];
        if title.is_some() {
            content.extend(["title", &start.title]);
        }
        if agent != AgentChoice::default() {
            content.extend(["agent", &agent.provider, &agent.model, &agent.effort]);
        }
        let order = Order::new(client, &start.idempotency_key, &start.text, &content)?;
        let _admission = self.admission.lock().await;
        self.check_access(client)?;
        if let Some(call) = self.repeated(&order).await? {
            if call.answered_at_ms.is_some() {
                return self.first_answer(&call).await;
            }
            let task = self.known(&call.client, &call.task).await?;
            match self.recover(&task).await? {
                Recovery::Bound => return self.first_answer(&call).await,
                Recovery::Pending => return Err(Refusal::UNAVAILABLE),
                Recovery::Lost => return Err(Refusal::new(DenyCode::DENY_CODE_INTERNAL)),
                Recovery::Dropped => {}
            }
        }
        let rules = self.rules(client)?;
        let target = rules
            .targets
            .get(&start.alias)
            .ok_or_else(|| Refusal::new(DenyCode::DENY_CODE_TARGET_UNKNOWN))?;
        let chosen = target
            .choose(&agent)
            .ok_or_else(|| Refusal::new(DenyCode::DENY_CODE_AGENT_NOT_ALLOWED))?;
        self.check_limits(client, rules.limits).await?;
        let title = title.unwrap_or_else(|| title_of(&order.prompt));
        self.launch(&start.alias, target, chosen, title, order)
            .await
    }

    async fn launch(
        &self,
        alias: &str,
        target: &Target,
        agent: ChosenAgent,
        title: Prompt,
        order: Order,
    ) -> Answered<TaskStatus> {
        let now = self.now();
        let id = hex::encode(random::bytes::<16>());
        let task = Task {
            id: id.clone(),
            client: order.client.clone(),
            alias: alias.to_owned(),
            thread: None,
            phase: Phase::Running,
            revision: 0,
            turn: 1,
            window_from_ms: now,
            started_at_ms: now,
            updated_at_ms: now,
        };
        let call = order.call(&task, id.clone(), self.runner.session(), now);
        self.store
            .begin(task.clone(), call.clone(), true, now)
            .await?;
        let launch = Launch {
            project: target.project.clone(),
            title,
            provider: agent.provider,
            model: agent.model,
            effort: agent.effort,
            mode: target.mode,
            own_worktree: target.workspace == Workspace::Worktree,
            prompt: order.prompt,
            request: id.clone(),
        };
        match self.runner.launch(&launch).await {
            Ok(thread) => self.store.bind(&id, &thread, self.now()).await?,
            Err(error @ (T3Error::NotSent | T3Error::Unauthorized)) => {
                self.store.undo_start(&id).await?;
                return Err(error.into());
            }
            Err(error) => {
                if self.recover(&task).await? != Recovery::Bound {
                    if error == T3Error::Refused {
                        self.store.undo_start(&id).await?;
                        return Err(error.into());
                    }
                    return Err(Refusal::UNAVAILABLE);
                }
            }
        }
        self.first_answer(&call).await
    }

    async fn recover(&self, task: &Task) -> Answered<Recovery> {
        if task.phase.is_final() {
            return Ok(Recovery::Lost);
        }
        let current = self.runner.session().ok_or(Refusal::UNAVAILABLE)?;
        let launched_in = self.store.launch_session(&task.id).await?;
        let now = self.now();
        if launched_in != Some(current) {
            warn!(
                task = task.id,
                "a launch without an answer belongs to an earlier session, its thread may be running"
            );
            self.store.lost(&task.id, now).await?;
            return Ok(Recovery::Lost);
        }
        if let Some(thread) = self.runner.find(&task.id).await? {
            self.store.bind(&task.id, &thread, now).await?;
            return Ok(Recovery::Bound);
        }
        if now.saturating_sub(task.window_from_ms) < millis(UNCERTAIN) {
            return Ok(Recovery::Pending);
        }
        warn!(task = task.id, "a launch left no thread and is dropped");
        self.store.undo_start(&task.id).await?;
        Ok(Recovery::Dropped)
    }

    async fn status(&self, client: &str, id: &str) -> Answered<TaskResponse> {
        let task = self.refreshed(self.known(client, id).await?).await?;
        Ok(respond(status(&task)))
    }

    async fn list(&self, client: &str, page_size: u32) -> Answered<TaskResponse> {
        let longest = u32::try_from(MAX_LIST_ENTRIES).unwrap_or(u32::MAX);
        let limit = match page_size {
            0 => longest,
            size => size.min(longest),
        };
        let mut tasks = Vec::new();
        for task in self.store.latest(client, limit).await? {
            tasks.push(self.refreshed(task).await?);
        }
        Ok(list(&tasks))
    }

    async fn result(&self, client: &str, request: &GetTaskResult) -> Answered<TaskResponse> {
        let known = self.known(client, &request.task_id).await?;
        let task = self.refreshed(known).await?;
        if task.phase.is_final() && ended_turn(&task) <= request.after_turn {
            return Ok(unfinished(&task));
        }
        let answer = match &task.thread {
            Some(thread) if task.phase.is_final() => self.runner.answer(thread).await?,
            _ => None,
        };
        Ok(result(&task, answer))
    }

    async fn stop(&self, client: &str, id: &str) -> Answered<TaskResponse> {
        let task = self.known(client, id).await?;
        if task.phase.is_final() {
            return Ok(respond(status(&task)));
        }
        let thread = task.thread.clone().ok_or(Refusal::UNAVAILABLE)?;
        let task = match self.runner.stop(&thread).await {
            Ok(()) => self.store.stopped(id, self.now()).await?,
            Err(T3Error::Refused) => self.refreshed(task).await?,
            Err(error) => return Err(error.into()),
        };
        if !task.phase.is_final() {
            return Err(Refusal::new(DenyCode::DENY_CODE_INTERNAL));
        }
        Ok(respond(status(&task)))
    }

    async fn send(&self, client: &str, send: &SendToTask) -> Answered<TaskStatus> {
        let content = ["send", &send.task_id, &send.text];
        let order = Order::new(client, &send.idempotency_key, &send.text, &content)?;
        let _admission = self.admission.lock().await;
        self.check_access(client)?;
        if let Some(call) = self.repeated(&order).await? {
            return self.repeat_send(&call, &order.prompt).await;
        }
        let known = self.known(client, &send.task_id).await?;
        let thread = known.thread.clone().ok_or(Refusal::UNAVAILABLE)?;
        let limits = self.check_scope(&known, &thread).await?;
        let state = self.runner.state(&thread).await?;
        if Phase::from(state).waits() {
            return Err(Refusal::new(DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER));
        }
        let restarts = known.phase.is_final() || state.activity != Activity::Running;
        if restarts {
            self.store
                .observe(known.clone(), state.into(), state.updated_at_ms, self.now())
                .await?;
            self.check_limits(client, limits).await?;
        }
        let now = self.now();
        let mut task = known.clone();
        task.phase = Phase::Running;
        task.revision += 1;
        task.turn += 1;
        task.updated_at_ms = now;
        if restarts {
            task.window_from_ms = now;
        }
        let request = hex::encode(random::bytes::<16>());
        let call = order.call(&task, request, self.runner.session(), now);
        self.store.begin(task, call.clone(), restarts, now).await?;
        match self
            .runner
            .send(&thread, &order.prompt, &call.request)
            .await
        {
            Ok(()) => {}
            Err(error @ (T3Error::NotSent | T3Error::Unauthorized | T3Error::Refused)) => {
                let began = restarts
                    && error == T3Error::Refused
                    && self.runner.state(&thread).await?.activity == Activity::Running;
                if !began {
                    self.store.undo_send(&call, known).await?;
                    return Err(error.into());
                }
            }
            Err(error) => return Err(uncertain(error)),
        }
        self.store.answered(&call, self.now()).await?;
        self.first_answer(&call).await
    }

    async fn repeat_send(&self, call: &Call, prompt: &Prompt) -> Answered<TaskStatus> {
        if call.answered_at_ms.is_none() {
            let task = self.known(&call.client, &call.task).await?;
            let thread = task.thread.clone().ok_or(Refusal::UNAVAILABLE)?;
            self.check_scope(&task, &thread).await?;
            let recent = self.now().saturating_sub(call.begun_at_ms) < millis(UNCERTAIN);
            if !recent || call.session.is_none() || call.session != self.runner.session() {
                return Err(Refusal::new(DenyCode::DENY_CODE_INTERNAL));
            }
            self.runner
                .send(&thread, prompt, &call.request)
                .await
                .map_err(uncertain)?;
            self.store.answered(call, self.now()).await?;
        }
        self.first_answer(call).await
    }

    async fn repeated(&self, order: &Order) -> Answered<Option<Call>> {
        let call = self.store.call(&order.client, &order.key).await?;
        if call
            .as_ref()
            .is_some_and(|call| call.digest != order.digest)
        {
            return Err(Refusal::new(DenyCode::DENY_CODE_IDEMPOTENCY_CONFLICT));
        }
        Ok(call)
    }

    async fn first_answer(&self, call: &Call) -> Answered<TaskStatus> {
        let mut task = self.known(&call.client, &call.task).await?;
        task.phase = Phase::Running;
        task.updated_at_ms = call.begun_at_ms;
        task.turn = call.turn;
        Ok(status(&task))
    }

    async fn known(&self, client: &str, id: &str) -> Answered<Task> {
        self.store
            .task(client, id)
            .await?
            .ok_or_else(|| Refusal::new(DenyCode::DENY_CODE_TASK_UNKNOWN))
    }

    async fn refreshed(&self, task: Task) -> Answered<Task> {
        let Some(thread) = task.thread.clone().filter(|_| !task.phase.is_final()) else {
            return Ok(task);
        };
        let state = self.runner.state(&thread).await?;
        Ok(self
            .store
            .observe(task, state.into(), state.updated_at_ms, self.now())
            .await?)
    }

    fn check_access(&self, client: &str) -> Answered<()> {
        if self.access.is_open(client) {
            Ok(())
        } else {
            Err(Refusal::UNAVAILABLE)
        }
    }

    fn rules(&self, client: &str) -> Answered<ClientRules> {
        let mut list = self.rules.read().map_err(|error| {
            warn!(%error, "nothing is allowed");
            Refusal::UNAVAILABLE
        })?;
        Ok(list.clients.remove(client).unwrap_or_default())
    }

    async fn check_scope(&self, task: &Task, thread: &ThreadId) -> Answered<Limits> {
        let rules = self.rules(&task.client)?;
        let unknown = || Refusal::new(DenyCode::DENY_CODE_TARGET_UNKNOWN);
        let target = rules.targets.get(&task.alias).ok_or_else(unknown)?;
        let scope = self.runner.scope(thread).await?;
        let within = scope.mode.is_some_and(|mode| mode <= target.mode);
        if !within || scope.project != target.project {
            return Err(unknown());
        }
        Ok(rules.limits)
    }

    async fn check_limits(&self, client: &str, limits: Limits) -> Answered<()> {
        let running = usize::try_from(limits.running).unwrap_or(usize::MAX);
        let starts = usize::try_from(limits.starts_per_day).unwrap_or(usize::MAX);
        let mut usage = self.store.usage(client, self.now()).await?;
        if usage.active >= running {
            for task in self.store.active().await? {
                if task.client == client {
                    self.refreshed(task).await?;
                }
            }
            usage = self.store.usage(client, self.now()).await?;
        }
        if usage.active >= running {
            return Err(Refusal::new(DenyCode::DENY_CODE_LIMIT_REACHED));
        }
        if usage.starts >= starts {
            let free_at = usage.oldest_start_ms.unwrap_or_default() + millis(DAY);
            let wait_s = free_at.saturating_sub(self.now()).max(0) / 1000 + 1;
            return Err(Refusal::later(
                DenyCode::DENY_CODE_LIMIT_REACHED,
                u32::try_from(wait_s).unwrap_or(u32::MAX),
            ));
        }
        Ok(())
    }

    async fn look_after(&self) -> Answered<bool> {
        let active = self.store.active().await?;
        self.forget_runs(&active);
        let rules = self.rules.read();
        if let Err(error) = &rules {
            warn!(%error, "the limits of running tasks stay as they were");
        }
        let mut settled = true;
        for task in active {
            let id = task.id.clone();
            let ended = self.access.is_ended(&task.client);
            let checked = if ended {
                self.end(&task).await
            } else if task.thread.is_some() {
                let longest = rules.as_ref().ok().map(|list| {
                    let client = list.clients.get(&task.client);
                    longest_run(client.map(|rules| rules.limits).unwrap_or_default())
                });
                self.enforce_deadline(task, longest).await
            } else {
                self.recover_idle(&task).await
            };
            if let Err(refusal) = checked {
                warn!(
                    task = id,
                    reason = refusal.label(),
                    "a task was not checked"
                );
                settled &= !ended;
            }
        }
        Ok(settled)
    }

    async fn end(&self, task: &Task) -> Answered<()> {
        let _admission = self.admission.lock().await;
        let mut current = self.store.task(&task.client, &task.id).await?;
        if let Some(lost) = current.take_if(|task| task.thread.is_none()) {
            self.recover(&lost).await?;
            current = self.store.task(&task.client, &task.id).await?;
        }
        let Some(current) = current else {
            return Ok(());
        };
        if current.phase.is_final() || !self.access.is_ended(&task.client) {
            return Ok(());
        }
        if current.thread.is_none() {
            return Err(Refusal::UNAVAILABLE);
        }
        self.halt(&current).await?;
        info!(task = task.id, "the access ended and a task is stopped");
        Ok(())
    }

    async fn recover_idle(&self, task: &Task) -> Answered<()> {
        let Ok(_admission) = self.admission.try_lock() else {
            return Ok(());
        };
        let current = self.known(&task.client, &task.id).await?;
        if current.thread.is_none() {
            self.recover(&current).await?;
        }
        Ok(())
    }

    async fn enforce_deadline(&self, task: Task, longest: Option<Duration>) -> Answered<()> {
        if !self.is_overdue(&task, longest) {
            return self.refreshed(task).await.map(drop);
        }
        self.halt(&task).await?;
        info!(task = task.id, "a task ran too long and is stopped");
        Ok(())
    }

    async fn halt(&self, task: &Task) -> Answered<()> {
        let Some(thread) = task.thread.clone() else {
            return Ok(());
        };
        match self.runner.stop(&thread).await {
            Ok(()) => {}
            Err(T3Error::Refused) => match self.runner.state(&thread).await {
                Ok(state) if !Phase::from(state).is_final() => {
                    return Err(T3Error::Refused.into());
                }
                Ok(_) | Err(T3Error::Refused) => {}
                Err(error) => return Err(error.into()),
            },
            Err(error) => return Err(error.into()),
        }
        self.store.stopped(&task.id, self.now()).await?;
        Ok(())
    }

    fn is_overdue(&self, task: &Task, longest: Option<Duration>) -> bool {
        let now = self.clock.boot_time();
        let mut runs = self.runs.lock().unwrap_or_else(PoisonError::into_inner);
        let mut run = runs
            .get(&task.id)
            .filter(|run| run.window_from_ms == task.window_from_ms)
            .copied()
            .unwrap_or_else(|| {
                let used = self.now().saturating_sub(task.window_from_ms).max(0);
                Run {
                    window_from_ms: task.window_from_ms,
                    seen_at: now,
                    used: Duration::from_millis(used.unsigned_abs()),
                    longest: longest_run(Limits::default()),
                }
            });
        run.longest = longest.unwrap_or(run.longest);
        runs.insert(task.id.clone(), run);
        drop(runs);
        now >= run
            .seen_at
            .saturating_add(run.longest.saturating_sub(run.used))
    }

    fn forget_runs(&self, active: &[Task]) {
        self.runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|id, _| active.iter().any(|task| task.id == *id));
    }

    fn now(&self) -> i64 {
        unix_ms(&*self.clock)
    }
}

impl Order {
    fn new(client: &str, key: &str, text: &str, content: &[&str]) -> Answered<Self> {
        let violation = || Refusal::new(DenyCode::DENY_CODE_PROTOCOL_VIOLATION);
        let key_fits = (1..=MAX_IDEMPOTENCY_KEY_CHARS).contains(&key.len())
            && key.bytes().all(|byte| byte.is_ascii_graphic());
        if !key_fits || text.len() > MAX_TASK_TEXT_BYTES {
            return Err(violation());
        }
        let mut digest = Sha256::new();
        for part in content {
            digest.update(part.len().to_be_bytes());
            digest.update(part);
        }
        Ok(Self {
            client: client.to_owned(),
            key: key.to_owned(),
            digest: digest.finalize().into(),
            prompt: Prompt::new(text).ok_or_else(violation)?,
        })
    }

    fn call(&self, task: &Task, request: String, session: Option<i64>, now: i64) -> Call {
        Call {
            client: self.client.clone(),
            key: self.key.clone(),
            digest: self.digest,
            task: task.id.clone(),
            request,
            turn: task.turn,
            session,
            begun_at_ms: now,
            answered_at_ms: None,
        }
    }
}

fn uncertain(error: T3Error) -> Refusal {
    warn!(%error, "a message may or may not have arrived");
    Refusal::UNAVAILABLE
}

fn longest_run(limits: Limits) -> Duration {
    Duration::from_hours(limits.hours_per_task.into())
}

fn title(given: &str) -> Answered<Option<Prompt>> {
    if given.chars().count() > MAX_TASK_TITLE_CHARS {
        return Err(Refusal::new(DenyCode::DENY_CODE_PROTOCOL_VIOLATION));
    }
    Ok(Prompt::new(&one_line(given)))
}

fn title_of(prompt: &Prompt) -> Prompt {
    let line: String = one_line(prompt.expose())
        .chars()
        .take(FALLBACK_TITLE_CHARS)
        .collect();
    Prompt::new(&line).unwrap_or_else(|| prompt.clone())
}

fn one_line(text: &str) -> String {
    text.split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn check_agent(agent: &AgentChoice) -> Answered<()> {
    let fits = |text: &String| text.len() <= MAX_AGENT_FIELD_CHARS;
    if [&agent.provider, &agent.model, &agent.effort]
        .into_iter()
        .all(fits)
    {
        Ok(())
    } else {
        Err(Refusal::new(DenyCode::DENY_CODE_PROTOCOL_VIOLATION))
    }
}

#[cfg(test)]
mod tests;
