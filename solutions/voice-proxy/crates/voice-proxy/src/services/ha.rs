use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use home_ha::{Client, Error};
use serde_json::{Map, Value, json};

use super::{Answer, CommandAgent, Conversed, TokenProvider};
use crate::domain::clock::Clock;
use crate::domain::profile::{Profile, map_state};
use crate::domain::repair::Match;
use crate::domain::sanitize::ends_with_question;

const NO_INTENT_MATCH: &str = "no_intent_match";
pub const CONVERSATION_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Done,
    Unknown,
    Refused,
}

pub struct HaAccess {
    base_url: String,
    timeout: Duration,
    token: TokenProvider,
    cache: Mutex<Option<(String, Client)>>,
}

impl std::fmt::Debug for HaAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HaAccess")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl HaAccess {
    #[must_use]
    pub fn new(base_url: &str, timeout: Duration, token: TokenProvider) -> Self {
        Self {
            base_url: base_url.trim().trim_end_matches('/').to_owned(),
            timeout,
            token,
            cache: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn with_timeout(&self, timeout: Duration) -> Self {
        Self::new(&self.base_url, timeout, Arc::clone(&self.token))
    }

    fn client(&self) -> Option<Client> {
        if self.base_url.is_empty() {
            return None;
        }
        let token = (self.token)();
        let cached_client = {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            cache
                .as_ref()
                .filter(|(cached, _)| *cached == token)
                .map(|(_, client)| client.clone())
        };
        if let Some(client) = cached_client {
            return Some(client);
        }
        let client = Client::new(
            self.base_url.clone(),
            home_secret::Token::new(token.clone()),
            self.timeout,
        )
        .ok()?;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        *cache = Some((token, client.clone()));
        drop(cache);
        Some(client)
    }

    pub async fn state(&self, entity: &str) -> Option<String> {
        if entity.is_empty() {
            return None;
        }
        self.client()?.state(entity).await.ok()
    }

    pub async fn profile(&self, entity: &str) -> Option<Profile> {
        map_state(&self.state(entity).await?)
    }

    pub async fn call_service(
        &self,
        domain: &str,
        service: &str,
        data: Map<String, Value>,
    ) -> Call {
        let Some(client) = self.client() else {
            return Call::Refused;
        };
        match client.call_service(domain, service, data).await {
            Ok(()) => Call::Done,
            Err(error) if error.may_have_been_received() => Call::Unknown,
            Err(_) => Call::Refused,
        }
    }

    pub async fn call_script(&self, script: &str, variables: Map<String, Value>) -> bool {
        let Some(client) = self.client() else {
            return false;
        };
        client.call_script(script, variables).await.is_ok()
    }
}

#[derive(Debug)]
pub struct HaCommandAgent {
    recognition: HaAccess,
    commands: HaAccess,
}

impl HaCommandAgent {
    #[must_use]
    pub fn new(access: &HaAccess, recognize_timeout: Duration, command_timeout: Duration) -> Self {
        Self {
            recognition: access.with_timeout(recognize_timeout),
            commands: access.with_timeout(command_timeout),
        }
    }
}

impl CommandAgent for HaCommandAgent {
    fn recognize<'a>(
        &'a self,
        sentences: Vec<&'a str>,
        language: &'a str,
    ) -> Answer<'a, Option<Vec<Option<Match>>>> {
        Box::pin(async move {
            let found = self
                .recognition
                .client()?
                .recognize(&sentences, language)
                .await
                .ok()?;
            Some(
                found
                    .into_iter()
                    .map(|item| {
                        item.map(|item| Match {
                            intent: item.intent,
                            custom: item.custom,
                        })
                    })
                    .collect(),
            )
        })
    }

    fn converse<'a>(
        &'a self,
        text: &'a str,
        language: &'a str,
        agent: &'a str,
    ) -> Answer<'a, Conversed> {
        Box::pin(async move {
            let Some(client) = self.commands.client() else {
                return Conversed::NotExecuted;
            };
            match client.converse(text, language, agent).await {
                Ok(reply) if reply.error_code.as_deref() == Some(NO_INTENT_MATCH) => {
                    Conversed::NotExecuted
                }
                Ok(reply) => Conversed::Answered(reply.speech),
                Err(Error::Status { status, .. }) if status >= 500 => Conversed::Unknown,
                Err(error) if error.may_have_been_received() => Conversed::Unknown,
                Err(_) => Conversed::NotExecuted,
            }
        })
    }
}

