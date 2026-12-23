use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CACHE_FILE: &str = "location.json";
pub const MAX_AGE_SECS: f64 = 86_400.;
pub const IP_SERVICES: [&str; 2] = [
    "https://ipwho.is/?fields=success,latitude,longitude",
    "https://ipapi.co/json/",
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub lat: f64,
    pub lon: f64,
}

impl Point {
    #[must_use]
    pub fn new(lat: f64, lon: f64) -> Option<Self> {
        let valid = lat.is_finite()
            && lon.is_finite()
            && (-90. ..=90.).contains(&lat)
            && (-180. ..=180.).contains(&lon)
            && (lat != 0. || lon != 0.);
        valid.then(|| Self {
            lat: (lat * 100.).round() / 100.,
            lon: (lon * 100.).round() / 100.,
        })
    }

    #[must_use]
    pub fn query(&self) -> String {
        format!("?lat={:.2}&lon={:.2}", self.lat, self.lon)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cached {
    pub point: Point,
    pub at: f64,
    pub source: String,
}

impl Cached {
    #[must_use]
    pub fn fresh(&self, now: f64) -> bool {
        now >= self.at && now - self.at < MAX_AGE_SECS
    }
}

pub const RETRY_SECS: f64 = 60.;
pub const MAX_RETRY_SECS: f64 = 3_600.;

#[derive(Clone, Copy, Debug, Default)]
pub struct Location {
    point: Option<Point>,
    checked: f64,
    due: f64,
    misses: i32,
}

impl Location {
    pub fn at(&mut self, now: f64, locate: impl FnOnce(f64) -> Option<Cached>) -> Option<Point> {
        if (self.checked..self.due).contains(&now) {
            return self.point;
        }
        self.checked = now;
        let found = locate(now);
        self.point = found.as_ref().map(|c| c.point).or(self.point);
        self.due = if let Some(c) = found.filter(|c| c.fresh(now)) {
            self.misses = 0;
            c.at + MAX_AGE_SECS
        } else {
            let wait = RETRY_SECS * 2f64.powi(self.misses);
            self.misses = self.misses.saturating_add(1);
            now + wait.min(MAX_RETRY_SECS)
        };
        self.point
    }
}

#[derive(Deserialize)]
struct IpBody {
    success: Option<bool>,
    latitude: Option<f64>,
    longitude: Option<f64>,
}

#[must_use]
pub fn parse_ip(body: &[u8]) -> Option<Point> {
    let b: IpBody = serde_json::from_slice(body).ok()?;
    if b.success == Some(false) {
        return None;
    }
    Point::new(b.latitude?, b.longitude?)
}

#[must_use]
pub fn cache_path() -> Option<PathBuf> {
    crate::config::default_path().and_then(|p| p.parent().map(|d| d.join(CACHE_FILE)))
}

#[must_use]
pub fn read_cache(path: &Path) -> Option<Cached> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_cache(path: &Path, cached: &Cached) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if let Ok(bytes) = serde_json::to_vec(cached) {
        crate::lockscreen::atomic_write(path, &bytes).ok();
    }
}

fn from_ip() -> Option<Point> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .http_status_as_error(true)
        .build()
        .into();
    IP_SERVICES.iter().find_map(|url| {
        let body = agent
            .get(*url)
            .header("user-agent", "bulb-engine")
            .call()
            .ok()?
            .into_body()
            .with_config()
            .limit(64 * 1024)
            .read_to_vec()
            .ok()?;
        parse_ip(&body)
    })
}

#[must_use]
pub fn locate(now: f64) -> Option<Cached> {
    locate_with(cache_path().as_deref(), now, || {
        os::locate()
            .map(|p| (p, os::NAME))
            .or_else(|| from_ip().map(|p| (p, "ip")))
    })
}

