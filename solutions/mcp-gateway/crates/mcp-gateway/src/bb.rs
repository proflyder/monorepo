use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use agent_work::{AgentChoice, StartWork};
use bb_targets::{BbTargets, NotOffered, Offer, Project, PromptTooLong, Wish};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ssh::{Answer, SshRunner};

pub type BbFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub const SPEECH_UNAVAILABLE: &str = "Сервер агентов недоступен.";
pub const SPEECH_NOT_READY: &str = "Сервер агентов не настроен.";

pub const PROFILE_PERSONAL: &str = "personal";

pub const DEFAULT_PROVIDER: &str = "claude-code";

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

pub mod method {
    pub const TARGETS: &str = "targets";
    pub const STATUS: &str = "status";
    pub const VALIDATE_SPAWN: &str = "validate_spawn";
    pub const SPAWN: &str = "spawn";
    pub const SEND: &str = "send";
    pub const TURN_RESULT: &str = "turn_result";
    pub const STOP: &str = "stop";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: String,
    pub speech: String,
}

impl Error {
    #[must_use]
    pub fn new(code: impl Into<String>, speech: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            speech: speech.into(),
        }
    }

    #[must_use]
    pub fn unavailable() -> Self {
        Self::new("bridge_error", SPEECH_UNAVAILABLE)
    }

    #[must_use]
    pub fn undecodable() -> Self {
        Self::new("decode_error", SPEECH_UNAVAILABLE)
    }

    #[must_use]
    pub fn thread_not_found() -> Self {
        Self::new("thread_not_found", "Такой тред не найден.")
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "bb: {}: {}", self.code, self.speech)
    }
}

impl std::error::Error for Error {}

#[must_use]
pub fn speech_for_error(error: &Error) -> &str {
    if error.speech.is_empty() {
        SPEECH_UNAVAILABLE
    } else {
        &error.speech
    }
}

pub trait Runner: Send + Sync {
    fn run<'a>(&'a self, payload: &'a [u8]) -> BbFuture<'a, Result<Answer, crate::ssh::Error>>;
}

impl Runner for SshRunner {
    fn run<'a>(&'a self, payload: &'a [u8]) -> BbFuture<'a, Result<Answer, crate::ssh::Error>> {
        Box::pin(Self::run(self, payload))
    }
}

pub struct Dispatcher {
    runner: Arc<dyn Runner>,
    timeout: Duration,
}

impl Dispatcher {
    #[must_use]
    pub fn new(runner: Arc<dyn Runner>, timeout: Duration) -> Self {
        Self {
            runner,
            timeout: if timeout.is_zero() {
                DEFAULT_TIMEOUT
            } else {
                timeout
            },
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        let payload = serde_json::to_vec(&json!({"method": method, "params": params}))
            .map_err(|_| Error::new("invalid_request", "Некорректный запрос."))?;
        let answer = match tokio::time::timeout(self.timeout, self.runner.run(&payload)).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(error)) => {
                tracing::warn!(
                    method,
                    kind = "ssh",
                    class = error.class().as_str(),
                    "bb call failed"
                );
                return Err(Error::unavailable());
            }
            Err(_) => {
                tracing::warn!(method, kind = "timeout", "bb call failed");
                return Err(Error::new("timeout", SPEECH_UNAVAILABLE));
            }
        };
        let parsed: Value = serde_json::from_slice(&answer.stdout).map_err(|error| {
            tracing::warn!(
                method,
                kind = "decode",
                category = ?error.classify(),
                line = error.line(),
                column = error.column(),
                exit_code = ?answer.exit_code,
                "bb call failed"
            );
            Error::undecodable()
        })?;
        let ok = parsed.get("ok").and_then(Value::as_bool).unwrap_or(false);
        if !ok || answer.exit_code.unwrap_or(0) != 0 {
            let code = parsed
                .get("code")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or("bridge_error");
            tracing::warn!(method, kind = "refused", code, "bb call failed");
            let speech = parsed
                .get("speech")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or(SPEECH_UNAVAILABLE);
            return Err(Error::new(code, speech));
        }
        Ok(parsed.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn decode<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T, Error> {
        let raw = self.call(method, params).await?;
        serde_path_to_error::deserialize(raw).map_err(|error| {
            tracing::warn!(
                method,
                kind = "decode",
                category = ?error.inner().classify(),
                path = %error.path(),
                "bb call failed"
            );
            Error::undecodable()
        })
    }
}

pub trait BbApi: Send + Sync {
    fn configured(&self) -> bool {
        true
    }
    fn targets(&self) -> BbFuture<'_, Result<Targets, Error>>;
    fn status(&self, query: StatusQuery) -> BbFuture<'_, Result<StatusResult, Error>>;
    fn validate_spawn(&self, request: SpawnRequest) -> BbFuture<'_, Result<(), Error>>;
    fn spawn(&self, request: SpawnRequest) -> BbFuture<'_, Result<SpawnResult, Error>>;
    fn send(&self, request: SendRequest) -> BbFuture<'_, Result<SendResult, Error>>;
    fn turn_result(
        &self,
        request: TurnResultRequest,
    ) -> BbFuture<'_, Result<TurnResultResult, Error>>;
    fn stop<'a>(&'a self, thread_id: &'a str) -> BbFuture<'a, Result<Value, Error>>;
}

impl BbApi for Dispatcher {
    fn targets(&self) -> BbFuture<'_, Result<Targets, Error>> {
        Box::pin(async move { self.decode(method::TARGETS, json!({})).await })
    }