pub struct ProfileReader {
    access: Arc<HaAccess>,
    entity: String,
    cache: Duration,
    clock: Arc<dyn Clock>,
    cached: Mutex<Option<(Profile, time::OffsetDateTime)>>,
}

impl std::fmt::Debug for ProfileReader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProfileReader")
            .field("entity", &self.entity)
            .field("cache", &self.cache)
            .finish_non_exhaustive()
    }
}

impl ProfileReader {
    #[must_use]
    pub fn new(
        access: Arc<HaAccess>,
        entity: impl Into<String>,
        cache: Duration,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            access,
            entity: entity.into(),
            cache,
            clock,
            cached: Mutex::new(None),
        }
    }

    pub async fn profile(&self) -> Option<Profile> {
        {
            let cached = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((profile, expires_at)) = cached.as_ref()
                && *expires_at > self.clock.now()
            {
                return Some(*profile);
            }
        }
        {
            let mut cached = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
            *cached = None;
        }
        let profile = self.access.profile(&self.entity).await?;
        let mut cached = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
        *cached = Some((profile, self.clock.now() + self.cache));
        drop(cached);
        Some(profile)
    }

    pub async fn fetch(&self) -> Option<Profile> {
        self.access.profile(&self.entity).await
    }

    pub async fn state(&self, entity: &str) -> Option<String> {
        self.access.state(entity).await
    }
}

#[derive(Debug, Clone)]
pub struct HaAnnouncer {
    access: Arc<HaAccess>,
    conversations: Arc<HaAccess>,
    script: String,
    satellite: String,
}

impl HaAnnouncer {
    #[must_use]
    pub fn new(
        access: Arc<HaAccess>,
        script: impl Into<String>,
        satellite: impl Into<String>,
    ) -> Self {
        let conversations = Arc::new(access.with_timeout(CONVERSATION_TIMEOUT));
        Self {
            access,
            conversations,
            script: script.into(),
            satellite: satellite.into(),
        }
    }

    #[must_use]
    pub fn with_conversation_timeout(mut self, timeout: Duration) -> Self {
        self.conversations = Arc::new(self.access.with_timeout(timeout));
        self
    }

    pub async fn announce(&self, text: &str) -> (bool, bool) {
        if text.is_empty() {
            return (false, false);
        }
        if ends_with_question(text) && self.start_conversation(text).await != Call::Refused {
            return (true, true);
        }
        (self.via_script(text).await, false)
    }

    pub async fn via_script(&self, text: &str) -> bool {
        if self.script.is_empty() {
            return false;
        }
        let mut variables = Map::new();
        variables.insert("message".to_owned(), Value::String(text.to_owned()));
        variables.insert("chime".to_owned(), Value::Bool(false));
        self.access.call_script(&self.script, variables).await
    }

    pub async fn start_conversation(&self, text: &str) -> Call {
        if self.satellite.is_empty() {
            return Call::Refused;
        }
        let data = json!({
            "entity_id": self.satellite,
            "start_message": text,
            "preannounce": false,
        });
        let Some(object) = data.as_object().cloned() else {
            return Call::Refused;
        };
        self.conversations
            .call_service("assist_satellite", "start_conversation", object)
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{Value, json};

    use super::{HaAccess, HaAnnouncer, HaCommandAgent, ProfileReader};
    use crate::domain::clock::SystemClock;
    use crate::domain::profile::Profile;
    use crate::services::{CommandAgent as _, Conversed};

    #[derive(Clone, Default)]
    struct Calls(Arc<std::sync::Mutex<Vec<(String, Value)>>>);

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        format!("http://{address}")
    }

