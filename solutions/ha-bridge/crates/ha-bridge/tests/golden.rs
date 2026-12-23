use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use home_ha::Error;
use home_proto::v1::DueEvent;
use home_worker::{Event, Handler, Outcome};
use serde::Deserialize;
use serde_json::{Map, Value};
use tempfile::tempdir;

use ha_bridge::bridge::{Bridge, HaClient};
use ha_bridge::catalog::StationEntities;
use ha_bridge::catalog_api;
use ha_bridge::config::Config;
use ha_bridge::discovery::{CatalogSource, HomeAssistant, Provider};
use ha_bridge::ledger::{ActiveAlarm, Ledger, Receipt};

const VOLUME_PLAYER: &str = "media_player.iandeks_stantsiia_midi_media_player";
const ANNOUNCE_VOLUME: &str = "number.spalnia_iandeks_stantsiia_midi_gromkost_obiavlenii";

fn testdata_dir() -> PathBuf {
    let relative = Path::new("solutions/ha-bridge/testdata");
    if std::env::var_os("TEST_SRCDIR").is_none() {
        return Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    }
    for root in ["TEST_SRCDIR", "RUNFILES_DIR", "GULP_SRCDIR"] {
        let Ok(root) = std::env::var(root) else {
            continue;
        };
        let workspace = std::env::var("TEST_WORKSPACE").unwrap_or_default();
        let candidate = Path::new(&root).join(&workspace).join(relative);
        if candidate.is_dir() {
            return candidate;
        }
        let candidate = Path::new(&root).join(relative);
        if candidate.is_dir() {
            return candidate;
        }
    }
    relative.to_owned()
}