    fn status(&self, query: StatusQuery) -> BbFuture<'_, Result<StatusResult, Error>> {
        Box::pin(async move {
            let params = serde_json::to_value(query)
                .map_err(|_| Error::new("invalid_request", "Некорректный запрос."))?;
            self.decode(method::STATUS, params).await
        })
    }

    fn validate_spawn(&self, request: SpawnRequest) -> BbFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let params = serde_json::to_value(request.target())
                .map_err(|_| Error::new("invalid_request", "Некорректный запрос."))?;
            let _: Value = self.decode(method::VALIDATE_SPAWN, params).await?;
            Ok(())
        })
    }

    fn spawn(&self, request: SpawnRequest) -> BbFuture<'_, Result<SpawnResult, Error>> {
        Box::pin(async move {
            let params = serde_json::to_value(request)
                .map_err(|_| Error::new("invalid_request", "Некорректный запрос."))?;
            self.decode(method::SPAWN, params).await
        })
    }

    fn send(&self, request: SendRequest) -> BbFuture<'_, Result<SendResult, Error>> {
        Box::pin(async move {
            let params = serde_json::to_value(request)
                .map_err(|_| Error::new("invalid_request", "Некорректный запрос."))?;
            self.decode(method::SEND, params).await
        })
    }

    fn turn_result(
        &self,
        request: TurnResultRequest,
    ) -> BbFuture<'_, Result<TurnResultResult, Error>> {
        Box::pin(async move {
            let params = serde_json::to_value(request)
                .map_err(|_| Error::new("invalid_request", "Некорректный запрос."))?;
            self.decode(method::TURN_RESULT, params).await
        })
    }

    fn stop<'a>(&'a self, thread_id: &'a str) -> BbFuture<'a, Result<Value, Error>> {
        Box::pin(self.call(method::STOP, json!({ "threadId": thread_id })))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Targets {
    #[serde(default)]
    pub projects: Vec<Target>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub policy: Policy,
    #[serde(default)]
    pub machine: Option<Machine>,
    #[serde(default)]
    pub providers: Vec<Provider>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    #[serde(default)]
    pub providers: Option<Vec<String>>,
    #[serde(default)]
    pub machines: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    #[serde(default)]
    pub host_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub online: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    #[serde(default)]
    pub provider_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub models: Vec<Model>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default, deserialize_with = "text_or_null")]
    pub default_reasoning_level: String,
    #[serde(default)]
    pub reasoning_levels: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnRequest {
    pub profile: String,
    pub project_id: String,
    pub provider_id: String,
    pub model: String,
    pub reasoning_level: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnTarget {
    profile: String,
    project_id: String,
    provider_id: String,
    model: String,
    reasoning_level: String,
}

impl SpawnRequest {
    #[must_use]
    pub fn target(&self) -> SpawnTarget {
        SpawnTarget {
            profile: self.profile.clone(),
            project_id: self.project_id.clone(),
            provider_id: self.provider_id.clone(),
            model: self.model.clone(),
            reasoning_level: self.reasoning_level.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnResult {
    #[serde(default)]
    pub thread_id: String,
    #[serde(default)]
    pub idempotent: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRequest {
    pub thread_id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    #[serde(default)]
    pub thread_id: String,
    #[serde(default)]
    pub after_seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnResultRequest {
    pub thread_id: String,
    pub after_seq: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnResultResult {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub spoken: Option<String>,
    #[serde(default, deserialize_with = "text_or_null")]
    pub text: String,
    #[serde(default)]
    pub thread_id: String,
    #[serde(default)]
    pub request_seq: Option<i64>,
    #[serde(default)]
    pub completed_seq: Option<i64>,
    #[serde(default)]
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusQuery {
    pub limit: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent_hours: Option<u32>,
}

impl StatusQuery {
    #[must_use]
    pub fn personal(limit: usize) -> Self {
        Self {
            limit,
            profile: Some(PROFILE_PERSONAL.to_owned()),
            recent_hours: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    #[serde(default, alias = "threadId", deserialize_with = "text_or_null")]
    pub id: String,
    #[serde(default, deserialize_with = "text_or_null")]
    pub title: String,
    #[serde(default, alias = "projectName", deserialize_with = "text_or_null")]
    pub project: String,
    #[serde(default, deserialize_with = "text_or_null")]
    pub project_id: String,
    #[serde(default, deserialize_with = "text_or_null")]
    pub profile: String,
    #[serde(default, deserialize_with = "text_or_null")]
    pub status: String,
    #[serde(default)]
    pub runtime_seconds: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

fn text_or_null<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusResult {
    #[serde(default)]
    pub threads: Vec<Thread>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpawnAction {
    pub project: String,
    pub project_id: String,
    pub provider_id: String,
    pub model: String,
    pub reasoning_level: String,
    pub title: String,
    pub prompt: String,
    pub idempotency_key: String,
}

impl SpawnAction {
    #[must_use]
    pub fn request(&self) -> SpawnRequest {
        self.start().into()
    }

    #[must_use]
    pub fn start(&self) -> StartWork {
        let chosen = |value: &String| Some(value.clone()).filter(|value| !value.is_empty());
        StartWork {
            target: Some(self.project_id.clone()),
            agent: AgentChoice {
                provider: chosen(&self.provider_id),
                model: chosen(&self.model),
                effort: chosen(&self.reasoning_level),
                machine: None,
            },
            title: Some(self.title.clone()),
            text: self.prompt.clone(),
            idempotency_key: self.idempotency_key.clone(),
        }
    }
}

pub use bb_targets::{TargetEntry, normalize};

#[derive(Debug, Clone, Default)]
pub struct BbResolver {
    names: BbTargets,
    default_provider: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveError {
    TargetNotFound,
    TargetAmbiguous,
    ProviderUnavailable,
    ModelNotFound,
    EffortNotSupported,
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::TargetNotFound => "bb: target not found",
            Self::TargetAmbiguous => "bb: target ambiguous",
            Self::ProviderUnavailable => "bb: provider unavailable",
            Self::ModelNotFound => "bb: model not found",
            Self::EffortNotSupported => "bb: reasoning level not supported",
        })
    }
}

impl std::error::Error for ResolveError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolution {
    pub project: String,
    pub project_id: String,
    pub provider_id: String,
    pub model: String,
    pub effort: String,
    pub title_prefix: String,
}

fn unresolved(refusal: &bb_targets::Refusal) -> ResolveError {
    if refusal.ambiguous {
        ResolveError::TargetAmbiguous
    } else {
        ResolveError::TargetNotFound
    }
}

impl BbResolver {
    pub fn load(path: &str) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|error| format!("bb targets: {error}"))?;
        Self::parse(&data)
    }

    pub fn parse(data: &[u8]) -> Result<Self, String> {
        Ok(Self {
            names: BbTargets::parse(data)?,
            default_provider: DEFAULT_PROVIDER.to_owned(),
        })
    }

    #[must_use]
    pub fn entries(&self) -> &[TargetEntry] {
        &self.names.targets
    }

    pub fn worker_prompt(&self, task: &str) -> Result<String, PromptTooLong> {
        self.names.worker_prompt(task)
    }

    pub fn task_target<'a>(
        &self,
        targets: &'a [agent_work::Target],
        spoken: &str,
    ) -> Result<&'a agent_work::Target, ResolveError> {
        let live: Vec<Project<'_>> = targets
            .iter()
            .map(|target| Project {
                id: &target.id,
                name: &target.name,
            })
            .collect();
        let (index, _) = self
            .names
            .project(&live, spoken)
            .map_err(|refusal| unresolved(&refusal))?;
        targets.get(index).ok_or(ResolveError::TargetNotFound)
    }

    pub fn task_agent(
        &self,
        target: &agent_work::Target,
        model: &str,
        effort: &str,
    ) -> Result<AgentChoice, ResolveError> {
        let said = |word: &'_ str| !word.trim().is_empty();
        let wish = Wish {
            provider: None,
            model: Some(model).filter(|word| said(word)),
            effort: Some(effort).filter(|word| said(word)),
        };
        let offers: Vec<Offer<'_>> = target
            .agents
            .iter()
            .map(|agent| Offer {
                provider: &agent.provider,
                model: &agent.model,
                efforts: &agent.efforts,
            })
            .collect();
        let chosen = self
            .names
            .choice(&offers, wish)
            .map_err(|error| match error {
                NotOffered::Agent => ResolveError::ModelNotFound,
                NotOffered::Effort => ResolveError::EffortNotSupported,
            })?;
        Ok(
            chosen.map_or_else(AgentChoice::default, |chosen| AgentChoice {
                provider: Some(chosen.provider),
                model: Some(chosen.model),
                effort: chosen.effort,
                machine: None,
            }),
        )
    }

    pub fn resolve(
        &self,
        targets: &Targets,
        spoken: &str,
        model: &str,
        effort: &str,
    ) -> Result<Resolution, ResolveError> {
        let personal: Vec<&Target> = personal_projects(targets).collect();
        let live: Vec<Project<'_>> = personal
            .iter()
            .map(|target| Project {
                id: &target.project_id,
                name: &target.name,
            })
            .collect();
        let (index, entry) = self
            .names
            .project(&live, spoken)
            .map_err(|refusal| unresolved(&refusal))?;
        let target = personal.get(index).ok_or(ResolveError::TargetNotFound)?;
        let entry = entry.cloned().unwrap_or_default();

        let mut provider_id = entry.provider.clone().unwrap_or_default();
        if provider_id.is_empty() {
            provider_id.clone_from(&self.default_provider);
        }
        let mut pinned_model = entry.model.clone().unwrap_or_default();
        let override_model = model.trim();
        if let Some(agent) = self.names.agent(override_model) {
            provider_id.clone_from(&agent.provider);
            pinned_model = agent
                .model
                .clone()
                .or_else(|| {
                    self.names
                        .provider_model(&agent.provider)
                        .map(str::to_owned)
                })
                .unwrap_or_default();
        } else if !override_model.is_empty() {
            override_model.clone_into(&mut pinned_model);
        }
        let mut pinned_effort = entry.effort.clone().unwrap_or_default();
        let override_effort = effort.trim();
        if !override_effort.is_empty() {
            self.names
                .effort(override_effort)
                .unwrap_or(override_effort)
                .clone_into(&mut pinned_effort);
        }

        let provider = target
            .providers
            .iter()
            .find(|candidate| candidate.provider_id == provider_id)
            .ok_or(ResolveError::ProviderUnavailable)?;
        if provider.models.is_empty() {
            return Err(ResolveError::ProviderUnavailable);
        }
        let selected = if pinned_model.is_empty() {
            &provider.models[0]
        } else {
            provider
                .models
                .iter()
                .find(|candidate| candidate.model == pinned_model)
                .ok_or(ResolveError::ModelNotFound)?
        };
        let mut level = pinned_effort.trim().to_owned();
        if level.is_empty() {
            level.clone_from(&selected.default_reasoning_level);
        }
        if level.is_empty()
            && let Some(first) = selected.reasoning_levels.first()
        {
            level.clone_from(first);
        }
        if !level.is_empty()
            && !selected.reasoning_levels.is_empty()
            && !selected.reasoning_levels.contains(&level)
        {
            return Err(ResolveError::EffortNotSupported);
        }

        Ok(Resolution {
            project: target.name.clone(),
            project_id: target.project_id.clone(),
            provider_id: provider.provider_id.clone(),
            model: selected.model.clone(),
            effort: level,
            title_prefix: entry.title_prefix.unwrap_or_default(),
        })
    }
}

pub fn personal_projects(targets: &Targets) -> impl Iterator<Item = &Target> {
    targets
        .projects
        .iter()
        .filter(|target| target.profile == PROFILE_PERSONAL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const TARGETS: &str = r#"
targets:
  - project: proj_personal
    aliases: ["стан лэб", "station lab"]
    provider: claude-code
    title_prefix: "Голос"
  - project: proj_work
    aliases: ["работа"]
"#;

    fn live_targets() -> Targets {
        Targets {
            projects: vec![
                Target {
                    project_id: "proj_personal".to_owned(),
                    name: "Station Lab".to_owned(),
                    profile: PROFILE_PERSONAL.to_owned(),
                    providers: vec![Provider {
                        provider_id: "claude-code".to_owned(),
                        models: vec![Model {
                            model: "sonnet".to_owned(),
                            default_reasoning_level: "medium".to_owned(),
                            reasoning_levels: vec![
                                "low".to_owned(),
                                "medium".to_owned(),
                                "high".to_owned(),
                            ],
                            ..Model::default()
                        }],
                        ..Provider::default()
                    }],
                    ..Target::default()
                },
                Target {
                    project_id: "proj_work".to_owned(),
                    name: "Work".to_owned(),
                    profile: "work".to_owned(),
                    providers: vec![Provider {
                        provider_id: "codex".to_owned(),
                        models: vec![Model {
                            model: "gpt".to_owned(),
                            default_reasoning_level: "low".to_owned(),
                            ..Model::default()
                        }],
                        ..Provider::default()
                    }],
                    ..Target::default()
                },
            ],
        }
    }

    #[test]
    fn resolves_aliases_and_pins_the_default_model() {
        let resolver = BbResolver::parse(TARGETS.as_bytes()).expect("targets");
        let resolution = resolver
            .resolve(&live_targets(), "Стан Лэб", "", "")
            .expect("resolve");
        assert_eq!(resolution.project, "Station Lab");
        assert_eq!(resolution.project_id, "proj_personal");
        assert_eq!(resolution.provider_id, "claude-code");
        assert_eq!(resolution.model, "sonnet");
        assert_eq!(resolution.effort, "medium");
        assert_eq!(resolution.title_prefix, "Голос");
    }

    #[test]
    fn a_work_only_project_is_not_found() {
        let resolver = BbResolver::parse(TARGETS.as_bytes()).expect("targets");
        assert_eq!(
            resolver.resolve(&live_targets(), "работа", "", ""),
            Err(ResolveError::TargetNotFound)
        );
        assert_eq!(
            resolver.resolve(&live_targets(), "неизвестный", "", ""),
            Err(ResolveError::TargetNotFound)
        );
    }

    #[test]
    fn models_and_levels_are_validated() {
        let resolver = BbResolver::parse(TARGETS.as_bytes()).expect("targets");
        assert_eq!(
            resolver.resolve(&live_targets(), "стан лэб", "gpt", ""),
            Err(ResolveError::ModelNotFound)
        );
        assert_eq!(
            resolver.resolve(&live_targets(), "стан лэб", "", "max"),
            Err(ResolveError::EffortNotSupported)
        );
    }

    #[test]
    fn a_duplicate_alias_is_rejected() {
        let duplicate = r#"
targets:
  - project: one
    aliases: ["дом"]
  - project: two
    aliases: ["Дом"]
"#;
        assert!(BbResolver::parse(duplicate.as_bytes()).is_err());
    }

    #[test]
    fn spoken_case_forms_agents_and_efforts_resolve() {
        let file = format!(
            "{TARGETS}agents: [{{aliases: [\"сонет\"], provider: claude-code, model: sonnet}}]\nefforts: {{high: [\"высокий\"]}}\n"
        );
        let resolver = BbResolver::parse(file.as_bytes()).expect("targets");
        let resolution = resolver
            .resolve(&live_targets(), "в стан лэбе", "сонетом", "высоком")
            .expect("resolve");
        assert_eq!(resolution.project_id, "proj_personal");
        assert_eq!(resolution.model, "sonnet");
        assert_eq!(resolution.effort, "high");
    }

    struct FakeRunner {
        stdout: Mutex<Vec<u8>>,
        exit_code: Option<u32>,
        payloads: Mutex<Vec<Vec<u8>>>,
    }

    impl Runner for FakeRunner {
        fn run<'a>(&'a self, payload: &'a [u8]) -> BbFuture<'a, Result<Answer, crate::ssh::Error>> {
            Box::pin(async move {
                self.payloads.lock().expect("lock").push(payload.to_vec());
                Ok(Answer {
                    stdout: self.stdout.lock().expect("lock").clone(),
                    exit_code: self.exit_code,
                })
            })
        }
    }

    #[tokio::test]
    async fn the_dispatcher_decodes_a_bridge_answer() {
        let runner = Arc::new(FakeRunner {
            stdout: Mutex::new(
                br#"{"ok":true,"result":{"threads":[{"threadId":"thr_1","title":null,"projectName":"Lab","profile":"personal","status":"waiting","updatedAt":5}]}}"#
                    .to_vec(),
            ),
            exit_code: Some(0),
            payloads: Mutex::new(Vec::new()),
        });
        let dispatcher = Dispatcher::new(runner.clone(), Duration::from_secs(1));
        let status = dispatcher
            .status(StatusQuery::personal(20))
            .await
            .expect("status");
        assert_eq!(status.threads.len(), 1);
        assert_eq!(status.threads[0].id, "thr_1");
        assert_eq!(status.threads[0].project, "Lab");
        assert_eq!(status.threads[0].title, "");
        assert_eq!(status.threads[0].updated_at, Some(5));
        let payload = runner.payloads.lock().expect("lock")[0].clone();
        let payload: Value = serde_json::from_slice(&payload).expect("payload");
        assert_eq!(payload["method"], "status");
        assert_eq!(payload["params"]["limit"], 20);
        assert_eq!(payload["params"]["profile"], "personal");
    }

    #[tokio::test]
    async fn a_refused_bridge_answer_becomes_a_spoken_error() {
        let runner = Arc::new(FakeRunner {
            stdout: Mutex::new(
                r#"{"ok":false,"code":"thread_limit","speech":"Лимит тредов."}"#
                    .as_bytes()
                    .to_vec(),
            ),
            exit_code: Some(1),
            payloads: Mutex::new(Vec::new()),
        });
        let dispatcher = Dispatcher::new(runner, Duration::from_secs(1));
        let error = dispatcher
            .status(StatusQuery::personal(20))
            .await
            .expect_err("refused");
        assert_eq!(error.code, "thread_limit");
        assert_eq!(speech_for_error(&error), "Лимит тредов.");
    }

    #[tokio::test]
    async fn an_unparsable_answer_is_a_decode_error() {
        let runner = Arc::new(FakeRunner {
            stdout: Mutex::new(b"not json".to_vec()),
            exit_code: Some(0),
            payloads: Mutex::new(Vec::new()),
        });
        let dispatcher = Dispatcher::new(runner, Duration::from_secs(1));
        let error = dispatcher.targets().await.expect_err("invalid");
        assert_eq!(error.code, "decode_error");
        assert_eq!(speech_for_error(&error), SPEECH_UNAVAILABLE);
    }

    #[tokio::test]
    async fn an_unexpected_field_type_is_a_decode_error() {
        let runner = Arc::new(FakeRunner {
            stdout: Mutex::new(br#"{"ok":true,"result":{"projects":[{"policy":7}]}}"#.to_vec()),
            exit_code: Some(0),
            payloads: Mutex::new(Vec::new()),
        });
        let dispatcher = Dispatcher::new(runner, Duration::from_secs(1));
        let error = dispatcher.targets().await.expect_err("invalid");
        assert_eq!(error.code, "decode_error");
    }

    #[test]
    fn validate_spawn_sends_only_the_target_fields() {
        let request = SpawnRequest {
            profile: PROFILE_PERSONAL.to_owned(),
            project_id: "proj".to_owned(),
            provider_id: "claude-code".to_owned(),
            model: "sonnet".to_owned(),
            reasoning_level: "medium".to_owned(),
            title: "Голос".to_owned(),
            prompt: "task".to_owned(),
            idempotency_key: "key".to_owned(),
        };
        let spawn = serde_json::to_value(&request).expect("serialize");
        assert_eq!(spawn["title"], "Голос");
        assert_eq!(spawn["prompt"], "task");
        assert_eq!(spawn["idempotencyKey"], "key");

        let target = serde_json::to_value(request.target()).expect("serialize");
        let fields = target.as_object().expect("object");
        assert!(!fields.contains_key("title"));
        assert!(!fields.contains_key("prompt"));
        assert!(!fields.contains_key("idempotencyKey"));
        assert_eq!(fields["projectId"], "proj");
    }

    #[tokio::test]
    async fn the_ssh_path_runs_the_forced_command_end_to_end() {
        use std::net::SocketAddr;
        use std::path::{Path, PathBuf};

        use russh::keys::PrivateKey;
        use russh::keys::ssh_key::LineEnding;
        use russh::server::{
            self, Auth, ChannelOpenHandle, Server as _, Session as ServerSession, VerifiedPublicKey,
        };
        use russh::{Channel, ChannelId};
        use tokio::net::TcpListener;

        struct TestServer {
            response: Arc<Vec<u8>>,
        }

        impl server::Server for TestServer {
            type Handler = TestHandler;

            fn new_client(&mut self, _: Option<SocketAddr>) -> TestHandler {
                TestHandler {
                    response: Arc::clone(&self.response),
                }
            }
        }

        struct TestHandler {
            response: Arc<Vec<u8>>,
        }

        impl server::Handler for TestHandler {
            type Error = russh::Error;

            async fn auth_publickey(
                &mut self,
                _user: &str,
                _key: VerifiedPublicKey<'_>,
            ) -> Result<Auth, Self::Error> {
                Ok(Auth::Accept)
            }

            async fn channel_open_session(
                &mut self,
                _channel: Channel<server::Msg>,
                reply: ChannelOpenHandle,
                _session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                reply.accept().await;
                Ok(())
            }

            async fn exec_request(
                &mut self,
                channel: ChannelId,
                _data: &[u8],
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                Ok(())
            }

            async fn channel_eof(
                &mut self,
                channel: ChannelId,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                for chunk in self.response.chunks(16 * 1024) {
                    session.data(channel, chunk.to_vec())?;
                }
                session.exit_status_request(channel, 0)?;
                session.eof(channel)?;
                session.close(channel)?;
                Ok(())
            }
        }

        fn key() -> PrivateKey {
            PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .expect("generate key")
        }

        fn write_key(dir: &Path, name: &str, key: &PrivateKey) -> PathBuf {
            let path = dir.join(name);
            std::fs::write(
                &path,
                key.to_openssh(LineEnding::LF).expect("openssh").as_bytes(),
            )
            .expect("write key");
            path
        }

        async fn start(response: Vec<u8>) -> (String, PrivateKey) {
            let host_key = key();
            let server_key = host_key.clone();
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let address = listener.local_addr().expect("addr").to_string();
            let config = Arc::new(server::Config {
                keys: vec![server_key],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                ..server::Config::default()
            });
            let mut server = TestServer {
                response: Arc::new(response),
            };
            tokio::spawn(async move {
                let _ = server.run_on_socket(config, &listener).await;
            });
            (address, host_key)
        }

        let answer = r#"{"ok":true,"result":{"projects":[{"projectId":"proj","name":"Station Lab","profile":"personal"}]}}"#;
        let (address, host_key) = start(answer.as_bytes().to_vec()).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let client_key = key();
        let known_hosts = dir.path().join("known_hosts");
        std::fs::write(
            &known_hosts,
            format!(
                "{address} {}\n",
                host_key.public_key().to_openssh().expect("public key")
            ),
        )
        .expect("write known_hosts");
        let runner = SshRunner::new(crate::ssh::Options {
            address: address.clone(),
            user: "bb".to_owned(),
            key_file: write_key(dir.path(), "id_ed25519", &client_key),
            known_hosts_file: known_hosts,
            timeout: Some(Duration::from_secs(5)),
        });
        let dispatcher = Dispatcher::new(Arc::new(runner), Duration::from_secs(5));
        let targets = dispatcher.targets().await.expect("targets");
        assert_eq!(targets.projects[0].project_id, "proj");
        assert_eq!(targets.projects[0].profile, PROFILE_PERSONAL);
    }
}