    fn access(base: &str) -> Arc<HaAccess> {
        Arc::new(HaAccess::new(
            base,
            Duration::from_secs(2),
            Arc::new(|| "token".to_owned()),
        ))
    }

    async fn state() -> Json<Value> {
        Json(json!({"entity_id": "input_select.voice", "state": "Рабочий"}))
    }

    async fn service(
        State(calls): State<Calls>,
        uri: axum::http::Uri,
        Json(body): Json<Value>,
    ) -> StatusCode {
        calls
            .0
            .lock()
            .expect("lock")
            .push((uri.path().to_owned(), body));
        StatusCode::OK
    }

    #[tokio::test]
    async fn profile_reads_and_maps_the_entity_state() {
        let base = serve(Router::new().route("/api/states/input_select.voice", get(state))).await;
        let reader = ProfileReader::new(
            access(&base),
            "input_select.voice",
            Duration::from_secs(1),
            Arc::new(SystemClock),
        );
        assert_eq!(reader.profile().await, Some(Profile::Work));
        assert_eq!(reader.fetch().await, Some(Profile::Work));
    }

    #[tokio::test]
    async fn an_unreadable_profile_is_unknown_not_stale() {
        let base = serve(Router::new()).await;
        let reader = ProfileReader::new(
            access(&base),
            "input_select.voice",
            Duration::from_secs(60),
            Arc::new(SystemClock),
        );
        assert_eq!(reader.profile().await, None);
    }

    #[tokio::test]
    async fn statements_use_the_script_and_questions_start_a_conversation() {
        let calls = Calls::default();
        let app = Router::new()
            .route("/api/services/script/turn_on", post(service))
            .route(
                "/api/services/assist_satellite/start_conversation",
                post(service),
            )
            .with_state(calls.clone());
        let base = serve(app).await;
        let announcer = HaAnnouncer::new(
            access(&base),
            "script.schedule_announce",
            "assist.satellite",
        );

        assert_eq!(announcer.announce("Готово.").await, (true, false));
        assert_eq!(announcer.announce("Продолжить?").await, (true, true));

        let calls = calls.0.lock().expect("lock");
        assert_eq!(calls[0].0, "/api/services/script/turn_on");
        assert_eq!(calls[0].1["variables"]["message"], "Готово.");
        assert_eq!(calls[0].1["variables"]["chime"], false);
        assert_eq!(
            calls[1].0,
            "/api/services/assist_satellite/start_conversation"
        );
        assert_eq!(calls[1].1["entity_id"], "assist.satellite");
        assert_eq!(calls[1].1["start_message"], "Продолжить?");
        assert_eq!(calls[1].1["preannounce"], false);
    }

    async fn ask_with_a_slow_satellite(
        speech: Duration,
        conversation_timeout: Option<Duration>,
    ) -> ((bool, bool), usize) {
        let calls = Calls::default();
        let app = Router::new()
            .route("/api/services/script/turn_on", post(service))
            .route(
                "/api/services/assist_satellite/start_conversation",
                post(move || async move {
                    tokio::time::sleep(speech).await;
                    StatusCode::OK
                }),
            )
            .with_state(calls.clone());
        let base = serve(app).await;
        let access = Arc::new(HaAccess::new(
            &base,
            Duration::from_millis(100),
            Arc::new(|| "token".to_owned()),
        ));
        let mut announcer = HaAnnouncer::new(access, "script.announce", "assist.satellite");
        if let Some(timeout) = conversation_timeout {
            announcer = announcer.with_conversation_timeout(timeout);
        }
        let result = announcer.announce("Продолжить?").await;
        let scripts = calls.0.lock().expect("lock").len();
        (result, scripts)
    }

