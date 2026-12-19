use super::data::{Flux, Host, Snapshot, Weather};

pub const POLL_SECS: u64 = 20;
pub const LOST_AFTER_SECS: f64 = 65.;
const GIB: f64 = 1024. * 1024. * 1024.;
const ELLIPSIS: char = '\u{2026}';

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    Ok,
    Unknown,
    Warning,
    Critical,
    Lost,
}

impl Level {
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "ok" => Self::Ok,
            "warning" => Self::Warning,
            "critical" => Self::Critical,
            _ => Self::Unknown,
        }
    }

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Ok => "NOMINAL",
            Self::Warning => "DEGRADED",
            Self::Critical => "CRITICAL",
            Self::Unknown => "NO DATA",
            Self::Lost => "LINK LOST",
        }
    }

    const fn rank(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Unknown | Self::Lost => 1,
            Self::Warning => 2,
            Self::Critical => 3,
        }
    }

    #[must_use]
    pub const fn pulses(self) -> Option<f32> {
        match self {
            Self::Warning => Some(1.8),
            Self::Critical => Some(1.1),
            _ => None,
        }
    }
}

#[must_use]
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn worst(levels: impl IntoIterator<Item = Level>) -> Level {
    levels
        .into_iter()
        .fold(Level::Ok, |a, b| if b.rank() > a.rank() { b } else { a })
}

#[must_use]
pub fn pct(value: Option<f64>) -> String {
    value.map_or_else(
        || "--".into(),
        |v| format!("{:02}", js_round(v * 100.) as i64),
    )
}

#[must_use]
pub fn degrees(value: Option<f64>) -> String {
    value.map_or_else(
        || "--".into(),
        |v| {
            let r = js_round(v);
            format!(
                "{}{}\u{b0}",
                if v < 0. { "\u{2212}" } else { "" },
                r.abs() as i64
            )
        },
    )
}

#[must_use]
pub fn percent(value: Option<f64>) -> String {
    value.map_or_else(
        || "--".into(),
        |v| format!("{}%", js_round(v * 100.) as i64),
    )
}

#[must_use]
pub fn celsius(value: Option<f64>) -> String {
    value.map_or_else(String::new, |v| format!("{}\u{b0}C", js_round(v) as i64))
}

