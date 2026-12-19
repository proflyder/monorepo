use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Snapshot {
    pub v: Option<u32>,
    pub status: Option<String>,
    pub generated_at: Option<i64>,
    pub hosts: Vec<Host>,
    pub k8s: Option<K8s>,
    pub flux: Option<Flux>,
    pub alerts: Option<Alerts>,
    pub backup: Option<Backup>,
    pub vpn: Option<Vpn>,
    pub station: Option<Station>,
    pub weather: Option<Weather>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Host {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub up: Option<bool>,
    pub cpu: Option<f64>,
    pub mem: Option<f64>,
    pub disk: Option<f64>,
    pub temp: Option<f64>,
    pub uptime: Option<f64>,
    pub mem_used: Option<f64>,
    pub mem_total: Option<f64>,
    pub disk_used: Option<f64>,
    pub disk_total: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct K8s {
    pub status: String,
    pub pods: Option<f64>,
    pub not_ready: Option<f64>,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Flux {
    pub status: String,
    pub total: Option<f64>,
    pub not_ready: Option<f64>,
    pub names: Vec<String>,
    pub pending: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Alerts {
    pub status: String,
    pub available: Option<bool>,
    pub count: Option<f64>,
    pub items: Vec<Alert>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Alert {
    pub name: String,
    pub severity: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Backup {
    pub status: String,
    pub age_seconds: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Vpn {
    pub status: String,
    pub up: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Station {
    pub status: String,
    pub up: Option<bool>,
    pub version: Option<String>,
    pub wake_model: Option<String>,
    pub motion: Option<bool>,
    pub temp: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Weather {
    pub place: Option<String>,
    pub temp: Option<f64>,
    pub feels: Option<f64>,
    pub condition: String,
    pub day: Option<bool>,
    pub next: Vec<Hour>,
    pub days: Vec<Day>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hour {
    pub hour: Option<f64>,
    pub temp: Option<f64>,
    pub condition: String,
    pub time: Option<String>,
    pub at: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Day {
    pub date: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub condition: String,
}

impl Snapshot {
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        anyhow::ensure!(value.is_object(), "HUD response is not an object");
        Ok(lenient(value))
    }
}

fn lenient(value: serde_json::Value) -> Snapshot {
    let serde_json::Value::Object(map) = value else {
        return Snapshot::default();
    };
    let mut out = Snapshot::default();
    let take = |key: &str| map.get(key).cloned().unwrap_or_default();
    out.v = serde_json::from_value(take("v")).ok().flatten();
    out.status = serde_json::from_value(take("status")).ok().flatten();
    out.generated_at = serde_json::from_value(take("generatedAt")).ok().flatten();
    if let serde_json::Value::Array(items) = take("hosts") {
        out.hosts = items
            .into_iter()
            .filter_map(|h| serde_json::from_value(h).ok())
            .collect();
    }
    out.k8s = serde_json::from_value(take("k8s")).ok().flatten();
    out.flux = serde_json::from_value(take("flux")).ok().flatten();
    out.alerts = serde_json::from_value(take("alerts")).ok().flatten();
    out.backup = serde_json::from_value(take("backup")).ok().flatten();
    out.vpn = serde_json::from_value(take("vpn")).ok().flatten();
    out.station = serde_json::from_value(take("station")).ok().flatten();
    out.weather = serde_json::from_value(take("weather")).ok().flatten();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const ALERTS: &str = include_str!("../../../tests/fixtures/hud-alerts.json");
    pub const HEALTHY: &str = include_str!("../../../tests/fixtures/hud-healthy.json");

    #[test]
    fn parses_fixtures() {
        let s = Snapshot::parse(ALERTS.as_bytes()).unwrap();
        assert_eq!(s.status.as_deref(), Some("critical"));
        assert_eq!(s.hosts.len(), 5);
        assert_eq!(s.hosts[0].mem_total, Some(34_359_738_368.));
        assert_eq!(s.flux.as_ref().unwrap().pending, Some(1.));
        let w = s.weather.unwrap();
        assert_eq!(w.next.len(), 6);
        assert_eq!(w.next[0].time.as_deref(), Some("14:00"));
        assert_eq!(w.days.len(), 3);
        let h = Snapshot::parse(HEALTHY.as_bytes()).unwrap();
        assert_eq!(h.status.as_deref(), Some("ok"));
    }

    #[test]
    fn bad_sections_do_not_drop_the_rest() {
        let s = Snapshot::parse(
            br#"{"status":"warning","k8s":"oops","hosts":[{"id":"pve","kind":"host","status":"ok","cpu":"x"},{"id":"bb","kind":"ct","status":"ok"}],"weather":{"temp":3}}"#,
        )
        .unwrap();
        assert_eq!(s.status.as_deref(), Some("warning"));
        assert!(s.k8s.is_none());
        assert_eq!(s.hosts.len(), 1);
        assert_eq!(s.weather.unwrap().temp, Some(3.));
        assert!(Snapshot::parse(b"[1,2]").is_err());
        assert!(Snapshot::parse(b"not json").is_err());
    }
}