    #[tokio::test]
    async fn a_question_longer_than_the_request_timeout_is_spoken_once() {
        let speech = Duration::from_millis(400);
        assert_eq!(
            ask_with_a_slow_satellite(speech, None).await,
            ((true, true), 0)
        );
    }

    #[tokio::test]
    async fn a_question_with_an_unknown_outcome_is_not_repeated() {
        let speech = Duration::from_secs(5);
        let timeout = Some(Duration::from_millis(100));
        assert_eq!(
            ask_with_a_slow_satellite(speech, timeout).await,
            ((true, true), 0)
        );
    }

    #[tokio::test]
    async fn a_failing_start_conversation_falls_back_to_the_script() {
        let calls = Calls::default();
        let attempts = Arc::new(AtomicUsize::new(0));
        let failing = attempts.clone();
        let app = Router::new()
            .route("/api/services/script/turn_on", post(service))
            .route(
                "/api/services/assist_satellite/start_conversation",
                post(move || {
                    let failing = failing.clone();
                    async move {
                        failing.fetch_add(1, Ordering::SeqCst);
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                }),
            )
            .with_state(calls.clone());
        let base = serve(app).await;
        let announcer = HaAnnouncer::new(access(&base), "script.announce", "assist.satellite");
        assert_eq!(announcer.announce("Продолжить?").await, (true, false));
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert_eq!(calls.0.lock().expect("lock").len(), 1);
    }

    async fn converse_with(app: Router) -> Conversed {
        let base = serve(app).await;
        converse_at(&base).await
    }

    async fn converse_at(base: &str) -> Conversed {
        let short = Duration::from_millis(200);
        HaCommandAgent::new(&access(base), short, short)
            .converse("text", "ru", "conversation.home_assistant")
            .await
    }

    fn process(status: StatusCode, body: Value) -> Router {
        Router::new().route(
            "/api/conversation/process",
            post(move || {
                let body = body.clone();
                async move { (status, Json(body)) }
            }),
        )
    }

    fn reply(kind: &str, code: &str) -> Value {
        json!({"response": {
            "response_type": kind,
            "speech": {"plain": {"speech": "Готово"}},
            "data": {"code": code},
        }})
    }

    #[tokio::test]
    async fn a_command_is_not_executed_only_when_that_is_certain() {
        let answered = Conversed::Answered("Готово".to_owned());
        for (status, body, expected) in [
            (200, reply("action_done", ""), answered.clone()),
            (200, reply("error", "failed_to_handle"), answered),
            (
                200,
                reply("error", "no_intent_match"),
                Conversed::NotExecuted,
            ),
            (200, json!({}), Conversed::Unknown),
            (401, json!({}), Conversed::NotExecuted),
            (500, json!({}), Conversed::Unknown),
        ] {
            let status = StatusCode::from_u16(status).expect("status");
            let shown = format!("{status} {body}");
            assert_eq!(
                converse_with(process(status, body)).await,
                expected,
                "{shown}"
            );
        }
    }

    #[tokio::test]
    async fn a_late_answer_is_unknown_and_a_closed_port_is_not_executed() {
        let slow = Router::new().route(
            "/api/conversation/process",
            post(|| async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                StatusCode::OK
            }),
        );
        assert_eq!(converse_with(slow).await, Conversed::Unknown);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        drop(listener);
        assert_eq!(
            converse_at(&format!("http://{address}")).await,
            Conversed::NotExecuted
        );
    }

    #[tokio::test]
    async fn a_failed_recognition_gives_no_matches() {
        let base = serve(Router::new()).await;
        let short = Duration::from_millis(200);
        let agent = HaCommandAgent::new(&access(&base), short, short);
        assert_eq!(agent.recognize(vec!["text"], "ru").await, None);
    }
}