fn trim_fixed(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

#[must_use]
pub fn gigabytes(bytes: f64) -> String {
    let size = bytes / GIB;
    if size >= 100. {
        format!("{}", js_round(size) as i64)
    } else {
        trim_fixed(size)
    }
}

#[must_use]
pub fn usage(used: Option<f64>, total: Option<f64>) -> String {
    match (used, total) {
        (Some(used), Some(total)) if total > 0. => {
            format!("{}/{}G", gigabytes(used.min(total)), gigabytes(total))
        }
        _ => String::new(),
    }
}

#[must_use]
pub fn age(seconds: Option<f64>) -> String {
    let Some(s) = seconds else {
        return "--".into();
    };
    if s < 3600. {
        format!("{}M", js_round(s / 60.).max(1.) as i64)
    } else if s < 172_800. {
        format!("{}H", js_round(s / 3600.) as i64)
    } else {
        format!("{}D", js_round(s / 86400.) as i64)
    }
}

#[must_use]
pub fn short(text: &str, limit: usize) -> String {
    if text.chars().count() > limit {
        let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
        out.push(ELLIPSIS);
        out
    } else {
        text.to_owned()
    }
}

fn status_of(status: Option<&String>) -> Level {
    status.map_or(Level::Unknown, |s| Level::parse(s))
}

#[must_use]
pub fn sections(data: &Snapshot) -> Vec<(&'static str, Level)> {
    let hosts = if data.hosts.is_empty() {
        Level::Unknown
    } else {
        worst(data.hosts.iter().map(|h| Level::parse(&h.status)))
    };
    vec![
        ("HOST", hosts),
        ("K8S", status_of(data.k8s.as_ref().map(|x| &x.status))),
        ("FLUX", status_of(data.flux.as_ref().map(|x| &x.status))),
        ("ALRT", status_of(data.alerts.as_ref().map(|x| &x.status))),
        ("BKP", status_of(data.backup.as_ref().map(|x| &x.status))),
        ("VPN", status_of(data.vpn.as_ref().map(|x| &x.status))),
        ("STN", status_of(data.station.as_ref().map(|x| &x.status))),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub level: Level,
    pub tag: &'static str,
    pub text: String,
}

fn bad(level: Level) -> bool {
    matches!(level, Level::Warning | Level::Critical)
}

fn count(value: Option<f64>) -> i64 {
    value.map_or(0, |v| v as i64)
}

fn flux_line(flux: &Flux) -> String {
    let n = flux.not_ready.filter(|n| *n > 0.).map_or(1, |n| n as i64);
    flux.names.first().map_or_else(
        || format!("{n} NOT READY"),
        |name| format!("{n} NOT READY \u{b7} {name}"),
    )
}

#[must_use]
pub fn problems(data: &Snapshot) -> Vec<Issue> {
    let mut lines = Vec::new();
    let mut add = |level, tag, text: String| lines.push(Issue { level, tag, text });
    for host in &data.hosts {
        let level = Level::parse(&host.status);
        if matches!(level, Level::Ok | Level::Unknown) {
            continue;
        }
        let why = if host.up != Some(true) {
            "DOWN".to_owned()
        } else if host.temp.is_some_and(|t| t >= 75.) {
            format!("{} HOT", degrees(host.temp))
        } else if host.disk.is_some_and(|d| d >= 0.9) {
            format!("DSK {}%", pct(host.disk))
        } else if host.mem.is_some_and(|m| m >= 0.9) {
            format!("MEM {}%", pct(host.mem))
        } else {
            "DEGRADED".to_owned()
        };
        add(level, "HOST", format!("{} {why}", short(&host.id, 12)));
    }
    if let Some(k8s) = &data.k8s {
        let level = Level::parse(&k8s.status);
        if bad(level) {
            add(
                level,
                "K8S",
                format!("{}/{} NOT READY", count(k8s.not_ready), count(k8s.pods)),
            );
            for pod in k8s.problems.iter().take(2) {
                add(level, "", short(pod, 30));
            }
        }
    }
    if let Some(flux) = &data.flux {
        let level = Level::parse(&flux.status);
        if bad(level) {
            add(level, "FLUX", flux_line(flux));
        } else if flux.pending.is_some_and(|p| p > 0.) {
            add(
                Level::Unknown,
                "FLUX",
                format!("{} PENDING", count(flux.pending)),
            );
        }
    }
    if let Some(alerts) = &data.alerts {
        let total = count(alerts.count);
        if total > 0 {
            for alert in alerts.items.iter().take(3) {
                let critical = alert.severity == "critical";
                add(
                    if critical {
                        Level::Critical
                    } else {
                        Level::Warning
                    },
                    "ALRT",
                    format!(
                        "{} {}",
                        short(&alert.name, 22),
                        if critical { "CRIT" } else { "WARN" }
                    ),
                );
            }
            if total > 3 {
                add(
                    Level::parse(&alerts.status),
                    "",
                    format!("+{} MORE", total - 3),
                );
            }
        }
    }
    if let Some(backup) = &data.backup {
        let level = Level::parse(&backup.status);
        if bad(level) {
            add(
                level,
                "BKP",
                format!("LAST {} AGO", age(backup.age_seconds)),
            );
        }
    }
    if data.vpn.as_ref().is_some_and(|v| v.status == "critical") {
        add(Level::Critical, "VPN", "TUNNEL DOWN".into());
    }
    if let Some(station) = &data.station {
        if station.up == Some(false) {
            add(Level::Critical, "STN", "OFFLINE".into());
        } else if station.motion == Some(false) {
            add(Level::Warning, "STN", "MOTION LOST".into());
        }
    }
    lines.truncate(8);
    lines
}

#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub label: &'static str,
    pub fill: f32,
    pub hot: bool,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub name: String,
    pub temp: String,
    pub meters: Vec<Meter>,
}

fn meter(label: &'static str, value: Option<f64>, text: String) -> Meter {
    Meter {
        label,
        fill: value.map_or(0., |v| v.clamp(0.02, 1.) as f32),
        hot: value.is_some_and(|v| v >= 0.9),
        text,
    }
}

#[must_use]
pub fn resource(host: &Host) -> Resource {
    let mut meters = vec![meter("CPU", host.cpu, percent(host.cpu))];
    if host.mem.is_some() {
        let text = usage(host.mem_used, host.mem_total);
        meters.push(meter(
            "MEM",
            host.mem,
            if text.is_empty() {
                percent(host.mem)
            } else {
                text
            },
        ));
    }
    if host.disk.is_some() {
        let text = usage(host.disk_used, host.disk_total);
        meters.push(meter(
            "DSK",
            host.disk,
            if text.is_empty() {
                percent(host.disk)
            } else {
                text
            },
        ));
    }
    Resource {
        name: short(&host.id, 14),
        temp: celsius(host.temp),
        meters,
    }
}

fn shown(host: &Host) -> bool {
    host.up != Some(false)
        && (host.kind == "host"
            || host.kind == "vm" && host.id.to_ascii_lowercase().contains("k3s"))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub data: Option<Snapshot>,
    pub ok_at: Option<f64>,
    pub failed: bool,
    pub configured: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Message(String),
    Full {
        tags: Vec<(&'static str, Level)>,
        resources: Vec<Resource>,
        issues: Vec<Issue>,
        info: String,
        stamp: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudView {
    pub status: Level,
    pub body: Body,
    pub snap: Option<String>,
}

#[must_use]
pub fn hud_view(link: &Link, now: f64, hms: &dyn Fn(f64) -> String) -> HudView {
    let lost = link.failed
        && (link.data.is_none() || link.ok_at.is_none_or(|t| now - t > LOST_AFTER_SECS));
    let status = if lost {
        Level::Lost
    } else {
        link.data
            .as_ref()
            .map_or(Level::Unknown, |d| status_of(d.status.as_ref()))
    };
    let Some(data) = &link.data else {
        let text = if !link.configured {
            "SET SERVER URL AND TOKEN"
        } else if link.failed {
            "NO UPLINK \u{b7} RETRY 20S"
        } else {
            "AWAITING UPLINK"
        };
        return HudView {
            status,
            body: Body::Message(text.into()),
            snap: None,
        };
    };
    let resources = data
        .hosts
        .iter()
        .filter(|h| shown(h))
        .take(3)
        .map(resource)
        .collect();
    let issues = if lost { Vec::new() } else { problems(data) };
    let station = data.station.clone().unwrap_or_default();
    let backup = data
        .backup
        .as_ref()
        .and_then(|b| b.age_seconds)
        .map(|s| format!("BKP {}", age(Some(s))));
    let info = [station.version, station.wake_model, backup]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let stamp = if lost {
        format!(
            "LAST SYNC {} AGO",
            link.ok_at
                .map_or_else(|| "--".into(), |t| age(Some(now - t)))
        )
    } else {
        format!("SYNC {}", link.ok_at.map_or_else(|| "--:--:--".into(), hms))
    };
    HudView {
        status,
        body: Body::Full {
            tags: sections(data),
            resources,
            issues,
            info,
            stamp,
        },
        snap: None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HourView {
    pub label: String,
    pub temp: String,
    pub value: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DayView {
    pub dow: String,
    pub condition: String,
    pub max: String,
    pub min: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeatherView {
    pub condition: String,
    pub day: bool,
    pub temp: String,
    pub feels: String,
    pub place: Option<String>,
    pub hours: Vec<HourView>,
    pub days: Vec<DayView>,
}

#[must_use]
pub fn weather_view(w: &Weather) -> WeatherView {
    weather_view_in(w, &crate::time::zone())
}

fn hour_label(h: &crate::hud::data::Hour, zone: &jiff::tz::TimeZone) -> String {
    h.at.and_then(|at| jiff::Timestamp::from_second(at as i64).ok())
        .map(|stamp| {
            let local = crate::time::Local::at(stamp, zone);
            format!("{:02}:{:02}", local.hour, local.minute)
        })
        .or_else(|| h.time.clone().filter(|t| !t.is_empty()))
        .unwrap_or_else(|| format!("{:02}:00", h.hour.map_or(0, |x| x as i64)))
}

#[must_use]
pub fn weather_view_in(w: &Weather, zone: &jiff::tz::TimeZone) -> WeatherView {
    let hours = if w.next.len() >= 2 {
        w.next
            .iter()
            .map(|h| HourView {
                label: hour_label(h, zone),
                temp: degrees(h.temp),
                value: h.temp.unwrap_or(0.),
            })
            .collect()
    } else {
        Vec::new()
    };
    WeatherView {
        condition: w.condition.clone(),
        day: w.day != Some(false),
        temp: degrees(w.temp),
        feels: format!("ощущается {}", degrees(w.feels)),
        place: w.place.clone().filter(|p| !p.is_empty()),
        hours,
        days: w
            .days
            .iter()
            .take(3)
            .map(|d| DayView {
                dow: crate::time::weekday_short(&d.date),
                condition: d.condition.clone(),
                max: degrees(d.max),
                min: degrees(d.min),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALERTS: &str = include_str!("../../../tests/fixtures/hud-alerts.json");
    const HEALTHY: &str = include_str!("../../../tests/fixtures/hud-healthy.json");

    fn snap(text: &str) -> Snapshot {
        Snapshot::parse(text.as_bytes()).unwrap()
    }

    fn clock(t: f64) -> String {
        format!("T{t}")
    }

    #[test]
    fn number_formats_match_hud_js() {
        assert_eq!(pct(Some(0.05)), "05");
        assert_eq!(pct(None), "--");
        assert_eq!(degrees(Some(-2.5)), "\u{2212}2\u{b0}");
        assert_eq!(degrees(Some(-0.4)), "\u{2212}0\u{b0}");
        assert_eq!(degrees(Some(4.)), "4\u{b0}");
        assert_eq!(percent(Some(0.234)), "23%");
        assert_eq!(celsius(Some(61.)), "61\u{b0}C");
        assert_eq!(gigabytes(12_025_908_428.), "11.2");
        assert_eq!(gigabytes(34_359_738_368.), "32");
        assert_eq!(gigabytes(1_000_000_000_000.), "931");
        assert_eq!(usage(Some(930e9), Some(1e12)), "866/931G");
        assert_eq!(usage(Some(5.), Some(0.)), "");
        assert_eq!(usage(Some(2e12), Some(1e12)), "931/931G");
        assert_eq!(age(Some(30.)), "1M");
        assert_eq!(age(Some(118_800.)), "33H");
        assert_eq!(age(Some(400_000.)), "5D");
        assert_eq!(short("lab-k3s-node-a-long", 14), "lab-k3s-node-\u{2026}");
        assert_eq!(short("pve", 14), "pve");
    }

    #[test]
    fn alerts_fixture_problems() {
        let issues = problems(&snap(ALERTS));
        let texts: Vec<_> = issues.iter().map(|i| (i.tag, i.text.as_str())).collect();
        assert_eq!(
            texts,
            vec![
                ("HOST", "pve DSK 93%"),
                ("HOST", "vpn DOWN"),
                ("K8S", "1/42 NOT READY"),
                ("", "currency-bot/currency-bot-6c"),
                (
                    "FLUX",
                    "2 NOT READY \u{b7} home-observability-dashboards-and-alerting-rules"
                ),
                ("ALRT", "KubernetesPersistentV\u{2026} CRIT"),
                ("ALRT", "VzdumpBackupStale WARN"),
                ("ALRT", "FluxKustomizationNotR\u{2026} WARN"),
            ]
        );
    }

    #[test]
    fn pending_is_not_degraded() {
        let mut s = snap(HEALTHY);
        s.flux = Some(Flux {
            status: "ok".into(),
            pending: Some(2.),
            ..Flux::default()
        });
        let issues = problems(&s);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].level, Level::Unknown);
        assert_eq!(issues[0].text, "2 PENDING");
        s.flux.as_mut().unwrap().status = "warning".into();
        assert_eq!(problems(&s)[0].text, "1 NOT READY");
        assert_eq!(Level::Warning.word(), "DEGRADED");
    }

    #[test]
    fn resources_show_used_over_total() {
        let s = snap(ALERTS);
        let shown: Vec<_> = s.hosts.iter().filter(|h| shown(h)).map(resource).collect();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].name, "pve");
        assert_eq!(shown[0].temp, "61\u{b0}C");
        let texts: Vec<_> = shown[0].meters.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["23%", "11.2/32G", "866/931G"]);
        assert!(shown[0].meters[2].hot);
        assert_eq!(shown[1].name, "lab-k3s");
        assert_eq!(shown[1].meters[1].text, "7.5/10G");
        assert_eq!(shown[1].meters.len(), 2);
    }

    #[test]
    fn view_states() {
        let mut link = Link::default();
        assert_eq!(
            hud_view(&link, 0., &clock).body,
            Body::Message("SET SERVER URL AND TOKEN".into())
        );
        link.configured = true;
        assert_eq!(
            hud_view(&link, 0., &clock).body,
            Body::Message("AWAITING UPLINK".into())
        );
        link.failed = true;
        let v = hud_view(&link, 0., &clock);
        assert_eq!(v.status, Level::Lost);
        assert_eq!(v.body, Body::Message("NO UPLINK \u{b7} RETRY 20S".into()));
        link.data = Some(snap(ALERTS));
        link.ok_at = Some(100.);
        let v = hud_view(&link, 120., &clock);
        assert_eq!(v.status, Level::Critical);
        let Body::Full {
            tags,
            info,
            stamp,
            issues,
            ..
        } = v.body
        else {
            panic!()
        };
        assert_eq!(stamp, "SYNC T100");
        assert_eq!(info, "v0.5.1020 \u{b7} w192 v33 \u{b7} BKP 33H");
        assert_eq!(tags[0], ("HOST", Level::Critical));
        assert_eq!(issues.len(), 8);
        let v = hud_view(&link, 100. + 66., &clock);
        assert_eq!(v.status, Level::Lost);
        let Body::Full { stamp, issues, .. } = v.body else {
            panic!()
        };
        assert_eq!(stamp, "LAST SYNC 1M AGO");
        assert!(issues.is_empty());
    }

    #[test]
    fn weather_hours_and_days() {
        let w = weather_view(snap(ALERTS).weather.as_ref().unwrap());
        assert_eq!(w.feels, "ощущается 1\u{b0}");
        assert_eq!(w.hours.len(), 6);
        assert_eq!(w.hours[0].label, "14:00");
        assert_eq!(w.days[0].dow, "пт");
        assert_eq!(w.days[0].max, "\u{2212}2\u{b0}");
        assert_eq!(w.days[0].min, "\u{2212}12\u{b0}");
        let w = weather_view(&Weather {
            next: vec![
                crate::hud::data::Hour {
                    hour: Some(7.),
                    temp: Some(1.),
                    ..Default::default()
                },
                crate::hud::data::Hour {
                    hour: Some(8.),
                    temp: Some(2.),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        assert_eq!(w.hours[0].label, "07:00");
        let hour = |at: f64| crate::hud::data::Hour {
            hour: Some(22.),
            time: Some("22:00".into()),
            at: Some(at),
            temp: Some(1.),
            ..Default::default()
        };
        let w = Weather {
            next: vec![hour(1_797_638_400.), hour(1_797_642_000.)],
            ..Default::default()
        };
        let plus5 = jiff::tz::TimeZone::fixed(jiff::tz::offset(5));
        let labels: Vec<String> = weather_view_in(&w, &plus5)
            .hours
            .into_iter()
            .map(|h| h.label)
            .collect();
        assert_eq!(labels, ["05:00", "06:00"]);
        assert_eq!(
            weather_view_in(&w, &jiff::tz::TimeZone::UTC).hours[0].label,
            "00:00"
        );
    }
}
