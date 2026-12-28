use std::fmt::Write as _;
use std::sync::Arc;

use rand::Rng as _;
use serde::Serialize;
use serde_json::{Value, json};

use agent_work::{ListWork, StartWork, WorkList};

use crate::agents;
use crate::spawn::{ResolveError, Resolver, SpawnAction};

use super::{
    Annotations, BoxFuture, Deps, ToolGroup, ToolOutcome, ToolSpec, empty_schema, failure, respond,
};

pub const PENDING_KEY: &str = "agents.spawn";

pub const MAX_TASK_RUNES: usize = 2000;

pub struct AgentReadGroup {
    deps: Arc<Deps>,
}

impl AgentReadGroup {
    #[must_use]
    pub fn new(deps: Arc<Deps>) -> Self {
        Self { deps }
    }
}

impl ToolGroup for AgentReadGroup {
    fn name(&self) -> &'static str {
        "agents.read"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "agent_status",
            description: "Short summary of the running agent threads that the assistant started. Returns a short Russian speech line plus structured thread details.",
            input_schema: empty_schema(),
            annotations: Annotations::read_only(),
        }]
    }

    fn call<'a>(
        &'a self,
        name: &'a str,
        _arguments: Value,
    ) -> BoxFuture<'a, Result<ToolOutcome, String>> {
        Box::pin(async move {
            match name {
                "agent_status" => Ok(agent_status(&self.deps).await),
                other => Err(format!("unknown tool {other:?}")),
            }
        })
    }
}

pub struct AgentActGroup {
    deps: Arc<Deps>,
}

impl AgentActGroup {
    #[must_use]
    pub fn new(deps: Arc<Deps>) -> Self {
        Self { deps }
    }
}

impl ToolGroup for AgentActGroup {
    fn name(&self) -> &'static str {
        "agents.act"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: "agent_prepare_spawn",
                description: "Validate that an agent may be started in one project and store exactly one pending spawn for 90 seconds. Project is resolved by spoken name or alias among the projects open to the assistant; model and reasoning level must be offered by the project. Nothing is started yet: returns a short Russian confirmation question.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "project": {"type": "string", "description": "spoken project name or alias"},
                        "model": {"type": "string", "description": "optional agent or model as the owner said it"},
                        "effort": {"type": "string", "description": "optional reasoning level as the owner said it"},
                        "task": {"type": "string", "description": "task text for the agent"},
                    },
                    "required": ["project", "task"],
                }),
                annotations: Annotations::destructive(),
            },
            ToolSpec {
                name: "agent_confirm",
                description: "Start the agent prepared by agent_prepare_spawn. Takes no arguments, uses the stored idempotency key, and turns on agent conversation mode for the created thread.",
                input_schema: empty_schema(),
                annotations: Annotations::destructive(),
            },
            ToolSpec {
                name: "agent_cancel",
                description: "Drop the pending agent spawn without starting it.",
                input_schema: empty_schema(),
                annotations: Annotations::destructive(),
            },
        ]
    }

    fn call<'a>(
        &'a self,
        name: &'a str,
        arguments: Value,
    ) -> BoxFuture<'a, Result<ToolOutcome, String>> {
        Box::pin(async move {
            match name {
                "agent_prepare_spawn" => Ok(prepare_spawn(&self.deps, arguments).await),
                "agent_confirm" => Ok(confirm(&self.deps).await),
                "agent_cancel" => Ok(cancel(&self.deps)),
                other => Err(format!("unknown tool {other:?}")),
            }
        })
    }
}

#[derive(Debug, Serialize)]
struct StatusDetail {
    threads: Vec<agents::Thread>,
    total: usize,
}

#[derive(Debug, Serialize)]
struct ErrorDetail {
    code: String,
}

async fn agent_status(deps: &Deps) -> ToolOutcome {
    let Some(work) = &deps.agent_work else {
        return failure(agents::SPEECH_NOT_READY, None::<Value>);
    };
    let query = ListWork {
        limit: 20,
        recent_hours: None,
    };
    let mut threads = match agents::threads(work.as_ref(), query).await {
        Ok(threads) => threads,
        Err(error) => {
            return failure(error.message, Some(ErrorDetail { code: error.code }));
        }
    };
    threads.retain(agents::is_active);
    let total = threads.len();
    respond(
        status_speech(&threads),
        Some(StatusDetail { threads, total }),
    )
}

