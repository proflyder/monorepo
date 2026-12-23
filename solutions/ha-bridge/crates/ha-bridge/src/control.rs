use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use home_worker::{Event, Handler, Outcome, Source};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::catalog::{self, Catalog, Params, ServiceCall};
use crate::control_config::ControlConfig;
use crate::discovery::CatalogSource;
use crate::ha_call;
use crate::json_store::{Clock, system_clock};

const COMMAND_TTL_SECONDS: i64 = 120;

pub trait ControlHa: Send + Sync {
    fn call_service(
        &self,
        domain: &str,
        service: &str,
        entity: &str,
        data: Map<String, Value>,
    ) -> impl Future<Output = Result<(), home_ha::Error>> + Send;
}

impl ControlHa for home_ha::Client {
    fn call_service(
        &self,
        domain: &str,
        service: &str,
        entity: &str,
        data: Map<String, Value>,
    ) -> impl Future<Output = Result<(), home_ha::Error>> + Send {
        self.call_service_on(domain, service, entity, Value::Object(data))
    }
}

impl<T: ControlHa + ?Sized> ControlHa for Arc<T> {
    fn call_service(
        &self,
        domain: &str,
        service: &str,
        entity: &str,
        data: Map<String, Value>,
    ) -> impl Future<Output = Result<(), home_ha::Error>> + Send {
        (**self).call_service(domain, service, entity, data)
    }
}

pub struct Control<H: ControlHa> {
    config: Arc<ControlConfig>,
    catalog: Arc<dyn CatalogSource>,
    ha: Arc<H>,
    clock: Clock,
    latest: Mutex<HashMap<String, Latest>>,
}

#[derive(Debug)]
struct Latest {
    event_id: String,
    due_unix: i64,
}

impl<H: ControlHa> std::fmt::Debug for Control<H> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Control")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl<H: ControlHa> Control<H> {
    #[must_use]
    pub fn new(config: Arc<ControlConfig>, catalog: Arc<dyn CatalogSource>, ha: Arc<H>) -> Self {
        Self {
            config,
            catalog,
            ha,
            clock: system_clock(),
            latest: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn with_clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    fn outdated(&self, event: &Event, command: &Command) -> Option<&'static str> {
        let oldest = (self.clock)() - COMMAND_TTL_SECONDS;
        if event.due_unix < oldest {
            return Some("command expired");
        }
        if command.action == catalog::ACTION_SPEAK {
            return None;
        }
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        latest.retain(|_, seen| seen.due_unix >= oldest);
        if latest
            .get(&command.entry)
            .is_some_and(|seen| seen.event_id != event.id && seen.due_unix >= event.due_unix)
            && event.attempts > 1
        {
            return Some("a newer command replaced this one");
        }
        latest.insert(
            command.entry.clone(),
            Latest {
                event_id: event.id.clone(),
                due_unix: event.due_unix,
            },
        );
        None
    }

    fn command(&self, event: &Event) -> Result<Command, PlanError> {
        if !event.queue.is_empty() && event.queue != self.config.queue {
            return Err(PlanError::Queue {
                actual: event.queue.clone(),
                expected: self.config.queue.clone(),
            });
        }
        if event.source != Source::Task || event.task_type != catalog::TASK_TYPE {
            return Err(PlanError::Unsupported {
                kind: source_label(event.source).to_owned(),
                task_type: event.task_type.clone(),
            });
        }
        serde_json::from_str(&event.payload).map_err(|_| PlanError::Payload)
    }

    async fn run_event(&self, event: &Event) -> Outcome {
        let command = match self.command(event) {
            Ok(command) => command,
            Err(error) => return rejected(&error),
        };
        if let Some(reason) = self.outdated(event, &command) {
            tracing::info!(reason, attempts = event.attempts, "control command skipped");
            return Outcome::Skipped(reason.to_owned());
        }
        let Ok(snapshot) = self.catalog.get().await else {
            return ha_call::unavailable(event, "home assistant unreachable");
        };
        let (call, entry_id) = match resolve(&command, &snapshot.catalog) {
            Ok(plan) => plan,
            Err(_) if !snapshot.states_ok => {
                return ha_call::unavailable(event, "home assistant unreachable");
            }
            Err(error) => return rejected(&error),
        };

        if let Err(error) = self
            .ha
            .call_service(&call.domain, &call.service, &call.entity, call.data.clone())
            .await
        {
            if !call.is_repeatable() && ha_call::may_have_run(&error) {
                tracing::error!(%error, entry = %entry_id, "home assistant did not confirm the call");
                return Outcome::Failed(format!(
                    "home assistant did not confirm the call: {}",
                    ha_call::detail(&error)
                ));
            }
            return ha_call::failure(&error, event);
        }
        tracing::info!(
            entry = %entry_id,
            service = %format!("{}.{}", call.domain, call.service),
            "home assistant accepted the command"
        );
        Outcome::Delivered(format!("home assistant accepted {entry_id}"))
    }
}

