use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use tokio::net::TcpStream;

use crate::tools::BoxFuture;

use super::build::{Results, alert_level};
use super::model::{AlertItem, Devices, Hosts, Kubernetes, Level};

pub const HUD_QUERIES: &[(&str, &str)] = &[
    (
        "flux",
        r#"max by (name, ready) (gotk_resource_info{customresource_kind="Kustomization",exported_namespace="flux-system",suspended!="true"})"#,
    ),
    (
        "flux_reason",
        r#"max by (name, reason) (gotk_resource_ready_reason{customresource_kind="Kustomization",exported_namespace="flux-system"})"#,
    ),
    (
        "flux_stuck",
        r#"max by (name) (count_over_time((max by (name) (gotk_resource_info{customresource_kind="Kustomization",exported_namespace="flux-system",suspended!="true",ready!="True"}))[16m:1m]))"#,
    ),
    (
        "backup",
        "time() - min(home_vzdump_last_backup_timestamp_seconds)",
    ),
    ("wake", r#"pulsar_wake_model_info{job="station"}"#),
];

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const BACKUP_STALE_SECONDS: f64 = 30.0 * 3600.0;
const BACKUP_LOST_SECONDS: f64 = 72.0 * 3600.0;
const LIST_LIMIT: usize = 4;
const FLUX_STUCK_MINUTES: f64 = 15.0;
const FLUX_TRANSIENT_REASONS: &[&str] = &["DependencyNotReady", "Progressing", "Reconciling"];
const ALERT_LIMIT: usize = 6;

pub trait Reach: Send + Sync {
    fn reachable<'a>(&'a self, address: &'a str) -> BoxFuture<'a, bool>;
}

pub struct TcpReach;

impl Reach for TcpReach {
    fn reachable<'a>(&'a self, address: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            matches!(
                tokio::time::timeout(PROBE_TIMEOUT, TcpStream::connect(address)).await,
                Ok(Ok(_))
            )
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Probes {
    pub vpn: Option<String>,
    pub motion: Option<String>,
}

impl Probes {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let mut probes = Self::default();
        for entry in raw
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            let (name, address) = entry
                .split_once('=')
                .map(|(name, address)| (name.trim(), address.trim()))
                .filter(|(_, address)| address.contains(':'))
                .ok_or_else(|| format!("hud probe {entry:?}: expected name=host:port"))?;
            match name {
                "vpn" => probes.vpn = Some(address.to_owned()),
                "motion" => probes.motion = Some(address.to_owned()),
                _ => {
                    return Err(format!(
                        "hud probe {name:?}: unknown, expected vpn or motion"
                    ));
                }
            }
        }
        Ok(probes)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reached {
    pub vpn: Option<bool>,
    pub motion: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hud {
    pub v: u8,
    pub status: Level,
    pub generated_at: i64,
    pub hosts: Vec<HudHost>,
    pub k8s: HudK8s,
    pub flux: HudFlux,
    pub alerts: HudAlerts,
    pub backup: HudBackup,
    pub vpn: HudLink,
    pub station: HudStation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weather: Option<super::weather::Weather>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudHost {
    pub id: String,
    pub kind: &'static str,
    pub status: Level,
    pub up: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_used: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_used: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudK8s {
    pub status: Level,
    pub pods: usize,
    pub not_ready: usize,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudFlux {
    pub status: Level,
    pub total: usize,
    pub not_ready: usize,
    pub pending: usize,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FluxHealth {
    Ready,
    Pending,
    Failing,
}

#[must_use]
pub fn flux_health(
    ready: Option<&str>,
    reason: Option<&str>,
    not_ready_minutes: f64,
) -> FluxHealth {
    if ready == Some("True") {
        return FluxHealth::Ready;
    }
    if not_ready_minutes >= FLUX_STUCK_MINUTES {
        return FluxHealth::Failing;
    }
    let transient = reason.is_some_and(|reason| FLUX_TRANSIENT_REASONS.contains(&reason));
    match ready {
        Some("False") if !transient => FluxHealth::Failing,
        _ => FluxHealth::Pending,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudAlerts {
    pub status: Level,
    pub available: bool,
    pub count: usize,
    pub items: Vec<HudAlert>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HudAlert {
    pub name: String,
    pub severity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudBackup {
    pub status: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HudLink {
    pub status: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudStation {
    pub status: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub wake_model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub motion: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime: Option<u64>,
}

pub struct Inputs<'a> {
    pub hosts: &'a Hosts,
    pub k8s: &'a Kubernetes,
    pub devices: &'a Devices,
    pub alerts: (bool, &'a [AlertItem]),
    pub extra: &'a Results,
    pub reached: Reached,
    pub generated_at: i64,
}

#[must_use]
pub fn hud(inputs: &Inputs<'_>) -> Hud {
    let hosts = hosts(inputs.hosts);
    let k8s = k8s(inputs.k8s);
    let flux = flux(inputs.extra);
    let alerts = alerts(inputs.alerts.0, inputs.alerts.1);
    let backup = backup(inputs.extra);
    let vpn = link(inputs.reached.vpn);
    let station = station(inputs.devices, inputs.extra, inputs.reached.motion);
    let status = hosts
        .iter()
        .map(|host| host.status)
        .chain([
            k8s.status,
            flux.status,
            alerts.status,
            backup.status,
            vpn.status,
            station.status,
        ])
        .fold(None, |worst: Option<Level>, level| match level {
            Level::Unknown => worst,
            level => Some(worst.map_or(level, |worst| worst.worst(level))),
        })
        .unwrap_or(Level::Unknown);
    Hud {
        v: 1,
        status,
        generated_at: inputs.generated_at,
        hosts,
        k8s,
        flux,
        alerts,
        backup,
        vpn,
        station,
        weather: None,
    }
}

fn ratio(used: Option<f64>, total: Option<f64>) -> Option<f64> {
    match (used, total) {
        (Some(used), Some(total)) if total > 0.0 => Some(round3((used / total).clamp(0.0, 1.0))),
        _ => None,
    }
}

fn bytes(value: Option<f64>, total: Option<f64>) -> Option<u64> {
    match (value, total) {
        (Some(value), Some(total)) if total > 0.0 && value.is_finite() && value >= 0.0 => {
            Some(value.min(total).round() as u64)
        }
        _ => None,
    }
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn seconds(value: Option<f64>) -> Option<u64> {
    value
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value.round() as u64)
}

fn hosts(source: &Hosts) -> Vec<HudHost> {
    let host = source.host.iter().map(|host| HudHost {
        id: host.name.clone(),
        kind: "host",
        status: source.status,
        up: host.up,
        cpu: host.cpu_ratio.map(round3),
        mem: ratio(host.mem_used_bytes, host.mem_total_bytes),
        disk: ratio(host.disk_used_bytes, host.disk_total_bytes),
        mem_used: bytes(host.mem_used_bytes, host.mem_total_bytes),
        mem_total: bytes(host.mem_total_bytes, host.mem_total_bytes),
        disk_used: bytes(host.disk_used_bytes, host.disk_total_bytes),
        disk_total: bytes(host.disk_total_bytes, host.disk_total_bytes),
        temp: host.temp_celsius.map(f64::round),
        uptime: seconds(host.uptime_seconds),
    });
    let mut guests: Vec<HudHost> = source
        .guests
        .iter()
        .filter(|guest| guest.running || guest.onboot)
        .map(|guest| HudHost {
            id: guest.name.clone(),
            kind: match guest.kind {
                super::model::GuestKind::Vm => "vm",
                super::model::GuestKind::Ct => "ct",
            },
            status: guest.status,
            up: guest.running,
            cpu: guest.cpu_ratio.map(round3),
            mem: ratio(guest.mem_used_bytes, guest.mem_total_bytes),
            disk: ratio(guest.disk_used_bytes, guest.disk_total_bytes),
            mem_used: bytes(guest.mem_used_bytes, guest.mem_total_bytes),
            mem_total: bytes(guest.mem_total_bytes, guest.mem_total_bytes),
            disk_used: bytes(guest.disk_used_bytes, guest.disk_total_bytes),
            disk_total: bytes(guest.disk_total_bytes, guest.disk_total_bytes),
            temp: None,
            uptime: seconds(guest.uptime_seconds),
        })
        .collect();
    guests.sort_by(|left, right| left.id.cmp(&right.id));
    host.chain(guests).collect()
}

fn k8s(source: &Kubernetes) -> HudK8s {
    let problems = source
        .namespaces
        .iter()
        .flat_map(|namespace| {
            namespace
                .pods
                .iter()
                .filter(|pod| pod.status != Level::Ok)
                .map(move |pod| format!("{}/{}", namespace.name, pod.name))
        })
        .take(LIST_LIMIT)
        .collect();
    HudK8s {
        status: source.status,
        pods: source.pod_count,
        not_ready: source.problem_count,
        problems,
    }
}

fn flux(extra: &Results) -> HudFlux {
    let Some(samples) = extra.get("flux").filter(|samples| !samples.is_empty()) else {
        return HudFlux {
            status: Level::Unknown,
            total: 0,
            not_ready: 0,
            pending: 0,
            names: Vec::new(),
        };
    };
    let reasons: BTreeMap<&str, &str> = extra
        .get("flux_reason")
        .unwrap_or_default()
        .iter()
        .filter_map(|sample| {
            Some((
                sample.labels.get("name")?.as_str(),
                sample.labels.get("reason")?.as_str(),
            ))
        })
        .collect();
    let stuck: BTreeMap<&str, f64> = extra
        .get("flux_stuck")
        .unwrap_or_default()
        .iter()
        .filter(|sample| sample.value.is_finite())
        .filter_map(|sample| Some((sample.labels.get("name")?.as_str(), sample.value)))
        .collect();
    let mut health: BTreeMap<&str, FluxHealth> = BTreeMap::new();
    for sample in samples {
        let Some(name) = sample.labels.get("name") else {
            continue;
        };
        let state = flux_health(
            sample.labels.get("ready").map(String::as_str),
            reasons.get(name.as_str()).copied(),
            stuck.get(name.as_str()).copied().unwrap_or(0.0),
        );
        let entry = health.entry(name.as_str()).or_insert(state);
        *entry = worse_flux(*entry, state);
    }
    let mut names: Vec<String> = health
        .iter()
        .filter(|(_, state)| **state == FluxHealth::Failing)
        .map(|(name, _)| (*name).to_owned())
        .collect();
    let pending = health
        .values()
        .filter(|state| **state == FluxHealth::Pending)
        .count();
    let not_ready = names.len();
    names.truncate(LIST_LIMIT);
    HudFlux {
        status: if not_ready == 0 {
            Level::Ok
        } else {
            Level::Warning
        },
        total: health.len(),
        not_ready,
        pending,
        names,
    }
}

fn worse_flux(left: FluxHealth, right: FluxHealth) -> FluxHealth {
    let rank = |state| match state {
        FluxHealth::Ready => 0,
        FluxHealth::Pending => 1,
        FluxHealth::Failing => 2,
    };
    if rank(right) > rank(left) {
        right
    } else {
        left
    }
}

fn alerts(available: bool, items: &[AlertItem]) -> HudAlerts {
    let status = if available {
        items
            .iter()
            .map(|alert| alert_level(&alert.severity))
            .fold(Level::Ok, Level::worst)
    } else {
        Level::Unknown
    };
    HudAlerts {
        status,
        available,
        count: items.len(),
        items: items
            .iter()
            .take(ALERT_LIMIT)
            .map(|alert| HudAlert {
                name: alert.name.clone(),
                severity: alert.severity.clone(),
            })
            .collect(),
    }
}

fn backup(extra: &Results) -> HudBackup {
    let age = extra.scalar("backup").filter(|age| *age >= 0.0);
    let status = match age {
        None => Level::Unknown,
        Some(age) if age > BACKUP_LOST_SECONDS => Level::Critical,
        Some(age) if age > BACKUP_STALE_SECONDS => Level::Warning,
        Some(_) => Level::Ok,
    };
    HudBackup {
        status,
        age_seconds: seconds(age),
    }
}

fn link(up: Option<bool>) -> HudLink {
    HudLink {
        status: match up {
            None => Level::Unknown,
            Some(true) => Level::Ok,
            Some(false) => Level::Critical,
        },
        up,
    }
}

fn station(devices: &Devices, extra: &Results, motion: Option<bool>) -> HudStation {
    let Some(station) = devices.station.as_ref() else {
        return HudStation {
            status: Level::Unknown,
            up: None,
            version: String::new(),
            wake_model: String::new(),
            motion,
            temp: None,
            uptime: None,
        };
    };
    let wake_model = extra
        .get("wake")
        .and_then(|samples| samples.first())
        .map(|sample| {
            ["model", "version"]
                .iter()
                .filter_map(|label| sample.labels.get(*label))
                .filter(|value| !value.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let motion = motion.filter(|_| station.up);
    let status = match motion {
        Some(false) => station.status.worst(Level::Warning),
        _ => station.status,
    };
    HudStation {
        status,
        up: Some(station.up),
        version: station.version.clone(),
        wake_model,
        motion,
        temp: station.temp_celsius.map(f64::round),
        uptime: seconds(station.uptime_seconds),
    }
}