fn status_speech(threads: &[agents::Thread]) -> String {
    if threads.is_empty() {
        return "Работающих тредов нет.".to_owned();
    }
    let names: Vec<&str> = threads
        .iter()
        .take(2)
        .map(|thread| {
            if thread.title.is_empty() {
                thread.id.as_str()
            } else {
                thread.title.as_str()
            }
        })
        .collect();
    let mut speech = format!("Работают {} тредов: {}", threads.len(), names.join(", "));
    if threads.len() > names.len() {
        speech.push_str(" и другие");
    }
    speech.push('.');
    speech
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct PrepareDetail {
    allowed: bool,
    project: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    provider: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    effort: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    task: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    expires_at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    reason: String,
}

impl PrepareDetail {
    fn refused(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            ..Self::default()
        }
    }
}

struct Order<'a> {
    spoken: &'a str,
    model: &'a str,
    effort: &'a str,
    task: &'a str,
    prompt: String,
}

fn refused(speech: impl Into<String>, reason: impl Into<String>) -> ToolOutcome {
    failure(speech, Some(PrepareDetail::refused(reason)))
}

async fn plan(
    work: &dyn WorkList,
    resolver: &Resolver,
    order: Order<'_>,
) -> Result<SpawnAction, ToolOutcome> {
    let targets = work
        .targets()
        .await
        .map_err(|error| refused(error.message, error.code))?;
    let target = resolver.target(&targets, order.spoken).map_err(|error| {
        let names: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
        refused(resolve_speech(error, &names), error.to_string())
    })?;
    let agent = resolver
        .agent(target, order.model, order.effort)
        .map_err(|error| refused(resolve_speech(error, &[]), error.to_string()))?;
    Ok(SpawnAction {
        project: target.name.clone(),
        work: StartWork {
            target: Some(target.id.clone()),
            agent,
            title: Some(shorten(order.task, 60)),
            text: order.prompt,
            idempotency_key: new_idempotency_key(),
        },
    })
}

async fn prepare_spawn(deps: &Deps, arguments: Value) -> ToolOutcome {
    let input: SpawnInput = serde_json::from_value(arguments).unwrap_or_default();
    let (Some(resolver), Some(work)) = (&deps.agent_names, &deps.agent_work) else {
        return failure(agents::SPEECH_NOT_READY, None::<Value>);
    };

    let task = input.task.trim().to_owned();
    if task.is_empty() {
        return failure(
            "Пустая задача для агента.",
            Some(PrepareDetail::refused("empty task")),
        );
    }
    if task.chars().count() > MAX_TASK_RUNES {
        return failure(
            format!("Задача длиннее {MAX_TASK_RUNES} символов."),
            Some(PrepareDetail::refused("task too long")),
        );
    }
    let Ok(prompt) = resolver.worker_prompt(&task) else {
        return failure(
            "Задача вместе с правилами слишком длинная.",
            Some(PrepareDetail::refused("prompt too long")),
        );
    };
    let spoken = input.project.trim();
    if spoken.is_empty() {
        return failure(
            "Не указан проект.",
            Some(PrepareDetail::refused("empty project")),
        );
    }

    let order = Order {
        spoken,
        model: &input.model,
        effort: &input.effort,
        task: &task,
        prompt,
    };
    let action = match plan(work.as_ref(), resolver, order).await {
        Ok(action) => action,
        Err(outcome) => return outcome,
    };
    let created_at = deps.pending_spawn.put(PENDING_KEY, action.clone());
    let ttl = i128::try_from(deps.pending_spawn.ttl().as_nanos()).unwrap_or(i128::MAX);
    let expires_at =
        jiff::Timestamp::from_nanosecond(created_at.as_nanosecond().saturating_add(ttl))
            .unwrap_or(jiff::Timestamp::MAX);
    tracing::info!(
        event = "action_prepared",
        action = "agent_spawn",
        target = target_id(&action),
        provider = action.work.agent.provider.as_deref().unwrap_or_default(),
        model = action.work.agent.model.as_deref().unwrap_or_default(),
        "agent spawn prepared"
    );
    let speech = format!(
        "Запустить агента в {}: {}. Подтверждаете?",
        action.project,
        shorten(&task, 90)
    );
    respond(
        speech,
        Some(PrepareDetail {
            allowed: true,
            project: action.project,
            provider: action.work.agent.provider.unwrap_or_default(),
            model: action.work.agent.model.unwrap_or_default(),
            effort: action.work.agent.effort.unwrap_or_default(),
            task,
            expires_at: expires_at.to_string(),
            ..PrepareDetail::default()
        }),
    )
}