fn resolve(command: &Command, catalog: &Catalog) -> Result<(ServiceCall, String), PlanError> {
    let entry = catalog
        .lookup(&command.entry)
        .ok_or_else(|| PlanError::Entry {
            entry: ha_call::sanitize(&command.entry),
        })?;
    let call = entry
        .resolve(&command.action, &command.params)
        .map_err(PlanError::Resolve)?;
    Ok((call, entry.id.clone()))
}

fn rejected(error: &PlanError) -> Outcome {
    tracing::warn!(reason = %error, "control command rejected");
    Outcome::Failed(error.to_string())
}

impl<H: ControlHa> Handler for Control<H> {
    async fn handle(&self, event: &Event) -> Outcome {
        if event.id.is_empty() {
            tracing::error!("scheduler returned an event without id; ignoring it");
            return Outcome::Retry;
        }
        self.run_event(event).await
    }
}

#[derive(Debug, Deserialize)]
struct Command {
    #[serde(default)]
    entry: String,
    #[serde(default)]
    action: String,
    #[serde(flatten)]
    params: Params,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PlanError {
    #[error("event queue {actual:?} does not match {expected:?}")]
    Queue { actual: String, expected: String },
    #[error("unsupported event kind={kind:?} task_type={task_type:?}")]
    Unsupported { kind: String, task_type: String },
    #[error("invalid command payload")]
    Payload,
    #[error("entry {entry:?} is not in the catalog")]
    Entry { entry: String },
    #[error("{0}")]
    Resolve(#[from] catalog::ResolveError),
}

fn source_label(source: Source) -> &'static str {
    match source {
        Source::Alarm => "alarm",
        Source::Reminder => "reminder",
        Source::Timer => "timer",
        Source::Scenario => "scenario",
        Source::Task => "task",
        Source::Unspecified => "",
        Source::Other(_) => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use home_ha::Error;
    use home_worker::{Action, Event, Handler, Outcome, Source as EventSource};
    use serde_json::{Map, Value};

    use super::{Control, ControlHa};
    use crate::catalog::{Catalog, Light, LightInput, Raw, Rules, build};
    use crate::control_config::ControlConfig;
    use crate::discovery::{CatalogSource, DiscoveryError, Snapshot};

    use std::sync::Arc;

    type Calls = Mutex<Vec<(String, String, String, Map<String, Value>)>>;

    #[derive(Default)]
    struct FakeHa {
        calls: Calls,
        status: Option<u16>,
        failures: Mutex<std::collections::VecDeque<u16>>,
    }

    impl ControlHa for FakeHa {
        async fn call_service(
            &self,
            domain: &str,
            service: &str,
            entity: &str,
            data: Map<String, Value>,
        ) -> Result<(), Error> {
            self.calls.lock().expect("lock").push((
                domain.to_owned(),
                service.to_owned(),
                entity.to_owned(),
                data,
            ));
            let failure = self.failures.lock().expect("lock").pop_front();
            failure.or(self.status).map_or(Ok(()), |status| {
                Err(Error::Status {
                    op: "call service",
                    status,
                    message: String::new(),
                })
            })
        }
    }

    struct FakeCatalog {
        snapshot: Result<Snapshot, DiscoveryError>,
    }

    impl CatalogSource for FakeCatalog {
        fn get(
            &self,
        ) -> std::pin::Pin<Box<dyn Future<Output = Result<Snapshot, DiscoveryError>> + Send + '_>>
        {
            Box::pin(async move { self.snapshot.clone() })
        }
    }

    fn catalog() -> Arc<Catalog> {
        Arc::new(Catalog::new(build(
            &[
                Raw {
                    entity: "switch.voice_profile".to_owned(),
                    state: "off".to_owned(),
                    name: "Voice profile".to_owned(),
                    profile: true,
                    ..Raw::default()
                },
                Raw {
                    entity: "scene.focus".to_owned(),
                    state: "x".to_owned(),
                    name: "Focus".to_owned(),
                    ..Raw::default()
                },
                Raw {
                    entity: "light.lamp".to_owned(),
                    state: "on".to_owned(),
                    name: "Lamp".to_owned(),
                    ..Raw::default()
                },
                Raw {
                    entity: "script.speak_text".to_owned(),
                    state: "off".to_owned(),
                    name: "Speak text".to_owned(),
                    ..Raw::default()
                },
                Raw {
                    entity: "assist_satellite.station_satellite".to_owned(),
                    state: "idle".to_owned(),
                    name: "Яндекс Станция Миди Assist satellite".to_owned(),
                    device_id: "station-1".to_owned(),
                    device: "Яндекс Станция Миди".to_owned(),
                    ..Raw::default()
                },
                Raw {
                    entity: "light.strip".to_owned(),
                    state: "on".to_owned(),
                    name: "Strip".to_owned(),
                    light: Some(
                        Light::new(LightInput {
                            color_modes: vec!["color_temp".to_owned()],
                            min_kelvin: 2700,
                            max_kelvin: 6500,
                            brightness: -1,
                            effects: vec!["Day".to_owned()],
                            ..LightInput::default()
                        })
                        .expect("light"),
                    ),
                    ..Raw::default()
                },
            ],
            &Rules {
                scenario_label: "scenario".to_owned(),
                profile_label: "voice_profile".to_owned(),
                exclude: Vec::new(),
                station: crate::catalog::test_station(),
            },
        )))
    }

    fn config() -> ControlConfig {
        ControlConfig::load_from(
            &|key| match key {
                "HA_URL" => Some("http://ha.example:8123".to_owned()),
                "HA_TOKEN" => Some("ha-secret".to_owned()),
                "SCHEDULER_ENDPOINT" => Some("http://scheduler.example:8098".to_owned()),
                "SCHEDULER_SERVICE_TOKEN" => Some("scheduler-secret".to_owned()),
                "CONTROL_CONSUMER_ID" => Some("ha-control-home".to_owned()),
                _ => None,
            },
            &|_| Ok(Vec::new()),
        )
        .expect("config")
    }

    fn control(ha: Arc<FakeHa>) -> Control<FakeHa> {
        Control::new(
            Arc::new(config()),
            Arc::new(FakeCatalog {
                snapshot: Ok(Snapshot {
                    catalog: catalog(),
                    states_ok: true,
                }),
            }),
            ha,
        )
        .with_clock(|| 0)
    }

    fn task(id: &str, payload: &str) -> Event {
        Event {
            id: id.to_owned(),
            source_id: String::new(),
            task_type: "home.control".to_owned(),
            queue: "control".to_owned(),
            label: String::new(),
            payload: payload.to_owned(),
            action: Action::Fire,
            source: EventSource::Task,
            attempts: 1,
            max_attempts: 10,
            due_unix: 0,
            occurrence_unix: 0,
            lease_until_unix: 0,
        }
    }

    #[tokio::test]
    async fn scenario_and_devices_resolve_to_services() {
        let ha = Arc::new(FakeHa::default());
        let control = control(Arc::clone(&ha));
        for (id, entry, payload) in [
            (
                "e1",
                "scene.focus",
                r#"{"entry":"scene.focus","action":"run"}"#,
            ),
            (
                "e2",
                "light.lamp",
                r#"{"entry":"light.lamp","action":"turn_off"}"#,
            ),
            (
                "e3",
                "switch.voice_profile",
                r#"{"entry":"switch.voice_profile","action":"turn_on"}"#,
            ),
        ] {
            let outcome = control.handle(&task(id, payload)).await;
            assert_eq!(
                outcome,
                Outcome::Delivered(format!("home assistant accepted {entry}"))
            );
        }
        let calls = ha.calls.lock().expect("lock");
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].0, "scene");
        assert_eq!(calls[0].1, "turn_on");
        assert_eq!(calls[2].2, "switch.voice_profile");
        assert_eq!(calls[2].1, "turn_on");
    }