fn read_json(path: &Path) -> Value {
    let bytes =
        std::fs::read(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

#[derive(Debug, Deserialize)]
struct EventVector {
    name: String,
    event: Value,
    #[serde(rename = "activeAlarm", default)]
    active_alarm: Option<ActiveAlarm>,
    #[serde(default)]
    seen: bool,
    #[serde(rename = "haError", default)]
    ha_error: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
struct Expected {
    outcome: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    script: Option<String>,
    #[serde(default)]
    variables: Option<Map<String, Value>>,
}

struct FakeHa {
    calls: Mutex<Vec<(String, Map<String, Value>)>>,
    status: Option<u16>,
}

impl FakeHa {
    fn new(status: Option<u16>) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            status,
        }
    }
}

impl HaClient for FakeHa {
    async fn call_script(&self, script: &str, variables: Map<String, Value>) -> Result<(), Error> {
        self.calls
            .lock()
            .expect("lock")
            .push((script.to_owned(), variables));
        self.status.map_or(Ok(()), |status| {
            Err(Error::Status {
                op: "call script",
                status,
                message: String::new(),
            })
        })
    }

    async fn ping(&self) -> Result<(), Error> {
        Ok(())
    }
}

fn config() -> Config {
    Config::load_from(
        &|key| match key {
            "HA_URL" => Some("http://ha.example:8123".to_owned()),
            "SCHEDULER_ENDPOINT" => Some("http://scheduler.example:8098".to_owned()),
            "SCHEDULER_SERVICE_TOKEN" => Some("scheduler-secret".to_owned()),
            "HA_TOKEN" => Some("ha-secret".to_owned()),
            "BRIDGE_CONSUMER_ID" => Some("ha-bridge-home".to_owned()),
            "BRIDGE_EXECUTE" => Some("true".to_owned()),
            _ => None,
        },
        &|_| Ok(Vec::new()),
    )
    .expect("config")
}

fn ha_status(name: &str) -> Option<u16> {
    if name.is_empty() {
        return None;
    }
    let (_, status) = name
        .rsplit_once('-')
        .unwrap_or_else(|| panic!("unknown haError {name}"));
    Some(
        status
            .parse::<u16>()
            .unwrap_or_else(|_| panic!("unknown haError {name}")),
    )
}

#[tokio::test]
async fn event_vectors_match_the_go_bridge() {
    let dir = testdata_dir().join("events");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no event vectors in {}", dir.display());

    for file in &files {
        let vectors = read_json(file);
        let vectors = vectors
            .as_array()
            .unwrap_or_else(|| panic!("{} is not an array", file.display()));
        for vector in vectors {
            let vector: EventVector = serde_json::from_value(vector.clone())
                .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
            let due: DueEvent = serde_json::from_value(vector.event)
                .unwrap_or_else(|error| panic!("{}: decode event: {error}", file.display()));
            let event = Event::from(due);

            let ledger = Ledger::memory_with_clock(|| 1_700_000_000);
            if vector.seen && !event.id.is_empty() {
                ledger
                    .record(Receipt {
                        event_id: event.id.clone(),
                        source_id: event.source_id.clone(),
                        action: String::new(),
                        script: String::new(),
                        completed_unix: 1_700_000_000,
                    })
                    .expect("seed seen receipt");
            }
            if let Some(active) = &vector.active_alarm {
                ledger
                    .record_start(
                        Receipt {
                            event_id: active.event_id.clone(),
                            source_id: active.source_id.clone(),
                            action: "FIRE".to_owned(),
                            script: "alarm_start".to_owned(),
                            completed_unix: active.since_unix,
                        },
                        active.clone(),
                    )
                    .expect("seed active alarm");
            }

            let ha = Arc::new(FakeHa::new(ha_status(&vector.ha_error)));
            let bridge = Bridge::new(Arc::new(config()), Arc::clone(&ha), Arc::new(ledger));
            let outcome = bridge.handle(&event).await;

            match vector.expected.outcome.as_str() {
                "RETRY" => assert_eq!(outcome, Outcome::Retry, "{}", vector.name),
                "ACK_OUTCOME_DELIVERED" => assert_eq!(
                    outcome,
                    Outcome::Delivered(vector.expected.detail.clone()),
                    "{}",
                    vector.name
                ),
                "ACK_OUTCOME_FAILED" => assert_eq!(
                    outcome,
                    Outcome::Failed(vector.expected.detail.clone()),
                    "{}",
                    vector.name
                ),
                "ACK_OUTCOME_SKIPPED" => assert_eq!(
                    outcome,
                    Outcome::Skipped(vector.expected.detail.clone()),
                    "{}",
                    vector.name
                ),
                other => panic!("{}: unknown expected outcome {other}", vector.name),
            }

            let calls = ha.calls.lock().expect("lock");
            match &vector.expected.script {
                Some(script) => {
                    assert_eq!(calls.len(), 1, "{}: expected one HA call", vector.name);
                    assert_eq!(&calls[0].0, script, "{}: script", vector.name);
                    assert_eq!(
                        Some(&calls[0].1),
                        vector.expected.variables.as_ref(),
                        "{}: variables",
                        vector.name
                    );
                }
                None => assert!(calls.is_empty(), "{}: unexpected HA call", vector.name),
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct LedgerFixture {
    #[serde(rename = "clockUnix")]
    clock_unix: i64,
    canonical: String,
    replay: Vec<Receipt>,
    #[serde(rename = "activeAlarm", default)]
    active_alarm: Option<ActiveAlarm>,
    prune: PruneFixture,
    trim: TrimFixture,
    invalid: Vec<InvalidFixture>,
}

#[derive(Debug, Deserialize)]
struct PruneFixture {
    #[serde(rename = "retentionSeconds")]
    retention_seconds: i64,
    receipts: Vec<Receipt>,
    #[serde(rename = "expectedKept")]
    expected_kept: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct TrimFixture {
    #[serde(rename = "maxReceipts")]
    max_receipts: usize,
    count: usize,
    #[serde(rename = "firstCompletedUnix")]
    first_completed_unix: i64,
    #[serde(rename = "expectedKept")]
    expected_kept: usize,
    #[serde(rename = "expectedRemoved")]
    expected_removed: usize,
}

#[derive(Debug, Deserialize)]
struct InvalidFixture {
    name: String,
    body: String,
    error: String,
}

#[test]
fn ledger_vectors_match_the_go_ledger() {
    let fixture: LedgerFixture =
        serde_json::from_value(read_json(&testdata_dir().join("ledger/v1.json")))
            .expect("ledger fixture");
    let clock = fixture.clock_unix;

    let directory = tempdir().expect("tempdir");
    let path = directory.path().join("ledger.json");
    std::fs::write(&path, &fixture.canonical).expect("write canonical");
    let ledger = Ledger::open_with_clock(&path, move || clock).expect("open canonical");
    for receipt in &fixture.replay {
        if fixture
            .active_alarm
            .as_ref()
            .is_some_and(|active| active.event_id == receipt.event_id)
        {
            let active = fixture.active_alarm.clone().expect("active");
            ledger
                .record_start(receipt.clone(), active)
                .expect("record start");
        } else {
            ledger.record(receipt.clone()).expect("record");
        }
    }
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        fixture.canonical,
        "canonical ledger bytes changed"
    );
    assert_eq!(
        ledger.active_alarm(),
        fixture.active_alarm,
        "active alarm round-trip"
    );

    let retention = Duration::from_secs(u64::try_from(fixture.prune.retention_seconds).unwrap());
    assert_eq!(retention, ha_bridge::json_store::RETENTION);
    assert_eq!(
        fixture.trim.max_receipts,
        ha_bridge::json_store::MAX_RECORDS
    );
    let prune_path = directory.path().join("prune.json");
    let prune_file = serde_json::json!({
        "version": 1,
        "receipts": fixture
            .prune
            .receipts
            .iter()
            .map(|receipt| (receipt.event_id.clone(), receipt))
            .collect::<std::collections::BTreeMap<_, _>>(),
    });
    std::fs::write(
        &prune_path,
        serde_json::to_vec(&prune_file).expect("encode"),
    )
    .expect("write prune");
    let pruned = Ledger::open_with_clock(&prune_path, move || clock).expect("open prune");
    let mut kept: Vec<String> = fixture
        .prune
        .receipts
        .iter()
        .filter(|receipt| pruned.seen(&receipt.event_id))
        .map(|receipt| receipt.event_id.clone())
        .collect();
    kept.sort();
    assert_eq!(kept, fixture.prune.expected_kept);

    let trim_path = directory.path().join("trim.json");
    let mut receipts = std::collections::BTreeMap::new();
    for index in 0..fixture.trim.count {
        let id = format!("evt-{index}");
        let completed = fixture.trim.first_completed_unix + i64::try_from(index).unwrap();
        receipts.insert(
            id.clone(),
            Receipt {
                event_id: id,
                source_id: String::new(),
                action: String::new(),
                script: String::new(),
                completed_unix: completed,
            },
        );
    }
    std::fs::write(
        &trim_path,
        serde_json::to_vec(&serde_json::json!({"version": 1, "receipts": receipts}))
            .expect("encode"),
    )
    .expect("write trim");
    let trimmed = Ledger::open_with_clock(&trim_path, move || clock).expect("open trim");
    trimmed
        .record(Receipt {
            event_id: "evt-0".to_owned(),
            source_id: String::new(),
            action: String::new(),
            script: String::new(),
            completed_unix: fixture.trim.first_completed_unix,
        })
        .expect("trigger trim");
    assert_eq!(trimmed.len(), fixture.trim.expected_kept);
    assert_eq!(
        fixture.trim.count - trimmed.len(),
        fixture.trim.expected_removed
    );
    assert!(!trimmed.seen("evt-0"), "the oldest receipt is dropped");
    assert!(
        !trimmed.seen(&format!("evt-{}", fixture.trim.expected_removed - 1)),
        "the last trimmed receipt is dropped"
    );
    assert!(
        trimmed.seen(&format!("evt-{}", fixture.trim.expected_removed)),
        "the first kept receipt survives"
    );
    assert!(
        trimmed.seen(&format!("evt-{}", fixture.trim.count - 1)),
        "the newest receipt is kept"
    );

    for invalid in &fixture.invalid {
        let path = directory
            .path()
            .join(format!("invalid-{}.json", invalid.name));
        std::fs::write(&path, &invalid.body).expect("write invalid");
        let error =
            Ledger::open_with_clock(&path, move || clock).expect_err("invalid ledger must fail");
        assert!(
            error.to_string().contains(&invalid.error),
            "{}: {error}",
            invalid.name
        );
    }
}

#[derive(Debug, Deserialize)]
struct CatalogFixture {
    rules: CatalogRules,
    responses: std::collections::BTreeMap<String, CatalogResponse>,
}

#[derive(Debug, Deserialize)]
struct CatalogRules {
    #[serde(rename = "scenarioLabel")]
    scenario_label: String,
    #[serde(rename = "profileLabel")]
    profile_label: String,
    #[serde(default)]
    exclude: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct CatalogResponse {
    status: u16,
    #[serde(default)]
    body: String,
    #[serde(rename = "wwwAuthenticate", default)]
    www_authenticate: String,
}

struct FakeDiscovery {
    entities: Vec<home_ha::Entity>,
    areas: String,
    hidden: String,
    scenario: String,
    profile: String,
    down: std::sync::atomic::AtomicBool,
    scenario_down: std::sync::atomic::AtomicBool,
}

impl FakeDiscovery {
    fn down(&self) -> bool {
        self.down.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn scenario_down(&self) -> bool {
        self.scenario_down.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl HomeAssistant for FakeDiscovery {
    async fn entities(&self) -> Result<Vec<home_ha::Entity>, Error> {
        if self.down() {
            return Err(Error::Status {
                op: "read entities",
                status: 500,
                message: String::new(),
            });
        }
        Ok(self.entities.clone())
    }

    async fn render_template(&self, template: &str) -> Result<String, Error> {
        if self.down() {
            return Err(Error::Status {
                op: "render template",
                status: 500,
                message: String::new(),
            });
        }
        if template.contains("area_name") {
            return Ok(self.areas.clone());
        }
        if template.contains("is_hidden_entity") {
            return Ok(self.hidden.clone());
        }
        if template.contains("label_entities('scenario')") {
            if self.scenario_down() {
                return Err(Error::Status {
                    op: "render template",
                    status: 500,
                    message: String::new(),
                });
            }
            return Ok(self.scenario.clone());
        }
        if template.contains("label_entities('voice_profile')") {
            return Ok(self.profile.clone());
        }
        Err(Error::Invalid {
            op: "render template",
            detail: "unexpected template".to_owned(),
        })
    }
}

fn catalog_request(router: axum::Router, auth: Option<&str>) -> (u16, String, String) {
    use axum::body::Body;
    use axum::http::{Request, header};
    use tower::ServiceExt as _;

    let mut request = Request::builder().uri("/v1/catalog");
    if let Some(auth) = auth {
        request = request.header(header::AUTHORIZATION, auth);
    }
    let request = request.body(Body::empty()).expect("request");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async move {
        let response = router.oneshot(request).await.expect("response");
        let status = response.status().as_u16();
        let www = response
            .headers()
            .get(header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("body");
        (status, String::from_utf8_lossy(&body).into_owned(), www)
    })
}

fn assert_catalog_response(actual: &(u16, String, String), expected: &CatalogResponse, name: &str) {
    assert_eq!(actual.0, expected.status, "{name}: status");
    assert_eq!(
        actual.1.trim_end_matches('\n'),
        expected.body.trim_end_matches('\n'),
        "{name}: body"
    );
    assert_eq!(
        actual.2, expected.www_authenticate,
        "{name}: WWW-Authenticate"
    );
}

#[test]
fn catalog_vectors_match_the_go_server() {
    let dir = testdata_dir().join("catalog");
    let fixture: CatalogFixture =
        serde_json::from_value(read_json(&dir.join("catalog.json"))).expect("catalog fixture");
    let states = std::fs::read(dir.join("states.json")).expect("states");
    let entities: Vec<home_ha::Entity> = serde_json::from_slice(&states).expect("decode states");
    assert_eq!(
        fixture.rules.scenario_label, "scenario",
        "the fixture is indexed by the Go rules"
    );
    assert_eq!(fixture.rules.profile_label, "voice_profile");
    let template = |name: &str| {
        std::fs::read_to_string(dir.join("templates").join(format!("{name}.txt")))
            .unwrap_or_else(|error| panic!("read template {name}: {error}"))
    };
    let make = || {
        Arc::new(FakeDiscovery {
            entities: entities.clone(),
            areas: template("areas"),
            hidden: template("hidden"),
            scenario: template("scenario"),
            profile: template("profile"),
            down: std::sync::atomic::AtomicBool::new(false),
            scenario_down: std::sync::atomic::AtomicBool::new(false),
        })
    };
    let rules = ha_bridge::catalog::Rules {
        scenario_label: fixture.rules.scenario_label.clone(),
        profile_label: fixture.rules.profile_label.clone(),
        exclude: fixture.rules.exclude.clone(),
        station: StationEntities::default(),
    };
    let token = || {
        let snapshot = home_app_auth::AccessSnapshot {
            revision: 1,
            tokens: vec![home_app_auth::TokenRecord {
                id: "control".to_owned(),
                name: "control".to_owned(),
                sha256: home_app_auth::sha256_hex("control-secret"),
                owner: false,
                modules: home_app_auth::Modules::member()
                    .ids()
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            }],
        };
        home_app_auth::AccessClient::fixed(snapshot)
    };

    let ha = make();
    let provider = Arc::new(Provider::new(
        Arc::clone(&ha),
        rules.clone(),
        Vec::new(),
        Duration::from_secs(3600),
    ));
    let source: Arc<dyn CatalogSource> = provider;
    assert_catalog_response(
        &catalog_request(
            catalog_api::router(Arc::clone(&source), token()),
            Some("Bearer control-secret"),
        ),
        &fixture.responses["live"],
        "live",
    );

    assert_catalog_response(
        &catalog_request(catalog_api::router(Arc::clone(&source), token()), None),
        &fixture.responses["unauthorized"],
        "unauthorized",
    );

    let stale_source: Arc<dyn CatalogSource> = Arc::new(Provider::new(
        Arc::clone(&ha),
        rules.clone(),
        Vec::new(),
        Duration::from_secs(0),
    ));
    let stale_router = catalog_api::router(Arc::clone(&stale_source), token());
    let live = catalog_request(stale_router.clone(), Some("Bearer control-secret"));
    assert_eq!(live.0, 200, "the first stale-provider request is live");
    ha.down.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_catalog_response(
        &catalog_request(stale_router, Some("Bearer control-secret")),
        &fixture.responses["stale"],
        "stale",
    );
    ha.down.store(false, std::sync::atomic::Ordering::SeqCst);

    let outage_ha = make();
    outage_ha
        .scenario_down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let outage_source: Arc<dyn CatalogSource> = Arc::new(Provider::new(
        Arc::clone(&outage_ha),
        rules.clone(),
        Vec::new(),
        Duration::from_secs(0),
    ));
    assert_catalog_response(
        &catalog_request(
            catalog_api::router(outage_source, token()),
            Some("Bearer control-secret"),
        ),
        &fixture.responses["scenarioLabelOutage"],
        "scenarioLabelOutage",
    );

    let down_ha = make();
    down_ha
        .down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let down_source: Arc<dyn CatalogSource> = Arc::new(Provider::new(
        down_ha,
        rules,
        Vec::new(),
        Duration::from_secs(0),
    ));
    assert_catalog_response(
        &catalog_request(
            catalog_api::router(down_source, token()),
            Some("Bearer control-secret"),
        ),
        &fixture.responses["unreachable"],
        "unreachable",
    );
}

#[derive(Debug, Deserialize)]
struct VolumeFixture {
    cases: Vec<VolumeCase>,
}

#[derive(Debug, Deserialize)]
struct VolumeCase {
    name: String,
    #[serde(default)]
    raws: Vec<VolumeRaw>,
    #[serde(default)]
    entries: Vec<VolumeExpectedEntry>,
    #[serde(default)]
    calls: Vec<VolumeCall>,
}

#[derive(Debug, Default, Deserialize)]
struct VolumeRaw {
    #[serde(default)]
    entity: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    room: String,
    #[serde(rename = "deviceId", default)]
    device_id: String,
    #[serde(default)]
    device: String,
    #[serde(rename = "volumeLevel", default)]
    volume_level: Option<f64>,
    #[serde(rename = "volumeMuted", default)]
    volume_muted: bool,
}

#[derive(Debug, Deserialize)]
struct VolumeExpectedEntry {
    id: String,
    #[serde(rename = "titleKey")]
    title_key: String,
    title: String,
    state: String,
    available: bool,
    level: i32,
    muted: bool,
    room: String,
    device: String,
    #[serde(rename = "deviceId")]
    device_id: String,
    actions: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct VolumeCall {
    entry: String,
    action: String,
    #[serde(default)]
    level: Option<i32>,
    #[serde(default)]
    expected: Option<VolumeExpectedCall>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VolumeExpectedCall {
    domain: String,
    service: String,
    entity: String,
    data: Value,
}

#[test]
fn volume_vectors_match_the_station_contract() {
    let fixture: VolumeFixture =
        serde_json::from_value(read_json(&testdata_dir().join("volume/cases.json")))
            .expect("volume fixture");
    let rules = ha_bridge::catalog::Rules {
        scenario_label: "scenario".to_owned(),
        profile_label: "voice_profile".to_owned(),
        exclude: Vec::new(),
        station: StationEntities {
            volume_player: Some(VOLUME_PLAYER.to_owned()),
            announce_volume: Some(ANNOUNCE_VOLUME.to_owned()),
            ..StationEntities::default()
        },
    };
    for case in &fixture.cases {
        let raws: Vec<ha_bridge::catalog::Raw> = case
            .raws
            .iter()
            .map(|raw| ha_bridge::catalog::Raw {
                entity: raw.entity.clone(),
                state: raw.state.clone(),
                room: raw.room.clone(),
                device_id: raw.device_id.clone(),
                device: raw.device.clone(),
                volume_level: raw.volume_level,
                volume_muted: raw.volume_muted,
                ..ha_bridge::catalog::Raw::default()
            })
            .collect();
        let entries = ha_bridge::catalog::build(&raws, &rules);
        assert_eq!(
            entries.len(),
            case.entries.len(),
            "{}: entry count",
            case.name
        );
        for expected in &case.entries {
            let entry = entries
                .iter()
                .find(|entry| entry.id == expected.id)
                .unwrap_or_else(|| panic!("{}: missing {}", case.name, expected.id));
            assert_eq!(entry.title_key, expected.title_key, "{}: key", case.name);
            assert_eq!(entry.title, expected.title, "{}: title", case.name);
            assert_eq!(entry.state, expected.state, "{}: state", case.name);
            assert_eq!(
                entry.available, expected.available,
                "{}: available",
                case.name
            );
            assert_eq!(entry.room, expected.room, "{}: room", case.name);
            assert_eq!(entry.device, expected.device, "{}: device", case.name);
            assert_eq!(
                entry.device_id, expected.device_id,
                "{}: device id",
                case.name
            );
            assert_eq!(
                entry.actions(),
                expected
                    .actions
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                "{}: actions",
                case.name
            );
            let volume = entry
                .volume
                .as_ref()
                .unwrap_or_else(|| panic!("{}: no volume", case.name));
            assert_eq!(volume.level, expected.level, "{}: level", case.name);
            assert_eq!(volume.muted, expected.muted, "{}: muted", case.name);
        }
        for call in &case.calls {
            let entry = entries
                .iter()
                .find(|entry| entry.id == call.entry)
                .unwrap_or_else(|| panic!("{}: missing {}", case.name, call.entry));
            let params = ha_bridge::catalog::Params {
                level: call.level,
                ..ha_bridge::catalog::Params::default()
            };
            match (&call.expected, &call.error) {
                (Some(expected), None) => {
                    let resolved = entry
                        .resolve(&call.action, &params)
                        .unwrap_or_else(|error| panic!("{}: {}", case.name, error));
                    assert_eq!(resolved.domain, expected.domain, "{}: domain", case.name);
                    assert_eq!(resolved.service, expected.service, "{}: service", case.name);
                    assert_eq!(resolved.entity, expected.entity, "{}: entity", case.name);
                    assert_eq!(
                        Value::Object(resolved.data),
                        expected.data,
                        "{}: data",
                        case.name
                    );
                }
                (None, Some(error)) => {
                    let actual = entry
                        .resolve(&call.action, &params)
                        .expect_err("call must be rejected");
                    assert!(
                        actual.to_string().contains(error),
                        "{}: {actual} does not contain {error}",
                        case.name
                    );
                }
                _ => panic!("{}: a call needs exactly one of expected/error", case.name),
            }
        }
    }
}