fn locate_with(
    path: Option<&Path>,
    now: f64,
    look_up: impl FnOnce() -> Option<(Point, &'static str)>,
) -> Option<Cached> {
    let cached = path.and_then(read_cache);
    if let Some(c) = cached.as_ref().filter(|c| c.fresh(now)) {
        crate::logfile::info(&format!("weather location from cache ({})", c.source));
        return cached;
    }
    let Some((point, source)) = look_up() else {
        crate::logfile::info("weather location lookup failed; trying again later");
        return cached;
    };
    crate::logfile::info(&format!("weather location from {source}"));
    let found = Cached {
        point,
        at: now,
        source: source.to_owned(),
    };
    if let Some(path) = path {
        write_cache(path, &found);
    }
    Some(found)
}

#[cfg(windows)]
mod os {
    use super::Point;
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    use windows::Foundation::TimeSpan;

    pub const NAME: &str = "windows";

    pub fn locate() -> Option<Point> {
        let status = Geolocator::RequestAccessAsync().ok()?.join().ok()?;
        if status != GeolocationAccessStatus::Allowed {
            return None;
        }
        let locator = Geolocator::new().ok()?;
        let age = TimeSpan {
            Duration: 3_600 * 10_000_000,
        };
        let timeout = TimeSpan {
            Duration: 10 * 10_000_000,
        };
        let position = locator
            .GetGeopositionAsyncWithAgeAndTimeout(age, timeout)
            .ok()?
            .join()
            .ok()?
            .Coordinate()
            .ok()?
            .Point()
            .ok()?
            .Position()
            .ok()?;
        Point::new(position.Latitude, position.Longitude)
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::Point;
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    pub const NAME: &str = "corelocation";
    const AUTHORIZED_ALWAYS: i32 = 3;
    const AUTHORIZED_WHEN_IN_USE: i32 = 4;

    #[link(name = "CoreLocation", kind = "framework")]
    unsafe extern "C" {}

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coordinate {
        lat: f64,
        lon: f64,
    }

    unsafe impl Encode for Coordinate {
        const ENCODING: Encoding =
            Encoding::Struct("CLLocationCoordinate2D", &[f64::ENCODING, f64::ENCODING]);
    }

    fn last(manager: &AnyObject) -> Option<Point> {
        let location: Option<Retained<AnyObject>> = unsafe { msg_send![manager, location] };
        let c: Coordinate = unsafe { msg_send![&*location?, coordinate] };
        Point::new(c.lat, c.lon)
    }

    fn spin(seconds: f64) {
        let (Some(run_loop), Some(date)) = (AnyClass::get(c"NSRunLoop"), AnyClass::get(c"NSDate"))
        else {
            return;
        };
        unsafe {
            let current: Retained<AnyObject> = msg_send![run_loop, currentRunLoop];
            let until: Retained<AnyObject> = msg_send![date, dateWithTimeIntervalSinceNow: seconds];
            let _: () = msg_send![&*current, runUntilDate: &*until];
        }
    }

    pub fn locate() -> Option<Point> {
        let class = AnyClass::get(c"CLLocationManager")?;
        let enabled: Bool = unsafe { msg_send![class, locationServicesEnabled] };
        if !enabled.as_bool() {
            return None;
        }
        let manager: Retained<AnyObject> = unsafe { msg_send![class, new] };
        let status: i32 = unsafe { msg_send![&*manager, authorizationStatus] };
        if status != AUTHORIZED_ALWAYS && status != AUTHORIZED_WHEN_IN_USE {
            return None;
        }
        if let Some(p) = last(&manager) {
            return Some(p);
        }
        unsafe {
            let _: () = msg_send![&*manager, startUpdatingLocation];
        }
        let found = (0..20).find_map(|_| {
            spin(0.25);
            last(&manager)
        });
        unsafe {
            let _: () = msg_send![&*manager, stopUpdatingLocation];
        }
        found
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    use super::Point;

    pub const NAME: &str = "os";

    pub const fn locate() -> Option<Point> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ip_services_and_rounds() {
        assert_eq!(
            parse_ip(br#"{"success":true,"latitude":44.8526,"longitude":65.5091}"#),
            Some(Point {
                lat: 44.85,
                lon: 65.51
            })
        );
        assert_eq!(
            parse_ip(br#"{"latitude":-33.868,"longitude":151.209,"city":"x"}"#),
            Some(Point {
                lat: -33.87,
                lon: 151.21
            })
        );
        assert_eq!(parse_ip(br#"{"success":false,"message":"limit"}"#), None);
        assert_eq!(parse_ip(br#"{"latitude":0,"longitude":0}"#), None);
        assert_eq!(parse_ip(br#"{"latitude":95,"longitude":10}"#), None);
        assert_eq!(parse_ip(b"nope"), None);
    }

    #[test]
    fn cache_lives_one_day() {
        let c = Cached {
            point: Point { lat: 1., lon: 2. },
            at: 1000.,
            source: "ip".into(),
        };
        assert!(c.fresh(1000.));
        assert!(c.fresh(1000. + MAX_AGE_SECS - 1.));
        assert!(!c.fresh(1000. + MAX_AGE_SECS));
        assert!(!c.fresh(999.));
        assert_eq!(c.point.query(), "?lat=1.00&lon=2.00");
    }

    fn cached(lat: f64, at: f64) -> Cached {
        Cached {
            point: Point { lat, lon: 2. },
            at,
            source: "ip".into(),
        }
    }

    #[test]
    fn location_retries_with_backoff_and_refreshes_once_a_day() {
        let quiet = |_: f64| -> Option<Cached> { panic!("lookup before it is due") };
        let mut location = Location::default();
        let mut now = 1_000_000.;
        for wait in [60., 120., 240., 480., 960., 1_920., 3_600., 3_600.] {
            assert_eq!(location.at(now, |_| None), None);
            assert_eq!(location.at(now + wait - 1., quiet), None);
            now += wait;
        }
        let first = location.at(now, |at| Some(cached(1., at)));
        assert_eq!(first, Some(Point { lat: 1., lon: 2. }));
        assert_eq!(location.at(now + MAX_AGE_SECS - 1., quiet), first);
        now += MAX_AGE_SECS;
        assert_eq!(location.at(now, |_| None), first);
        assert_eq!(location.at(now + RETRY_SECS - 1., quiet), first);
        let moved = location.at(now + RETRY_SECS, |at| Some(cached(3., at)));
        assert_eq!(moved, Some(Point { lat: 3., lon: 2. }));
    }

    #[test]
    fn location_is_checked_again_after_the_clock_moves_back() {
        let mut location = Location::default();
        location.at(2_000_000., |at| Some(cached(1., at)));
        let moved = location.at(1_000_000., |at| Some(cached(3., at)));
        assert_eq!(moved, Some(Point { lat: 3., lon: 2. }));
    }

    #[test]
    fn expired_cache_is_used_while_the_lookup_fails() {
        let dir = std::env::temp_dir().join(format!("bulb-geo-{}", std::process::id()));
        let path = dir.join(CACHE_FILE);
        let old = cached(1., 1_000.);
        write_cache(&path, &old);
        let later = 1_000. + 2. * MAX_AGE_SECS;
        assert_eq!(locate_with(Some(&path), later, || None), Some(old));
        let point = Point { lat: 3., lon: 2. };
        let found = locate_with(Some(&path), later, || Some((point, "os"))).unwrap();
        assert_eq!(found.point, point);
        assert_eq!(read_cache(&path), Some(found));
        std::fs::remove_dir_all(dir).ok();
    }
}