    #[tokio::test]
    async fn light_payload_carries_effect_and_transition() {
        let ha = Arc::new(FakeHa::default());
        let control = control(Arc::clone(&ha));
        let outcome = control
            .handle(&task(
                "e1",
                r#"{"entry":"light.strip","action":"set","brightness":100,"kelvin":2816,"transition":1.5,"effect":"Day"}"#,
            ))
            .await;
        assert_eq!(
            outcome,
            Outcome::Delivered("home assistant accepted light.strip".to_owned())
        );
        let outcome = control
            .handle(&task(
                "e2",
                r#"{"entry":"light.strip","action":"turn_off","transition":2}"#,
            ))
            .await;
        assert_eq!(
            outcome,
            Outcome::Delivered("home assistant accepted light.strip".to_owned())
        );
        let calls = ha.calls.lock().expect("lock");
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].1, "turn_on");
        assert_eq!(calls[0].3["brightness_pct"], Value::from(100));
        assert_eq!(calls[0].3["color_temp_kelvin"], Value::from(2816));
        assert_eq!(calls[0].3["effect"], Value::from("Day"));
        assert_eq!(calls[0].3["transition"], Value::from(1.5));
        assert_eq!(calls[1].1, "turn_off");
        assert_eq!(calls[1].3["transition"], Value::from(2.0));
    }

    #[tokio::test]
    async fn bad_commands_fail_without_calling_ha() {
        let ha = Arc::new(FakeHa::default());
        let control = control(Arc::clone(&ha));
        for payload in [
            "nope",
            r#"{"entry":"script.alarm_stop","action":"run"}"#,
            r#"{"entry":"light.lamp","action":"run"}"#,
            r#"{"entry":"light.other","action":"turn_on"}"#,
            r#"{"entry":"switch.voice_profile","action":"set","brightness":10}"#,
            r#"{"entry":"light.strip","action":"set","effect":"Party"}"#,
            r#"{"entry":"light.strip","action":"turn_off","brightness":10}"#,
        ] {
            let outcome = control.handle(&task("e", payload)).await;
            assert!(
                matches!(outcome, Outcome::Failed(_)),
                "{payload}: {outcome:?}"
            );
        }
        assert!(ha.calls.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn speak_calls_the_script_with_the_text_as_a_variable() {
        let ha = Arc::new(FakeHa::default());
        let control = control(Arc::clone(&ha));
        let outcome = control
            .handle(&task(
                "e",
                r#"{"entry":"action.station_speak","action":"speak","text":"  Добрый вечер.  "}"#,
            ))
            .await;
        assert_eq!(
            outcome,
            Outcome::Delivered("home assistant accepted action.station_speak".to_owned())
        );
        let calls = ha.calls.lock().expect("lock");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "script");
        assert_eq!(calls[0].1, "turn_on");
        assert_eq!(calls[0].2, "script.speak_text");
        assert_eq!(
            calls[0].3["variables"]["message"],
            Value::from("Добрый вечер.")
        );
    }

    #[tokio::test]
    async fn invalid_speak_text_fails_without_calling_ha_or_leaking_the_text() {
        let ha = Arc::new(FakeHa::default());
        let control = control(Arc::clone(&ha));
        let secret = "очень секретный текст";
        for payload in [
            r#"{"entry":"action.station_speak","action":"speak"}"#.to_owned(),
            r#"{"entry":"action.station_speak","action":"speak","text":"   "}"#.to_owned(),
            format!(
                r#"{{"entry":"action.station_speak","action":"speak","text":"{secret}{}"}}"#,
                "ж".repeat(500)
            ),
            format!(
                r#"{{"entry":"action.station_speak","action":"speak","text":"{secret}\u0000"}}"#
            ),
        ] {
            let outcome = control.handle(&task("e", &payload)).await;
            match outcome {
                Outcome::Failed(detail) => {
                    assert!(!detail.contains(secret), "leaked text: {detail}");
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(ha.calls.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn wrong_queue_and_kind_are_rejected() {
        let ha = Arc::new(FakeHa::default());
        let control = control(Arc::clone(&ha));
        let mut event = task("e", r#"{"entry":"scene.focus","action":"run"}"#);
        event.queue = "home".to_owned();
        assert_eq!(
            control.handle(&event).await,
            Outcome::Failed("event queue \"home\" does not match \"control\"".to_owned())
        );
        let mut event = task("e", "");
        event.source = EventSource::Alarm;
        assert!(matches!(control.handle(&event).await, Outcome::Failed(_)));
    }

    #[tokio::test]
    async fn catalog_outage_retries_then_fails() {
        let ha = Arc::new(FakeHa::default());
        let control = Control::new(
            Arc::new(config()),
            Arc::new(FakeCatalog {
                snapshot: Err(DiscoveryError::Unavailable),
            }),
            Arc::clone(&ha),
        )
        .with_clock(|| 0);
        assert_eq!(
            control.handle(&command("e", "turn_on", 0, 1)).await,
            Outcome::Retry
        );
        let mut event = command("e", "turn_on", 0, 1);
        event.attempts = 10;
        assert_eq!(
            control.handle(&event).await,
            Outcome::Failed("home assistant unreachable repeatedly".to_owned())
        );
    }

    #[tokio::test]
    async fn ha_failure_classification_matches_the_go_executor() {
        let ha = Arc::new(FakeHa {
            status: Some(400),
            ..FakeHa::default()
        });
        let executor = control(Arc::clone(&ha));
        assert_eq!(
            executor
                .handle(&task("e", r#"{"entry":"scene.focus","action":"run"}"#))
                .await,
            Outcome::Failed(
                "home assistant rejected the call: call service: status=400".to_owned()
            )
        );

        let ha = Arc::new(FakeHa {
            status: Some(401),
            ..FakeHa::default()
        });
        let executor = control(Arc::clone(&ha));
        assert_eq!(
            executor
                .handle(&task("e", r#"{"entry":"scene.focus","action":"run"}"#))
                .await,
            Outcome::Retry
        );
        let mut event = task("e", r#"{"entry":"scene.focus","action":"run"}"#);
        event.attempts = 10;
        assert_eq!(
            executor.handle(&event).await,
            Outcome::Failed(
                "home assistant call failed repeatedly: call service: status=401".to_owned()
            )
        );
    }

    fn command(id: &str, action: &str, due_unix: i64, attempts: i32) -> Event {
        Event {
            due_unix,
            attempts,
            ..task(
                id,
                &format!(r#"{{"entry":"light.lamp","action":"{action}"}}"#),
            )
        }
    }

    #[tokio::test]
    async fn an_old_command_expires() {
        let ha = Arc::new(FakeHa::default());
        let control = control(Arc::clone(&ha)).with_clock(|| 1_000);
        assert_eq!(
            control.handle(&command("ev_1", "turn_on", 879, 1)).await,
            Outcome::Skipped("command expired".to_owned())
        );
        assert!(ha.calls.lock().expect("lock").is_empty());
        assert!(matches!(
            control.handle(&command("ev_2", "turn_on", 880, 1)).await,
            Outcome::Delivered(_)
        ));
    }

    #[tokio::test]
    async fn a_retry_does_not_undo_a_newer_command() {
        let ha = Arc::new(FakeHa::default());
        ha.failures.lock().expect("lock").push_back(504);
        let control = control(Arc::clone(&ha)).with_clock(|| 1_000);
        assert_eq!(
            control.handle(&command("ev_on", "turn_on", 1_000, 1)).await,
            Outcome::Retry
        );
        assert!(matches!(
            control
                .handle(&command("ev_off", "turn_off", 1_000, 1))
                .await,
            Outcome::Delivered(_)
        ));
        assert_eq!(
            control.handle(&command("ev_on", "turn_on", 1_000, 2)).await,
            Outcome::Skipped("a newer command replaced this one".to_owned())
        );
        assert_eq!(ha.calls.lock().expect("lock").len(), 2);
    }

    #[tokio::test]
    async fn the_newest_command_is_retried() {
        let ha = Arc::new(FakeHa::default());
        ha.failures.lock().expect("lock").extend([504, 504]);
        let control = control(Arc::clone(&ha)).with_clock(|| 1_000);
        for attempts in [1, 2] {
            assert_eq!(
                control
                    .handle(&command("ev_on", "turn_on", 1_000, attempts))
                    .await,
                Outcome::Retry
            );
        }
        assert!(matches!(
            control.handle(&command("ev_on", "turn_on", 1_000, 3)).await,
            Outcome::Delivered(_)
        ));
    }

    #[tokio::test]
    async fn a_phrase_that_may_have_been_spoken_is_not_repeated() {
        let speak = task(
            "ev_1",
            r#"{"entry":"action.station_speak","action":"speak","text":"hi"}"#,
        );
        for (status, repeats) in [(504, false), (503, true)] {
            let ha = Arc::new(FakeHa {
                status: Some(status),
                ..FakeHa::default()
            });
            let outcome = control(ha).handle(&speak).await;
            assert_eq!(outcome == Outcome::Retry, repeats, "{status}: {outcome:?}");
        }
    }

    #[tokio::test]
    async fn an_entry_missing_from_a_stale_catalog_is_retried() {
        let control = Control::new(
            Arc::new(config()),
            Arc::new(FakeCatalog {
                snapshot: Ok(Snapshot {
                    catalog: Arc::new(Catalog::default()),
                    states_ok: false,
                }),
            }),
            Arc::new(FakeHa::default()),
        )
        .with_clock(|| 0);
        let mut event = command("ev_1", "turn_on", 0, 1);
        assert_eq!(control.handle(&event).await, Outcome::Retry);
        event.attempts = 10;
        assert_eq!(
            control.handle(&event).await,
            Outcome::Failed("home assistant unreachable repeatedly".to_owned())
        );
    }
}