#[derive(Debug, Default, serde::Deserialize)]
struct SpawnInput {
    #[serde(default)]
    project: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    effort: String,
    #[serde(default)]
    task: String,
}

fn resolve_speech(error: ResolveError, names: &[&str]) -> String {
    let speech = match error {
        ResolveError::TargetNotFound => "Не нашёл такой проект.",
        ResolveError::TargetAmbiguous => "Подходит несколько проектов.",
        ResolveError::ModelNotFound => "Эта модель недоступна.",
        ResolveError::EffortNotSupported => "Этот уровень усилия недоступен.",
    };
    let lists_projects = matches!(
        error,
        ResolveError::TargetNotFound | ResolveError::TargetAmbiguous
    );
    if lists_projects && !names.is_empty() {
        format!("{speech} Есть: {}.", names.join(", "))
    } else {
        speech.to_owned()
    }
}

fn target_id(action: &SpawnAction) -> &str {
    action.work.target.as_deref().unwrap_or_default()
}

fn shorten(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    let runes: Vec<char> = trimmed.chars().collect();
    if runes.len() <= limit {
        return trimmed.to_owned();
    }
    let head: String = runes[..limit.saturating_sub(1)].iter().collect();
    format!("{}…", head.trim())
}

fn new_idempotency_key() -> String {
    let mut buffer = [0u8; 16];
    rand::rng().fill_bytes(&mut buffer);
    let mut key = String::with_capacity(8 + 32);
    key.push_str("agent-spawn-");
    for byte in buffer {
        let _ = write!(key, "{byte:02x}");
    }
    key
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmDetail {
    started: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    thread_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    project: String,
    #[serde(skip_serializing_if = "is_false")]
    idempotent: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
}

async fn confirm(deps: &Deps) -> ToolOutcome {
    let Some(work) = &deps.agent_work else {
        return failure(agents::SPEECH_NOT_READY, None::<Value>);
    };
    let action: Option<SpawnAction> = deps.pending_spawn.take(PENDING_KEY);
    let Some(action) = action else {
        return respond(
            "Нет отложенного запуска.",
            Some(ConfirmDetail {
                reason: "no pending spawn".to_owned(),
                ..ConfirmDetail::default()
            }),
        );
    };
    let result = match work.start(action.work.clone()).await {
        Ok(result) => result,
        Err(error) => {
            let code = error.code.clone();
            deps.audit(
                "agent_spawn",
                target_id(&action),
                &format!("failure:{code}"),
            );
            return failure(
                error.message,
                Some(ConfirmDetail {
                    project: action.project,
                    error: code,
                    ..ConfirmDetail::default()
                }),
            );
        }
    };
    if result.id.is_empty() {
        deps.audit("agent_spawn", target_id(&action), "failure:empty thread id");
        return failure(
            agents::SPEECH_UNAVAILABLE,
            Some(ConfirmDetail {
                project: action.project,
                error: "empty thread id".to_owned(),
                ..ConfirmDetail::default()
            }),
        );
    }
    deps.agent_mode.enter(&result.id);
    deps.audit("agent_spawn", target_id(&action), "success");
    respond(
        "Запустил агента. Теперь это режим агента.",
        Some(ConfirmDetail {
            started: true,
            thread_id: result.id,
            project: action.project,
            idempotent: result.repeated,
            ..ConfirmDetail::default()
        }),
    )
}

#[derive(Debug, Default, Serialize)]
struct CancelDetail {
    cancelled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    project: String,
}

fn cancel(deps: &Deps) -> ToolOutcome {
    let action: Option<SpawnAction> = deps.pending_spawn.peek(PENDING_KEY);
    deps.pending_spawn.clear(PENDING_KEY);
    match action {
        Some(action) => {
            deps.audit("agent_spawn", target_id(&action), "cancelled");
            respond(
                "Отменил запуск агента.",
                Some(CancelDetail {
                    cancelled: true,
                    project: action.project,
                }),
            )
        }
        None => respond("Нечего отменять.", Some(CancelDetail::default())),
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use agent_work::{
        AgentChoice, AgentOption, AgentWork, SendWork, Sent, StartWork, Started, Target, WorkError,
        WorkFuture, WorkResult, WorkStatus,
    };

    use super::*;
    #[derive(Default)]
    struct FakeHub(Mutex<Vec<StartWork>>);

    fn no<T: Send + 'static>() -> WorkFuture<'static, T> {
        Box::pin(async { Err(WorkError::new("unused", "unused")) })
    }

    impl AgentWork for FakeHub {
        fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
            let lab = Target {
                id: "lab".to_owned(),
                name: "lab".to_owned(),
                agents: vec![AgentOption {
                    provider: "runner".to_owned(),
                    model: "model-x".to_owned(),
                    efforts: vec!["low".to_owned()],
                }],
            };
            Box::pin(async { Ok(vec![lab]) })
        }
        fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
            self.0.lock().expect("starts").push(request);
            let started = Started {
                id: "task-1".to_owned(),
                repeated: false,
                detail: Value::Null,
            };
            Box::pin(async { Ok(started) })
        }
        fn status<'a>(&'a self, _: &'a str) -> WorkFuture<'a, WorkStatus> {
            no()
        }
        fn result<'a>(&'a self, _: &'a str, _: i64) -> WorkFuture<'a, WorkResult> {
            no()
        }
        fn send(&self, _: SendWork) -> WorkFuture<'_, Sent> {
            no()
        }
        fn stop<'a>(&'a self, _: &'a str) -> WorkFuture<'a, Value> {
            no()
        }
    }

    impl WorkList for FakeHub {
        fn list(&self, _: ListWork) -> WorkFuture<'_, Value> {
            Box::pin(async {
                Ok(json!({ "threads": [
                    { "threadId": "a", "project": "lab", "status": "running", "title": "Fix" },
                    { "threadId": "b", "project": "lab", "status": "waiting_input" },
                    { "threadId": "c", "project": "lab", "status": "idle" },
                ] }))
            })
        }
    }

    fn field(outcome: ToolOutcome, name: &str) -> Value {
        let details = outcome.details.expect("details");
        let details: Value = serde_json::from_str(&details).expect("json");
        details[name].clone()
    }

    #[tokio::test]
    async fn an_unconfigured_gateway_says_so() {
        let deps = crate::system::tests::empty_deps();
        let task = json!({"project": "lab", "task": "fix"});
        for outcome in [agent_status(&deps).await, prepare_spawn(&deps, task).await] {
            assert_eq!(outcome.speech, agents::SPEECH_NOT_READY);
        }
    }

    #[tokio::test]
    async fn the_assistant_plans_starts_and_lists() {
        let hub = Arc::new(FakeHub::default());
        let names = "targets: [{id: lab, aliases: [station lab]}]\nprompt_rules: no deploys";
        let deps = Deps {
            agent_names: Some(Arc::new(Resolver::parse(names.as_bytes()).expect("names"))),
            agent_work: Some(hub.clone()),
            ..crate::system::tests::empty_deps()
        };
        for wrong in [
            json!({"project": "garden", "task": "fix"}),
            json!({"project": "lab", "task": "fix", "model": "model-y"}),
            json!({"project": "lab", "task": "fix", "effort": "high"}),
        ] {
            assert_eq!(field(prepare_spawn(&deps, wrong).await, "allowed"), false);
        }
        let order = json!({"project": "station lab", "task": "fix it"});
        assert_eq!(field(prepare_spawn(&deps, order).await, "allowed"), true);
        assert!(hub.0.lock().expect("starts").is_empty());
        assert_eq!(field(confirm(&deps).await, "started"), true);
        let status = agent_status(&deps).await;
        assert_eq!(status.speech, "Работают 2 тредов: Fix, lab.");
        assert_eq!(field(status, "total"), 2);
        assert_eq!(deps.agent_mode.active().as_deref(), Some("task-1"));
        let starts = hub.0.lock().expect("starts").clone();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].target.as_deref(), Some("lab"));
        assert_eq!(starts[0].agent, AgentChoice::default());
        assert_eq!(starts[0].text, "fix it\n\nno deploys");
        let order = json!({"project": "lab", "task": "fix it", "model": "Model X"});
        assert_eq!(field(prepare_spawn(&deps, order).await, "model"), "model-x");
        assert_eq!(field(confirm(&deps).await, "started"), true);
        let chosen = hub.0.lock().expect("starts").pop().expect("start").agent;
        assert_eq!(chosen.provider.as_deref(), Some("runner"));
    }
}
